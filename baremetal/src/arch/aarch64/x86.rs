//! 32-bit x86 (`0x14C`) programs on the aarch64 kernel (#1323): their
//! threads run under `otw-x86emu`.
//!
//! The interpreter runs in the kernel (EL1), on the thread's own kernel
//! task and stack, in place of `user::run`: a thread of an x86 process
//! is an ARM64 thread whose `UserRegs` carry an x86 CPU ([`Thread`])
//! instead of the registers `user::run` loads. Every access the guest
//! makes goes through [`Guest`], which lets it only where code at EL0
//! could go (`AddressSpace::user_access`: mapped, readable at EL0,
//! writable for a write, not UXN for a fetch, which keeps DEP); anything
//! else stops the run as the guest's page fault, and the runner handles
//! it as it handles an EL0 one (a page made, a copy-on-write copy, code
//! let run, or the program's access violation). The exits that are not
//! faults are the ones the x86_64 kernel's CPU makes (`otw_kernel::abi32`):
//! `int 0x80` at an import thunk is the system call, `int 0x81` the
//! callback return, so the rest of the runner (arguments, stdcall
//! returns, callbacks, threads, SEH) is the x86_64 kernel's 32-bit path.
//!
//! In EL0 the interpreter would need a copy of itself mapped into every
//! process, its CPU state kept from the program, and a system call per
//! exit; in the kernel it is a function call, and the guest cannot reach
//! the interpreter's state at all.

use alloc::boxed::Box;
use alloc::format;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use otw_vm::kernel::abi32::{self, vector, Context32};
use otw_vm::kernel::eh;
use otw_vm::kernel::memory::{ApiOutcome, FullRegisters, Registers, Resume};
use otw_vm::kernel::x86emu::{reg, Access, Config, Cpu, Exit, Fault, Memory, Seg};

use crate::paging::AddressSpace;
use crate::runner::{Ended, Runner, UserStep, CALLBACK_RETURN, PAGE};
use crate::user::UserRegs;

/// Instructions run between looks at the scheduler (and whether the
/// process ends): the interpreter runs in the kernel, where the timer
/// does not preempt it.
const BUDGET: u64 = 200_000;

/// An x86 thread's CPU, and what last stopped it.
pub(crate) struct Thread {
    pub(crate) cpu: Cpu,
    exit: Option<Exit>,
}

/// Instructions run and microseconds spent running them, since boot
/// (the log shows the rate as each x86 process ends).
static RETIRED: AtomicU64 = AtomicU64::new(0);
static MICROS: AtomicU64 = AtomicU64::new(0);
/// The instructions not implemented yet that programs ran (logged).
static UNSUPPORTED: AtomicU64 = AtomicU64::new(0);

fn time_stamp(_retired: u64) -> u64 {
    // A 1 GHz time stamp counter.
    crate::apic::now_us().wrapping_mul(1000)
}

impl Thread {
    /// A thread at `eip` with ESP `esp`, its TEB at `teb` (FS's base),
    /// the selectors a 32-bit thread has under WOW64.
    pub(crate) fn new(eip: u64, esp: u64, teb: u64) -> Box<Self> {
        let mut cpu = Cpu::new();
        cpu.rip = eip;
        cpu.gpr[reg::ESP] = esp;
        let (code, data, fs) = (abi32::CODE_SELECTOR, abi32::DATA_SELECTOR, abi32::FS_SELECTOR);
        cpu.selector = [data, code, data, data, fs, data];
        cpu.base[Seg::Fs as usize] = teb;
        cpu.config = Config { rdtsc: time_stamp, ..Config::default() };
        // The x87 state a Windows thread starts with (as the x86_64
        // kernel's): every exception masked, 53-bit precision.
        cpu.ext.fpu.cw = 0x027F;
        Box::new(Thread { cpu, exit: None })
    }

    fn eax(&self) -> u64 {
        self.cpu.gpr[reg::EAX] & 0xFFFF_FFFF
    }

    fn esp(&self) -> u64 {
        self.cpu.gpr[reg::ESP] & 0xFFFF_FFFF
    }
}

/// UserRegs for an x86 thread.
pub(crate) fn regs(thread: Box<Thread>) -> UserRegs {
    let mut regs = UserRegs::new(false, 0, 0);
    regs.x86 = Some(thread);
    regs
}

fn thread(regs: &UserRegs) -> &Thread {
    regs.x86.as_deref().expect("an x86 thread")
}

fn thread_mut(regs: &mut UserRegs) -> &mut Thread {
    regs.x86.as_deref_mut().expect("an x86 thread")
}

/// The guest's memory as EL0 code would see it: what it may not access
/// is its page fault. The last page of each kind of access is kept for
/// one run of the interpreter (the page tables change only in the
/// runner, between runs, as the process's threads take turns).
pub(crate) struct Guest<'a> {
    space: &'a AddressSpace,
    /// (page, the kernel's address of it) for reads, writes, fetches.
    cache: [(u64, usize); 3],
}

const NO_PAGE: u64 = u64::MAX;

impl<'a> Guest<'a> {
    pub(crate) fn new(space: &'a AddressSpace) -> Self {
        Guest { space, cache: [(NO_PAGE, 0); 3] }
    }

    /// The kernel's address of the page at `address` for `access`.
    fn page(&mut self, address: u64, access: Access) -> Result<usize, Fault> {
        let page = address & !(PAGE - 1);
        let kind = access as usize;
        if self.cache[kind].0 == page {
            return Ok(self.cache[kind].1);
        }
        // A 32-bit program's addresses are below 4 GiB.
        let found = (address >> 32 == 0)
            .then(|| self.space.user_access(page, access == Access::Write, access == Access::Execute))
            .flatten();
        match found {
            Some(pointer) => {
                self.cache[kind] = (page, pointer as usize);
                Ok(pointer as usize)
            }
            None => Err(Fault { address, access }),
        }
    }
}

impl Memory for Guest<'_> {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        let mut done = 0;
        while done < buf.len() {
            let at = address + done as u64;
            let page = self.page(at, Access::Read)?;
            let n = (buf.len() - done).min((PAGE - (at & (PAGE - 1))) as usize);
            // SAFETY: the kernel's map of a frame the program may read.
            unsafe { core::ptr::copy_nonoverlapping((page + (at & (PAGE - 1)) as usize) as *const u8, buf[done..].as_mut_ptr(), n) };
            done += n;
        }
        Ok(())
    }

    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault> {
        // All of it or nothing: both pages first.
        let last = address + data.len().max(1) as u64 - 1;
        let first_page = self.page(address, Access::Write)?;
        let second_page = if last & !(PAGE - 1) != address & !(PAGE - 1) { Some(self.page(last, Access::Write)?) } else { None };
        let split = ((PAGE - (address & (PAGE - 1))) as usize).min(data.len());
        // SAFETY: the kernel's map of frames the program may write.
        unsafe {
            core::ptr::copy_nonoverlapping(data.as_ptr(), (first_page + (address & (PAGE - 1)) as usize) as *mut u8, split);
            if let Some(second) = second_page {
                core::ptr::copy_nonoverlapping(data[split..].as_ptr(), second as *mut u8, data.len() - split);
            }
        }
        Ok(())
    }

    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        let page = self.page(address, Access::Execute)?;
        let n = buf.len().min((PAGE - (address & (PAGE - 1))) as usize);
        // SAFETY: the kernel's map of a frame the program may run.
        unsafe { core::ptr::copy_nonoverlapping((page + (address & (PAGE - 1)) as usize) as *const u8, buf.as_mut_ptr(), n) };
        Ok(n)
    }
}

/// Run the thread's code until something the runner handles (a system
/// call, a callback's return, a fault), as `user::run` and the ARM64
/// `step_unlocked`: true when it stopped only because the process ends
/// or is interrupted.
pub(crate) fn step_unlocked(runner: &Runner, regs: &mut UserRegs) -> bool {
    let thread = thread_mut(regs);
    loop {
        let started = crate::apic::now_us();
        let before = thread.cpu.retired;
        let exit = thread.cpu.run(&mut Guest::new(&runner.space), BUDGET);
        RETIRED.fetch_add(thread.cpu.retired - before, Ordering::Relaxed);
        MICROS.fetch_add(crate::apic::now_us() - started, Ordering::Relaxed);
        match exit {
            Exit::Limit => {
                crate::sched::yield_now();
                if runner.ending() || runner.interrupted() {
                    return true;
                }
                continue;
            }
            Exit::Interrupt(abi32::SYSTEM_CALL) => {
                // A call that ends the process, noted before it waits for
                // the lock (#583).
                let thunk = thread.cpu.rip.wrapping_sub(abi32::INT_LENGTH);
                runner.note_exit_call(thunk, [0, 0], thread.esp());
            }
            _ => {}
        }
        thread.exit = Some(exit);
        return false;
    }
}

/// The exit [`step_unlocked`] stopped at, with the process's lock:
/// what the x86_64 kernel's CPU makes of it (`abi32::stop_for`).
pub(crate) fn step_sync(runner: &Runner, regs: &mut UserRegs) -> UserStep {
    use abi32::Stop;
    let Some(exit) = thread_mut(regs).exit.take() else { return UserStep::Resume };
    let eip = thread(regs).cpu.rip;
    match abi32::stop_for(exit) {
        Stop::SystemCall => {
            let thunk = eip.wrapping_sub(abi32::INT_LENGTH);
            let (start, end) = runner.code.get();
            if (start..end).contains(&thunk) {
                return UserStep::SystemCall { thunk };
            }
            raise_at_int(runner, regs)
        }
        Stop::CallbackReturn => UserStep::CallbackReturn(thread(regs).eax()),
        Stop::FastFail => {
            let code = thread(regs).cpu.gpr[reg::ECX] & 0xFFFF_FFFF;
            crate::log!("OTW kernel: {}", eh::fast_fail_message(code, eip - abi32::INT_LENGTH));
            runner.end(Ended::Exited(eh::STATUS_STACK_BUFFER_OVERRUN));
            UserStep::Ended
        }
        Stop::PageFault(fault) => page_fault(runner, regs, fault),
        Stop::Raise { at_int: true, .. } => raise_at_int(runner, regs),
        Stop::Raise { vector, at_int: false } => raise(runner, regs, vector, 0, 0),
        Stop::Unsupported => {
            unsupported(runner, eip);
            raise(runner, regs, vector::INVALID_OPCODE, 0, 0)
        }
        Stop::Resume => UserStep::Resume,
    }
}

/// An `int n` that is not OTW's: as the CPU's closed gate, a protection
/// fault at the instruction.
fn raise_at_int(runner: &Runner, regs: &mut UserRegs) -> UserStep {
    let cpu = &mut thread_mut(regs).cpu;
    cpu.rip = cpu.rip.wrapping_sub(abi32::INT_LENGTH);
    raise(runner, regs, vector::PROTECTION, 0, 0)
}

/// An instruction the interpreter does not have yet: logged (the first
/// few, with their bytes).
fn unsupported(runner: &Runner, eip: u64) {
    if UNSUPPORTED.fetch_add(1, Ordering::Relaxed) < 32 {
        let bytes = runner.read(eip, 15).or_else(|| runner.read(eip, 4)).unwrap_or_default();
        crate::log!("OTW kernel: x86 interpreter: instruction not implemented at {eip:#x}: {bytes:02x?}");
    }
}

/// A page fault: the page made (a reserved one first touched), copied
/// (a write to a page shared copy-on-write), let run (DEP: code), as for
/// an EL0 fault; else the program's access violation.
fn page_fault(runner: &Runner, regs: &mut UserRegs, fault: Fault) -> UserStep {
    let address = fault.address;
    let (write, execute) = (fault.access == Access::Write, fault.access == Access::Execute);
    let space = &runner.space;
    if address >> 32 == 0 {
        if !space.is_mapped(address) {
            runner.fault_in(address);
        }
        if write && space.is_mapped(address) && space.user_access(address, true, false).is_none() {
            space.copy_on_write(address);
        }
        if execute && space.is_mapped(address) && space.user_access(address, false, true).is_none() {
            runner.may_run(regs, address);
        }
        if space.user_access(address, write, execute).is_some() {
            return UserStep::Resume;
        }
    }
    raise(runner, regs, vector::PAGE, abi32::page_error(fault.access), address)
}

/// A fault the program's exception handlers get: the dispatcher runs
/// with the record and the context on the thread's stack, as on the
/// x86_64 kernel (`abi32::dispatch_frame`).
fn raise(runner: &Runner, regs: &mut UserRegs, vector: u8, error: u64, fault_address: u64) -> UserStep {
    let (code, params) = abi32::exception_for(vector, error, fault_address);
    let cpu = &thread(regs).cpu;
    let r = |index: usize| (cpu.gpr[index] & 0xFFFF_FFFF) as u32;
    // A breakpoint reports the int3 itself.
    let at = if vector == vector::BREAKPOINT { cpu.rip - 1 } else { cpu.rip };
    let name = abi32::exception_name(vector);
    crate::log!("OTW kernel: {name} at {at:#x} ({fault_address:#x}), x86 program");
    runner.log_fault_context(
        at,
        fault_address,
        r(reg::ESP) as u64,
        &[("eax", r(reg::EAX) as u64), ("ecx", r(reg::ECX) as u64), ("edx", r(reg::EDX) as u64), ("esi", r(reg::ESI) as u64), ("edi", r(reg::EDI) as u64)],
    );
    if runner.dispatcher == 0 {
        return runner.fail_step(format!("{name} at {at:#x}"));
    }
    let context = Context32 {
        eax: r(reg::EAX),
        ecx: r(reg::ECX),
        edx: r(reg::EDX),
        ebx: r(reg::EBX),
        esp: r(reg::ESP),
        ebp: r(reg::EBP),
        esi: r(reg::ESI),
        edi: r(reg::EDI),
        eip: at as u32,
        eflags: cpu.eflags,
        cs: abi32::CODE_SELECTOR,
        ss: abi32::DATA_SELECTOR,
    };
    let (base, frame) = abi32::dispatch_frame(code, at as u32, &params, &context);
    if !runner.write(base as u64, &frame) {
        return runner.fail_step(format!("{name} at {at:#x} (cannot raise it)"));
    }
    let cpu = &mut thread_mut(regs).cpu;
    cpu.gpr[reg::ESP] = base as u64;
    cpu.rip = runner.dispatcher;
    UserStep::Resume
}

/// The rate the interpreter ran at since boot, for the log as an x86
/// process ends.
pub(crate) fn report() {
    static REPORTED: AtomicU64 = AtomicU64::new(0);
    let (retired, micros) = (RETIRED.load(Ordering::Relaxed), MICROS.load(Ordering::Relaxed));
    // Once for each process that ran x86 code.
    if REPORTED.swap(retired, Ordering::Relaxed) == retired {
        return;
    }
    crate::log!(
        "OTW kernel: x86 interpreter: {retired} instructions in {} ms since boot ({} per second), {} not implemented",
        micros / 1000,
        retired * 1_000_000 / micros.max(1),
        UNSUPPORTED.load(Ordering::Relaxed)
    );
}

// The runner's view of an x86 thread (`ArchProcess`, for the aarch64
// kernel's x86 processes).

pub(crate) fn init_thread_regs(runner: &Runner, tib: u64, top: u64, entry: u64, param: Option<u64>, return_thunk: u64) -> UserRegs {
    let (esp, stack) = abi32::thread_stack(top, param, return_thunk);
    runner.write(esp, &stack);
    regs(Thread::new(entry, esp, tib))
}

pub(crate) fn dll_init_caller(tib: u64, sp: u64) -> UserRegs {
    regs(Thread::new(0, sp, tib))
}

pub(crate) fn stack_pointer(regs: &UserRegs) -> u64 {
    thread(regs).esp()
}

pub(crate) fn set_pc(regs: &mut UserRegs, pc: u64) {
    thread_mut(regs).cpu.rip = pc;
}

pub(crate) fn return_value(regs: &UserRegs) -> u64 {
    thread(regs).eax()
}

pub(crate) fn read_return_address(runner: &Runner, regs: &UserRegs) -> Option<u64> {
    runner.read_u32(thread(regs).esp()).map(u64::from)
}

pub(crate) fn read_arg(runner: &Runner, regs: &UserRegs, index: usize) -> Option<u64> {
    abi32::argument(thread(regs).esp(), index, |at| runner.read_u32(at))
}

pub(crate) fn complete_call(regs: &mut UserRegs, return_address: u64, outcome: &ApiOutcome) {
    let cpu = &mut thread_mut(regs).cpu;
    let (eax, edx, esp) = abi32::call_return(cpu.gpr[reg::ESP] & 0xFFFF_FFFF, outcome);
    cpu.gpr[reg::EAX] = eax;
    if let Some(edx) = edx {
        cpu.gpr[reg::EDX] = edx & 0xFFFF_FFFF;
    }
    cpu.gpr[reg::ESP] = esp & 0xFFFF_FFFF;
    cpu.rip = return_address & 0xFFFF_FFFF;
}

/// A callback's CPU: the caller's x87/SSE state, segments and
/// nonvolatile registers (as Windows' code calling back leaves them,
/// #541), its arguments on the stack under a gap, returning to
/// `int 0x81`; EBP and ECX as asked.
pub(crate) fn setup_callback(runner: &Runner, caller: &UserRegs, function: u64, args: &[u64], ebp: Option<u64>, ecx: Option<u64>) -> Box<UserRegs> {
    let from = &thread(caller).cpu;
    let mut cpu = Cpu::new();
    cpu.ext = from.ext.clone();
    cpu.selector = from.selector;
    cpu.base = from.base;
    cpu.config = from.config;
    if cpu.base[Seg::Fs as usize] == 0 {
        cpu.base[Seg::Fs as usize] = runner.current_tib();
    }
    let mut full = to_full(&cpu);
    otw_vm::kernel::levels::inherit_nonvolatile(&mut full, &to_full(from), false);
    from_full(&mut cpu, &full, false);
    let (esp, stack) = abi32::callback_stack(from.gpr[reg::ESP] & 0xFFFF_FFFF, args, CALLBACK_RETURN);
    runner.write(esp, &stack);
    cpu.gpr[reg::ESP] = esp;
    cpu.gpr[reg::EBP] = ebp.unwrap_or(from.gpr[reg::EBP]) & 0xFFFF_FFFF;
    cpu.gpr[reg::ECX] = ecx.unwrap_or(0) & 0xFFFF_FFFF;
    cpu.rip = function;
    Box::new(regs(Box::new(Thread { cpu, exit: None })))
}

pub(crate) fn longjmp_resume(regs: &UserRegs) -> Resume {
    let g = |index: usize| thread(regs).cpu.gpr[index] as u32;
    Resume {
        eip: CALLBACK_RETURN as u32,
        esp: g(reg::ESP),
        ebp: g(reg::EBP),
        regs: Some([g(reg::EAX), g(reg::EBX), g(reg::ECX), g(reg::EDX), g(reg::ESI), g(reg::EDI)]),
    }
}

pub(crate) fn xmm(regs: &UserRegs, index: usize) -> u64 {
    thread(regs).cpu.ext.xmm[index.min(15)] as u64
}

pub(crate) fn set_vector(regs: &mut UserRegs, index: usize, bits: u64) {
    thread_mut(regs).cpu.ext.xmm[index.min(15)] = bits as u128;
}

/// ST0, rounded to a double (a 32-bit call's floating-point result).
pub(crate) fn float_result(regs: &UserRegs) -> u64 {
    let st0 = thread(regs).cpu.ext.fpu.st(0);
    let mut bytes = [0u8; 10];
    bytes[..8].copy_from_slice(&st0.sig.to_le_bytes());
    bytes[8..].copy_from_slice(&st0.se.to_le_bytes());
    otw_vm::kernel::memory::f80_to_f64(bytes).to_bits()
}

pub(crate) fn to_registers(regs: &UserRegs) -> Registers {
    let g = |index: usize| thread(regs).cpu.gpr[index] as u32;
    Registers { eax: g(reg::EAX), ebx: g(reg::EBX), ecx: g(reg::ECX), edx: g(reg::EDX), esi: g(reg::ESI), edi: g(reg::EDI), ebp: g(reg::EBP), esp: g(reg::ESP) }
}

fn to_full(cpu: &Cpu) -> FullRegisters {
    FullRegisters {
        gpr: cpu.gpr,
        rip: cpu.rip,
        eflags: cpu.eflags as u64,
        mxcsr: cpu.ext.mxcsr,
        xmm: cpu.ext.xmm.map(u128::to_le_bytes),
        ..FullRegisters::default()
    }
}

fn from_full(cpu: &mut Cpu, full: &FullRegisters, with_pc: bool) {
    // 32-bit registers: the upper halves stay zero.
    cpu.gpr = full.gpr.map(|value| value & 0xFFFF_FFFF);
    if with_pc {
        cpu.rip = full.rip & 0xFFFF_FFFF;
        // Arithmetic flags and DF from the context; interrupts stay on.
        cpu.eflags = ((full.eflags as u32) & 0xCD5) | 0x202;
    }
    cpu.ext.mxcsr = full.mxcsr & 0xFFFF;
    cpu.ext.xmm = full.xmm.map(u128::from_le_bytes);
}

pub(crate) fn to_full_registers(regs: &UserRegs) -> FullRegisters {
    to_full(&thread(regs).cpu)
}

pub(crate) fn from_full_registers(regs: &mut UserRegs, full: &FullRegisters, teb: u64, with_pc: bool) {
    let cpu = &mut thread_mut(regs).cpu;
    from_full(cpu, full, with_pc);
    if teb != 0 {
        cpu.base[Seg::Fs as usize] = teb;
    }
}

pub(crate) fn resume_from_full(full: &FullRegisters) -> Resume {
    Resume { eip: full.rip as u32, esp: full.gpr[reg::ESP] as u32, ebp: full.gpr[reg::EBP] as u32, regs: None }
}

pub(crate) fn apply_resume(regs: &mut UserRegs, teb: u64, resume: Resume, full: Option<FullRegisters>) {
    if let Some(full) = full {
        return from_full_registers(regs, &full, teb, true);
    }
    let cpu = &mut thread_mut(regs).cpu;
    if let Some([eax, ebx, ecx, edx, esi, edi]) = resume.regs {
        for (index, value) in [(reg::EAX, eax), (reg::EBX, ebx), (reg::ECX, ecx), (reg::EDX, edx), (reg::ESI, esi), (reg::EDI, edi)] {
            cpu.gpr[index] = value as u64;
        }
    }
    cpu.gpr[reg::ESP] = resume.esp as u64;
    cpu.gpr[reg::EBP] = resume.ebp as u64;
    cpu.rip = resume.eip as u64;
    if teb != 0 {
        cpu.base[Seg::Fs as usize] = teb;
    }
}

/// The 32-bit arguments of a call with floating-point ones: all on the
/// stack, as any value.
pub(crate) fn float_args(args: &[u64]) -> (Vec<u64>, Vec<(usize, u64)>) {
    (args.to_vec(), Vec::new())
}
