//! x86_64 (and 32-bit compatibility-mode) user-mode ABI, thunks, thread
//! blocks, UMIP emulation, `syscall` NTDLL service routing, and SEH fault
//! framing for [`crate::runner`].

use alloc::boxed::Box;
use alloc::format;
use alloc::vec::Vec;

use otw_vm::kernel::abi32::{self, exception_name};
use otw_vm::kernel::abi64;
use otw_vm::kernel::eh;
use otw_vm::kernel::memory::{self, ApiOutcome, FullRegisters, Registers, Resume};
use otw_vm::kernel::pe::PeImage;
use otw_vm::kernel::traps::{self, Raised, Trap};

use crate::arch::{self, write_msr};
use crate::runner::{ArchProcess, Runner, UserStep, CALLBACK_RETURN, PAGE};
use crate::user::{self, UserRegs};
use crate::{apic, log};

pub use crate::runner::{profile_report, report, run, run_started, Ended};

pub(crate) struct Arch;

impl ArchProcess for Arch {
    const IS_ARM64: bool = false;

    fn supports_image(image: &PeImage) -> Result<(), &'static str> {
        if image.is_arm64() {
            return Err("ARM64 Windows programs do not run on an x86_64 PC.");
        }
        Ok(())
    }

    fn write_thunks_and_sentinel(runner: &Runner) -> bool {
        runner.write_x86_thunks()
    }

    fn init_peb64(runner: &Runner, peb: u64) {
        // The clock the program's own QueryPerformanceCounter reads
        // (native.rs): microseconds since the machine's start, as the
        // subsystem counts them (one clock for every process).
        let origin = otw_vm::win32::clock::boot().micros();
        let clock = peb + otw_vm::win32::native::PEB_CLOCK as u64;
        for (offset, value) in [(0u64, apic::boot_tsc()), (8, apic::tsc_mhz()), (16, origin)] {
            runner.write(clock + offset, &value.to_le_bytes());
        }
    }

    fn set_thread_block(root: u64, x64: bool, tib: u64) {
        let task = crate::sched::current();
        task.cr3 = root;
        task.compat = !x64;
        if x64 {
            task.gs_base = tib;
            write_msr(0xC000_0101, tib);
        } else {
            task.fs_base = tib;
            write_msr(0xC000_0100, tib);
        }
    }

    fn clear_thread_block() {
        let task = crate::sched::current();
        task.cr3 = 0;
        task.fs_base = 0;
        task.gs_base = 0;
        crate::paging::activate_root(crate::paging::page_table_root());
        write_msr(0xC000_0101, 0);
        write_msr(0xC000_0100, 0);
    }

    fn init_thread_regs(
        runner: &Runner,
        x64: bool,
        _tib: u64,
        top: u64,
        entry: u64,
        param: Option<u64>,
        return_thunk: u64,
    ) -> UserRegs {
        if x64 {
            let (rsp, stack) = abi64::thread_stack(top, param, return_thunk);
            runner.write(rsp, &stack);
            let mut regs = UserRegs::new(true, entry, rsp);
            regs.rcx = param.unwrap_or(0);
            regs
        } else {
            let (esp, stack) = abi32::thread_stack(top, param, return_thunk);
            runner.write(esp, &stack);
            UserRegs::new(false, entry, esp)
        }
    }

    fn dll_init_caller(runner: &Runner, _tib: u64, sp: u64) -> UserRegs {
        UserRegs::new(runner.x64, 0, sp)
    }

    fn step_unlocked(runner: &Runner, regs: &mut UserRegs) -> bool {
        loop {
            user::run(regs);
            let vector = regs.vector as u8;
            if vector == arch::TIMER_VECTOR {
                // Another task wanted this CPU.
                crate::sched::yield_now();
            }
            // Back from the timer or a wake-up with the process going
            // on: program code again, without taking the lock only to
            // look (Firefox's main-process lock was held 70-85% of the
            // time: every acquisition not needed counts; #102).
            if (vector == arch::TIMER_VECTOR || vector == arch::WAKE_VECTOR) && !runner.ending() && !runner.interrupted() {
                continue;
            }
            // A call that needs nothing of the process (a clock): answered
            // without taking the lock, back to program code (#102).
            if vector == arch::SYSTEM_CALL_VECTOR {
                let at = regs.rip.wrapping_sub(abi32::INT_LENGTH);
                let teb = crate::sched::current().gs_base;
                let args = [regs.rcx, regs.rdx, regs.r8, regs.r9];
                if let Some((value, return_address)) = runner.lockless_call(at, teb, &args, Some(regs.rsp)) {
                    regs.rax = value;
                    regs.rsp += 8;
                    regs.rip = return_address;
                    if Self::stepping(regs) {
                        // The step over the call, for `step_sync` (#2301).
                        regs.vector = abi32::vector::DEBUG.into();
                        return false;
                    }
                    continue;
                }
                // A call that ends the process, noted before it waits for
                // the lock (#583).
                runner.note_exit_call(at, [regs.rcx, regs.rdx], regs.rsp);
            }
            return vector == arch::TIMER_VECTOR || vector == arch::WAKE_VECTOR;
        }
    }

    fn step_sync(runner: &Runner, regs: &mut UserRegs) -> UserStep {
        let _tag = (crate::profile::on() && regs.vector == 14)
            .then(|| crate::sched::tagged(crate::profile::tag("[page fault]")));
        match regs.vector as u8 {
            arch::SYSTEM_CALL_VECTOR => UserStep::SystemCall { at: regs.rip.wrapping_sub(abi32::INT_LENGTH) },
            arch::CALLBACK_RETURN_VECTOR => UserStep::CallbackReturn(regs.rax),
            // A page to make (or one another CPU made meanwhile, as this
            // one waited for the lock).
            14 if regs.error & 1 == 0 && (runner.space.is_mapped(regs.fault_address) || runner.fault_in(regs.fault_address)) => {
                UserStep::Resume
            }
            // A write to a page shared copy-on-write (a DLL's data): a
            // copy of the process's own (or one another CPU made).
            14 if regs.error & 3 == 3 && runner.space.copy_on_write(regs.fault_address) => UserStep::Resume,
            // `sgdt`, `sidt`, `smsw`, ... with UMIP on: answered.
            13 if regs.error == 0 && emulate_umip(runner, regs) => UserStep::Resume,
            // `syscall` (NTDLL's stubs; `syscall` itself is switched
            // off, so it is an invalid opcode): the service it names.
            6 if runner.x64 => match system_service(runner, regs) {
                Service::Called => UserStep::Resume,
                Service::Unknown if Self::stepping(regs) => Self::raise_step(runner, regs),
                Service::Unknown => UserStep::Resume,
                Service::NotOne => raise_fault(runner, regs, abi32::vector::INVALID_OPCODE),
            },
            vector => raise_fault(runner, regs, vector),
        }
    }

    fn exit_doing(regs: &UserRegs) -> &'static &'static str {
        static TIMER: &str = "[timer: back to the kernel]";
        static WAKE: &str = "[wake-up: back to the kernel]";
        static FAULT: &str = "[page fault]";
        static OTHER: &str = "[fault or callback return]";
        match regs.vector as u8 {
            arch::TIMER_VECTOR => &TIMER,
            arch::WAKE_VECTOR => &WAKE,
            14 => &FAULT,
            _ => &OTHER,
        }
    }

    fn stack_pointer(regs: &UserRegs) -> u64 {
        regs.rsp
    }

    fn set_pc(regs: &mut UserRegs, pc: u64) {
        regs.rip = pc;
    }

    fn return_value(regs: &UserRegs) -> u64 {
        regs.rax
    }

    fn read_return_address(runner: &Runner, regs: &UserRegs, x64: bool) -> Option<u64> {
        if x64 {
            runner.read_u64(regs.rsp)
        } else {
            runner.read_u32(regs.rsp).map(u64::from)
        }
    }

    fn read_arg(runner: &Runner, regs: &UserRegs, x64: bool, index: usize) -> Option<u64> {
        if x64 {
            abi64::argument([regs.rcx, regs.rdx, regs.r8, regs.r9], regs.rsp, index, |at| runner.read_u64(at))
        } else {
            abi32::argument(regs.rsp, index, |at| runner.read_u32(at))
        }
    }

    fn complete_call(regs: &mut UserRegs, x64: bool, return_address: u64, outcome: &ApiOutcome) {
        if x64 {
            (regs.rax, regs.rsp) = abi64::call_return(regs.rsp, outcome);
        } else {
            let (eax, edx, esp) = abi32::call_return(regs.rsp, outcome);
            regs.rax = eax;
            if let Some(edx) = edx {
                regs.rdx = edx;
            }
            regs.rsp = esp;
        }
        regs.rip = return_address;
    }

    fn stepping(regs: &UserRegs) -> bool {
        regs.rflags & u64::from(memory::EFLAGS_TF) != 0
    }

    fn raise_step(runner: &Runner, regs: &mut UserRegs) -> UserStep {
        raise_fault(runner, regs, abi32::vector::DEBUG)
    }

    // (Not inlined: the register sets it copies would stay on the kernel
    // stack while the callback runs, #2748.)
    #[inline(never)]
    fn setup_callback(
        runner: &Runner,
        caller: &UserRegs,
        function: u64,
        args: &[u64],
        ebp: Option<u64>,
        ecx: Option<u64>,
    ) -> Box<UserRegs> {
        let mut regs = Box::new(UserRegs::new(runner.x64, function, 0));
        regs.cs = caller.cs;
        regs.fx = caller.fx;
        // The caller's nonvolatile registers, as Windows' code calling back
        // leaves them: an unwind from inside the callback goes on past it
        // with them (#541).
        let mut full = full_registers(&regs);
        otw_vm::kernel::levels::inherit_nonvolatile(&mut full, &full_registers(caller), runner.x64);
        set_full_registers(&mut regs, &full, false);
        if runner.x64 {
            let (rsp, stack, [rcx, rdx, r8, r9]) = abi64::callback_frame(caller.rsp, args, CALLBACK_RETURN);
            runner.write(rsp, &stack);
            (regs.rsp, regs.rcx, regs.rdx, regs.r8, regs.r9) = (rsp, rcx, rdx, r8, r9);
        } else {
            let (esp, stack) = abi32::callback_stack(caller.rsp, args, CALLBACK_RETURN);
            runner.write(esp, &stack);
            regs.rsp = esp;
            regs.rbp = ebp.unwrap_or(caller.rbp);
            regs.rcx = ecx.unwrap_or(0);
        }
        regs
    }

    fn longjmp_resume(regs: &UserRegs) -> Resume {
        Resume {
            eip: CALLBACK_RETURN as u32,
            esp: regs.rsp as u32,
            ebp: regs.rbp as u32,
            regs: Some([regs.rax, regs.rbx, regs.rcx, regs.rdx, regs.rsi, regs.rdi].map(|r| r as u32)),
            eflags: None,
        }
    }

    fn xmm(regs: &UserRegs, index: usize) -> u64 {
        u64::from_le_bytes(regs.fx[160 + index * 16..168 + index * 16].try_into().unwrap())
    }

    fn set_xmm0(regs: &mut UserRegs, bits: u64) {
        regs.fx[160..168].copy_from_slice(&bits.to_le_bytes());
        regs.fx[168..176].fill(0);
    }

    /// x64: the first four floats in XMM0-XMM3 by position, their integer
    /// registers holding the same bits; 32-bit: on the stack as any value.
    fn float_args(runner: &Runner, args: &[u64], floats: &[bool]) -> (Vec<u64>, Vec<(usize, u64)>) {
        if runner.x64 {
            abi64::float_args(args, floats)
        } else {
            (args.to_vec(), Vec::new())
        }
    }

    fn set_vector(regs: &mut UserRegs, index: usize, bits: u64) {
        let at = 160 + index.min(15) * 16;
        regs.fx[at..at + 8].copy_from_slice(&bits.to_le_bytes());
        regs.fx[at + 8..at + 16].fill(0);
    }

    /// x64: XMM0. 32-bit: ST0, which FXSAVE stores at byte 32 (the
    /// registers in stack order), rounded to a double.
    fn float_result(regs: &UserRegs, x64: bool) -> u64 {
        if x64 {
            return Self::xmm(regs, 0);
        }
        let mut st0 = [0u8; 10];
        st0.copy_from_slice(&regs.fx[32..42]);
        otw_vm::kernel::memory::f80_to_f64(st0).to_bits()
    }

    fn to_registers(r: &UserRegs) -> Registers {
        Registers {
            eax: r.rax as u32,
            ebx: r.rbx as u32,
            ecx: r.rcx as u32,
            edx: r.rdx as u32,
            esi: r.rsi as u32,
            edi: r.rdi as u32,
            ebp: r.rbp as u32,
            esp: r.rsp as u32,
        }
    }

    fn to_full_registers(regs: &UserRegs) -> FullRegisters {
        full_registers(regs)
    }

    fn from_full_registers(regs: &mut UserRegs, full: &FullRegisters, _teb: u64, with_pc: bool) {
        set_full_registers(regs, full, with_pc);
    }

    fn resume_from_full(_regs: &UserRegs, registers: &FullRegisters) -> Resume {
        Resume {
            eip: registers.rip as u32,
            esp: registers.gpr[4] as u32,
            ebp: registers.gpr[5] as u32,
            regs: None,
            eflags: None,
        }
    }

    fn apply_resume(regs: &mut UserRegs, _teb: u64, resume: Resume, full: Option<Box<FullRegisters>>) {
        match full {
            Some(full) => set_full_registers(regs, &full, true),
            None => {
                if let Some([eax, ebx, ecx, edx, esi, edi]) = resume.regs {
                    regs.rax = eax as u64;
                    regs.rbx = ebx as u64;
                    regs.rcx = ecx as u64;
                    regs.rdx = edx as u64;
                    regs.rsi = esi as u64;
                    regs.rdi = edi as u64;
                }
                if let Some(eflags) = resume.eflags {
                    regs.rflags = memory::merge_eflags(regs.rflags as u32, eflags, memory::USER_EFLAGS_32) as u64;
                }
                regs.rsp = resume.esp as u64;
                regs.rbp = resume.ebp as u64;
                regs.rip = resume.eip as u64;
            }
        }
    }
}

fn full_registers(regs: &UserRegs) -> FullRegisters {
    let mut xmm = [[0u8; 16]; 16];
    for (i, x) in xmm.iter_mut().enumerate() {
        x.copy_from_slice(&regs.fx[160 + i * 16..176 + i * 16]);
    }
    let mut full = FullRegisters {
        gpr: [
            regs.rax, regs.rcx, regs.rdx, regs.rbx, regs.rsp, regs.rbp, regs.rsi, regs.rdi, regs.r8, regs.r9, regs.r10,
            regs.r11, regs.r12, regs.r13, regs.r14, regs.r15,
        ],
        rip: regs.rip,
        eflags: regs.rflags,
        mxcsr: u32::from_le_bytes(regs.fx[24..28].try_into().unwrap()),
        xmm,
        ..FullRegisters::default()
    };
    // The x87 state, its MXCSR bytes left to `mxcsr` (#1106).
    let mut x87 = [0u8; 160];
    x87.copy_from_slice(&regs.fx[..160]);
    x87[24..32].fill(0);
    full.set_x87_image(&x87);
    full
}

fn set_full_registers(regs: &mut UserRegs, full: &FullRegisters, with_rip: bool) {
    let g = &full.gpr;
    regs.rax = g[0];
    regs.rcx = g[1];
    regs.rdx = g[2];
    regs.rbx = g[3];
    regs.rsp = g[4];
    regs.rbp = g[5];
    regs.rsi = g[6];
    regs.rdi = g[7];
    regs.r8 = g[8];
    regs.r9 = g[9];
    regs.r10 = g[10];
    regs.r11 = g[11];
    regs.r12 = g[12];
    regs.r13 = g[13];
    regs.r14 = g[14];
    regs.r15 = g[15];
    if with_rip {
        regs.rip = full.rip;
        // The flags an x64 context sets on Windows (the arithmetic ones,
        // DF, TF and ID, #1562); interrupts stay on.
        regs.rflags = (full.eflags & memory::USER_EFLAGS_64 as u64) | 0x202;
    }
    // Only MXCSR's defined bits: a reserved one set by the program
    // (NtContinue, SetThreadContext) would make the kernel's fxrstor fault.
    regs.fx[24..28].copy_from_slice(&(full.mxcsr & 0xFFFF).to_le_bytes());
    for (i, x) in full.xmm.iter().enumerate() {
        regs.fx[160 + i * 16..176 + i * 16].copy_from_slice(x);
    }
    // The x87 state, where given (SetThreadContext, #1106).
    if full.has_x87() {
        let x87 = full.x87_image();
        regs.fx[..24].copy_from_slice(&x87[..24]);
        regs.fx[32..160].copy_from_slice(&x87[32..160]);
    }
}

/// Carry out a `sgdt`, `sidt`, `sldt`, `str` or `smsw` that faulted
/// (UMIP) with made-up values; false if the fault was something else
/// (or its operand is not in the program's memory).
fn emulate_umip(runner: &Runner, regs: &mut UserRegs) -> bool {
    let Some(code) = (1..=15).rev().find_map(|n| runner.read(regs.rip, n)) else { return false };
    let task = crate::sched::current();
    let mut values = [
        regs.rax, regs.rcx, regs.rdx, regs.rbx, regs.rsp, regs.rbp, regs.rsi, regs.rdi,
        regs.r8, regs.r9, regs.r10, regs.r11, regs.r12, regs.r13, regs.r14, regs.r15,
    ];
    let Some(effect) = crate::umip::emulate(&code, runner.x64, &values, regs.rip, task.fs_base, task.gs_base) else {
        return false;
    };
    static SAID: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    if SAID.fetch_add(1, core::sync::atomic::Ordering::Relaxed) < 8 {
        log!("OTW kernel: program read a descriptor table or the status word at {:#x}: answered (UMIP)", regs.rip);
    }
    match effect {
        crate::umip::Effect::Store { address, bytes, next } => {
            for page in [address & !(PAGE - 1), (address + bytes.len() as u64 - 1) & !(PAGE - 1)] {
                if !runner.space.is_mapped(page) && !runner.fault_in(page) {
                    return false;
                }
            }
            if !runner.write(address, &bytes) {
                return false;
            }
            regs.rip = next;
        }
        crate::umip::Effect::Register { index, value, width, next } => {
            values[index] = if width == 2 { values[index] & !0xFFFF | value } else { value };
            [
                regs.rax, regs.rcx, regs.rdx, regs.rbx, regs.rsp, regs.rbp, regs.rsi, regs.rdi,
                regs.r8, regs.r9, regs.r10, regs.r11, regs.r12, regs.r13, regs.r14, regs.r15,
            ] = values;
            regs.rip = next;
        }
    }
    true
}

/// A `syscall` instruction at RIP (NTDLL's stubs are Windows' system
/// call stubs, so that a sandbox's broker can intercept them): on to
/// the thunk of the function its service number (EAX) names, with RCX
/// back from R10, as though the stub had called the thunk (which
/// returns to the stub's caller).
fn system_service(runner: &Runner, regs: &mut UserRegs) -> Service {
    if runner.read(regs.rip, 2).as_deref() != Some(&[0x0F, 0x05]) {
        return Service::NotOne;
    }
    match abi64::service(runner.syscalls.service_thunk(regs.rax as u32), regs.r10) {
        Some((thunk, rcx)) => {
            regs.rcx = rcx;
            regs.rip = thunk;
            Service::Called
        }
        None => {
            regs.rax = abi64::STATUS_INVALID_SYSTEM_SERVICE;
            regs.rip += abi64::SYSCALL_LENGTH;
            Service::Unknown
        }
    }
}

/// What [`system_service`] found at RIP.
enum Service {
    /// Not a `syscall`.
    NotOne,
    /// A service: RIP is at its thunk.
    Called,
    /// No such service: RIP is after the `syscall`, RAX says so.
    Unknown,
}

/// A CPU fault: give it to the program's exception handlers.
fn raise_fault(runner: &Runner, regs: &mut UserRegs, vector: u8) -> UserStep {
    // An instruction fetch from a present page: no-execute (DEP).
    if vector == 14 && regs.error & 0x11 == 0x11 && runner.may_run(regs, regs.fault_address) {
        return UserStep::Resume;
    }
    // `int 0x29` (__fastfail): the program ends itself at once, no
    // handler asked (its gate is closed to user mode, so it arrives as a
    // protection fault naming it).
    if vector == 13 && regs.error == crate::protection::fast_fail_error_code() {
        let code = if runner.x64 { regs.rcx } else { regs.rcx & 0xFFFF_FFFF };
        log!("OTW kernel: {}", eh::fast_fail_message(code, regs.rip));
        runner.end(Ended::Exited(eh::STATUS_STACK_BUFFER_OVERRUN));
        return UserStep::Ended;
    }
    // A read or write of a guard page (#2073): the stack grows (the
    // access again), or the guard page's own exception.
    let guard = if vector == 14 && regs.error & 0x10 == 0 { runner.guard_page(regs, regs.fault_address) } else { None };
    if guard == Some(0) {
        return UserStep::Resume;
    }
    let Raised { code, address, pc: at, params } = match traps::cpu_exception(vector, regs.error, regs.fault_address, regs.rip, regs.rax, runner.x64) {
        Trap::Raise(raised) => {
            let raised = traps::as_privileged(raised, vector, regs.error, runner.x64, |at, len| runner.read(at, len));
            traps::as_floating_point(raised, vector, runner.x64, || full_registers(regs))
        }
        Trap::GoOn(pc) => {
            regs.rip = pc;
            return UserStep::Resume;
        }
    };
    let code = guard.unwrap_or(code);
    // The dispatcher runs with `traps::handler_eflags`; whether the
    // context says the trap flag was on is `traps::context_eflags`'
    // (#1562, #2301).
    let stopped_with = regs.rflags;
    regs.rflags = traps::handler_eflags(stopped_with);
    log!("OTW kernel: {} at {at:#x} ({:#x})", exception_name(vector), regs.fault_address);
    runner.log_fault_context(
        at,
        regs.fault_address,
        regs.rsp,
        &[("rax", regs.rax), ("rcx", regs.rcx), ("rsi", regs.rsi), ("r8", regs.r8), ("r9", regs.r9)],
    );
    log!(
        "[eh] code {:02x?} rsp {:#x} rax {:#x} rcx {:#x} rdx {:#x} rbx {:#x} rsi {:#x} rdi {:#x} error {:#x}",
        runner.read(regs.rip, 16).unwrap_or_default(),
        regs.rsp, regs.rax, regs.rcx, regs.rdx, regs.rbx, regs.rsi, regs.rdi, regs.error
    );
    if runner.dispatcher == 0 {
        return runner.fail_step(format!("{} at {at:#x}", exception_name(vector)));
    }
    if runner.x64 {
        let mut full = full_registers(regs);
        full.rip = at;
        full.eflags = traps::context_eflags(code, stopped_with, true);
        let (base, record, context, frame) = abi64::dispatch_frame(code, address, &params, &full);
        if !runner.write(base, &frame) {
            return runner.fail_step(format!("{} at {at:#x} (cannot raise it)", exception_name(vector)));
        }
        regs.rsp = base;
        regs.rcx = record;
        regs.rdx = context;
    } else {
        let context = abi32::Context32 {
            eax: regs.rax as u32,
            ecx: regs.rcx as u32,
            edx: regs.rdx as u32,
            ebx: regs.rbx as u32,
            esp: regs.rsp as u32,
            ebp: regs.rbp as u32,
            esi: regs.rsi as u32,
            edi: regs.rdi as u32,
            eip: at as u32,
            eflags: traps::context_eflags(code, stopped_with, false) as u32,
            cs: arch::USER_CODE32 as u16,
            ss: arch::USER_DATA as u16,
        };
        let (base, frame) = abi32::dispatch_frame(code, address as u32, &params, &context);
        if !runner.write(base as u64, &frame) {
            return runner.fail_step(format!("{} at {at:#x} (cannot raise it)", exception_name(vector)));
        }
        regs.rsp = base as u64;
    }
    regs.rip = runner.dispatcher;
    UserStep::Resume
}
