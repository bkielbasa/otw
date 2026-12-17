//! x86_64 (and 32-bit compatibility-mode) user-mode ABI, thunks, thread
//! blocks, UMIP emulation, `syscall` NTDLL service routing, and SEH fault
//! framing for [`crate::runner`].

use alloc::boxed::Box;
use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

use otw_vm::kernel::context64;
use otw_vm::kernel::eh;
use otw_vm::kernel::iat::{THUNK_BASE, THUNK_STRIDE};
use otw_vm::kernel::memory::{ApiOutcome, FullRegisters, Registers, Resume};
use otw_vm::kernel::pe::PeImage;
use otw_vm::kernel::syscall::widen;

use crate::arch::{self, write_msr};
use crate::runner::{ArchProcess, Runner, UserStep, CALLBACK_RETURN, PAGE};
use crate::user::{self, UserRegs};
use crate::{apic, log};

pub use crate::runner::{profile_report, report, run, Ended};

pub(crate) struct Arch;

impl ArchProcess for Arch {
    const IS_ARM64: bool = false;

    fn supports_image(image: &PeImage) -> Result<(), &'static str> {
        if image.is_arm64() {
            return Err("ARM64 Windows programs do not run on an x86_64 PC.");
        }
        Ok(())
    }

    fn write_thunks_and_sentinel(runner: &Runner) {
        // Imports: each thunk makes a system call (`int 0x80; ret`).
        let thunks = runner.entries.len() as u64 + 1;
        runner.reserve(THUNK_BASE as u64, thunks * THUNK_STRIDE as u64);
        let mut code = Vec::with_capacity((thunks * THUNK_STRIDE as u64) as usize);
        for _ in 0..thunks {
            code.extend_from_slice(&[0xCD, 0x80, 0xC3, 0x90]);
        }
        runner.write(THUNK_BASE as u64, &code);
        // Small functions the subsystem has machine code for run as that code,
        // after the thunks: called millions of times, they are far faster
        // without a system call.
        {
            let thunk_end = (THUNK_BASE as u64 + thunks * THUNK_STRIDE as u64 + PAGE - 1) & !(PAGE - 1);
            let mut leaves: Vec<u8> = Vec::new();
            let mut placed: Vec<(&'static [u8], u64)> = Vec::new();
            let mut bound = 0;
            for entry in runner.entries.iter().filter(|e| e.slot_va != 0) {
                let Some(native) = runner.syscalls.native(runner.x64, &entry.dll, &entry.name) else { continue };
                // Code with a slow path is placed once for each import (it
                // jumps to that import's thunk).
                let shared = (!native.slow).then(|| placed.iter().find(|(code, _)| core::ptr::eq(*code, native.code))).flatten();
                let at = match shared {
                    Some(&(_, at)) => at,
                    None => {
                        let at = thunk_end + leaves.len() as u64;
                        leaves.extend_from_slice(&otw_vm::kernel::syscall::placed(native, at, entry.thunk_va as u64));
                        leaves.resize((leaves.len() + 15) & !15, 0xCC);
                        if !native.slow {
                            placed.push((native.code, at));
                        }
                        at
                    }
                };
                runner.syscalls.native_placed(native, at);
                let slot_size = if runner.x64 { 8 } else { 4 };
                runner.write(entry.slot_va as u64, &at.to_le_bytes()[..slot_size]);
                bound += 1;
            }
            runner.code.set((THUNK_BASE as u64, thunk_end + leaves.len() as u64));
            if !leaves.is_empty() {
                runner.reserve(thunk_end, leaves.len() as u64);
                runner.write(thunk_end, &leaves);
                log!("OTW kernel: {bound} imports run as machine code");
            }
        }
        // Where callbacks return.
        runner.reserve(CALLBACK_RETURN, PAGE);
        runner.write(CALLBACK_RETURN, &[0xCD, 0x81]);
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
        match param {
            None => {
                let mut sp = top & !0xF;
                if x64 {
                    sp -= 8;
                    runner.write(sp, &return_thunk.to_le_bytes());
                } else {
                    sp -= 4;
                    runner.write(sp, &(return_thunk as u32).to_le_bytes());
                }
                UserRegs::new(x64, entry, sp)
            }
            Some(param) if x64 => {
                let rsp = ((top - 0x40) & !0xF) - 8;
                runner.write(rsp, &return_thunk.to_le_bytes());
                let mut regs = UserRegs::new(true, entry, rsp);
                regs.rcx = param;
                regs
            }
            Some(param) => {
                let esp = top - 0x10;
                runner.write(esp, &(return_thunk as u32).to_le_bytes());
                runner.write(esp + 4, &(param as u32).to_le_bytes());
                UserRegs::new(false, entry, esp)
            }
        }
    }

    fn dll_init_caller(x64: bool, _tib: u64, sp: u64) -> UserRegs {
        UserRegs::new(x64, 0, sp)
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
                let thunk = regs.rip.wrapping_sub(2);
                let teb = crate::sched::current().gs_base;
                let args = [regs.rcx, regs.rdx, regs.r8, regs.r9];
                if let Some((value, return_address)) = runner.lockless_call(thunk, teb, &args, Some(regs.rsp)) {
                    regs.rax = value;
                    regs.rsp += 8;
                    regs.rip = return_address;
                    continue;
                }
                // A call that ends the process, noted before it waits for
                // the lock (#583).
                runner.note_exit_call(thunk, [regs.rcx, regs.rdx], regs.rsp);
            }
            return vector == arch::TIMER_VECTOR || vector == arch::WAKE_VECTOR;
        }
    }

    fn step_sync(runner: &Runner, regs: &mut UserRegs) -> UserStep {
        let _tag = (crate::profile::on() && regs.vector == 14)
            .then(|| crate::sched::tagged(crate::profile::tag("[page fault]")));
        match regs.vector as u8 {
            arch::SYSTEM_CALL_VECTOR => UserStep::SystemCall { thunk: regs.rip.wrapping_sub(2) },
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
            6 if runner.x64 && system_service(runner, regs) => UserStep::Resume,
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
        // x64: the first four in RCX, RDX, R8, R9, the rest above the return
        // address and the 32-byte home area. 32-bit: all on the stack.
        if x64 && index < 4 {
            Some([regs.rcx, regs.rdx, regs.r8, regs.r9][index])
        } else if x64 {
            runner.read_u64(regs.rsp + 8 + index as u64 * 8)
        } else {
            runner.read_u32(regs.rsp + 4 + index as u64 * 4).map(u64::from)
        }
    }

    fn complete_call(regs: &mut UserRegs, x64: bool, return_address: u64, outcome: &ApiOutcome) {
        if x64 {
            regs.rax = outcome.wide.unwrap_or_else(|| widen(outcome.value));
            regs.rsp += 8;
        } else {
            regs.rax = outcome.value as u64;
            // A 64-bit result comes back in EDX:EAX.
            if let Some(wide) = outcome.wide {
                regs.rdx = wide >> 32;
            }
            regs.rsp += 4 + outcome.arg_count as u64 * 4;
        }
        regs.rip = return_address;
    }

    fn setup_callback(
        runner: &Runner,
        caller: &UserRegs,
        function: u64,
        args: &[u64],
        ebp: Option<u64>,
        ecx: Option<u64>,
    ) -> Box<UserRegs> {
        let mut sp = (caller.rsp - 0x200) & !0xF;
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
            let stack_args = args.len().saturating_sub(4);
            // Home area, stack arguments, return address; RSP = 8 (mod 16)
            // at entry.
            sp -= ((32 + stack_args * 8 + 15) & !15) as u64;
            for (i, &value) in args.iter().enumerate().skip(4) {
                runner.write(sp + 32 + (i as u64 - 4) * 8, &value.to_le_bytes());
            }
            sp -= 8;
            runner.write(sp, &CALLBACK_RETURN.to_le_bytes());
            let get = |i: usize| args.get(i).copied().unwrap_or(0);
            regs.rcx = get(0);
            regs.rdx = get(1);
            regs.r8 = get(2);
            regs.r9 = get(3);
        } else {
            for &value in args.iter().rev() {
                sp -= 4;
                runner.write(sp, &(value as u32).to_le_bytes());
            }
            sp -= 4;
            runner.write(sp, &(CALLBACK_RETURN as u32).to_le_bytes());
            regs.rbp = ebp.unwrap_or(caller.rbp);
            regs.rcx = ecx.unwrap_or(0);
        }
        regs.rsp = sp;
        regs
    }

    fn longjmp_resume(regs: &UserRegs) -> Resume {
        Resume {
            eip: CALLBACK_RETURN as u32,
            esp: regs.rsp as u32,
            ebp: regs.rbp as u32,
            regs: Some([regs.rax, regs.rbx, regs.rcx, regs.rdx, regs.rsi, regs.rdi].map(|r| r as u32)),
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
    fn float_args(args: &[u64], floats: &[bool], x64: bool) -> (Vec<u64>, Vec<(usize, u64)>) {
        let vectors = if x64 { args.iter().enumerate().take(4).filter(|&(i, _)| floats.get(i).copied().unwrap_or(false)).map(|(i, &bits)| (i, bits)).collect() } else { Vec::new() };
        (args.to_vec(), vectors)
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

    fn resume_from_full(registers: &FullRegisters) -> Resume {
        Resume {
            eip: registers.rip as u32,
            esp: registers.gpr[4] as u32,
            ebp: registers.gpr[5] as u32,
            regs: None,
        }
    }

    fn apply_resume(regs: &mut UserRegs, _teb: u64, resume: Resume, full: Option<FullRegisters>) {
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
    FullRegisters {
        gpr: [
            regs.rax, regs.rcx, regs.rdx, regs.rbx, regs.rsp, regs.rbp, regs.rsi, regs.rdi, regs.r8, regs.r9, regs.r10,
            regs.r11, regs.r12, regs.r13, regs.r14, regs.r15,
        ],
        rip: regs.rip,
        eflags: regs.rflags,
        mxcsr: u32::from_le_bytes(regs.fx[24..28].try_into().unwrap()),
        xmm,
        ..FullRegisters::default()
    }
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
        // Arithmetic flags from the context; interrupts stay on.
        regs.rflags = (full.eflags & 0xCD5) | 0x202;
    }
    // Only MXCSR's defined bits: a reserved one set by the program
    // (NtContinue, SetThreadContext) would make the kernel's fxrstor fault.
    regs.fx[24..28].copy_from_slice(&(full.mxcsr & 0xFFFF).to_le_bytes());
    for (i, x) in full.xmm.iter().enumerate() {
        regs.fx[160 + i * 16..176 + i * 16].copy_from_slice(x);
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
/// returns to the stub's caller). False if it is not one.
fn system_service(runner: &Runner, regs: &mut UserRegs) -> bool {
    if runner.read(regs.rip, 2).as_deref() != Some(&[0x0F, 0x05]) {
        return false;
    }
    match runner.syscalls.service_thunk(regs.rax as u32) {
        Some(thunk) => {
            regs.rcx = regs.r10;
            regs.rip = thunk;
        }
        None => {
            // STATUS_INVALID_SYSTEM_SERVICE, as Windows answers.
            regs.rax = 0xC000_001C;
            regs.rip += 2;
        }
    }
    true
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
    let (code, params): (u32, Vec<u64>) = match vector {
        0 => (eh::STATUS_INTEGER_DIVIDE_BY_ZERO, Vec::new()),
        3 => (0x8000_0003, Vec::new()),
        4 => (0xC000_0095, Vec::new()),
        6 => (0xC000_001D, Vec::new()),
        13 => (eh::STATUS_ACCESS_VIOLATION, vec![0, u64::MAX]),
        // Read 0, write 1, execute 8 (DEP).
        14 => (
            eh::STATUS_ACCESS_VIOLATION,
            vec![if regs.error & 0x10 != 0 { 8 } else { (regs.error >> 1) & 1 }, regs.fault_address],
        ),
        16 | 19 => (0xC000_0090, Vec::new()),
        _ => (eh::STATUS_ACCESS_VIOLATION, vec![0, 0]),
    };
    // A breakpoint reports the int3 itself.
    let at = if vector == 3 { regs.rip - 1 } else { regs.rip };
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
        let rsp = full.gpr[4];
        let base = rsp.wrapping_sub(0x200 + (context64::RECORD_SIZE + context64::CONTEXT_SIZE) as u64) & !0xF;
        let record = base + 0x30;
        let context = (record + context64::RECORD_SIZE as u64 + 15) & !15;
        let written = runner.write(record, &context64::record(code, 0, at, &params))
            && runner.write(context, &context64::encode(&full))
            && runner.write(base, &at.to_le_bytes());
        if !written {
            return runner.fail_step(format!("{} at {at:#x} (cannot raise it)", exception_name(vector)));
        }
        regs.rsp = base;
        regs.rcx = record;
        regs.rdx = context;
    } else {
        let esp = regs.rsp as u32;
        let base = esp.wrapping_sub(0x40 + 12 + eh::RECORD_SIZE + eh::CONTEXT_SIZE) & !0xF;
        let (record, context) = (base + 12, base + 12 + eh::RECORD_SIZE);
        let mut frame = vec![0u8; (12 + eh::RECORD_SIZE + eh::CONTEXT_SIZE) as usize];
        let mut put = |offset: u32, value: u32| frame[offset as usize..offset as usize + 4].copy_from_slice(&value.to_le_bytes());
        put(0, at as u32);
        put(4, record);
        put(8, context);
        put(12, code);
        put(12 + 12, at as u32);
        put(12 + 16, params.len() as u32);
        for (i, p) in params.iter().enumerate() {
            put(12 + 20 + i as u32 * 4, *p as u32);
        }
        let c = 12 + eh::RECORD_SIZE;
        put(c, 0x0001_0007); // CONTEXT_FULL
        for (offset, value) in [
            (eh::CTX_EDI, regs.rdi),
            (eh::CTX_ESI, regs.rsi),
            (eh::CTX_EBX, regs.rbx),
            (eh::CTX_EDX, regs.rdx),
            (eh::CTX_ECX, regs.rcx),
            (eh::CTX_EAX, regs.rax),
            (eh::CTX_EBP, regs.rbp),
            (eh::CTX_EFLAGS, regs.rflags),
            (eh::CTX_ESP, regs.rsp),
            (eh::CTX_EIP, at),
        ] {
            put(c + offset, value as u32);
        }
        put(c + 0xBC, arch::USER_CODE32 as u32);
        put(c + 0xC8, arch::USER_DATA as u32);
        if !runner.write(base as u64, &frame) {
            return runner.fail_step(format!("{} at {at:#x} (cannot raise it)", exception_name(vector)));
        }
        regs.rsp = base as u64;
    }
    regs.rip = runner.dispatcher;
    UserStep::Resume
}

fn exception_name(vector: u8) -> &'static str {
    match vector {
        0 => "division by zero",
        3 => "breakpoint",
        6 => "invalid instruction",
        13 => "protection fault",
        14 => "access violation",
        _ => "exception",
    }
}
