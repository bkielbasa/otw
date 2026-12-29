//! x86 programs on the aarch64 kernel: 32-bit ones (`0x14C`, #1323) and
//! x64 ones (`0x8664`, #1338). Their threads run under `otw-x86emu`.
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
//! faults are the ones the x86_64 kernel's CPU makes (`otw_kernel::abi32`
//! for a 32-bit thread, `abi64` for an x64 one): `int 0x80` at an import
//! thunk is the system call, `int 0x81` the callback return, an x64
//! thread's `syscall` NTDLL's door to a service, so the rest of the
//! runner (arguments, returns, callbacks, threads, SEH and x64 unwinding,
//! which is OTW's code reading the program's tables) is the x86_64
//! kernel's path for the same program.
//!
//! In EL0 the interpreter would need a copy of itself mapped into every
//! process, its CPU state kept from the program, and a system call per
//! exit; in the kernel it is a function call, and the guest cannot reach
//! the interpreter's state at all.

use alloc::boxed::Box;
use alloc::format;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use otw_vm::kernel::abi32::{self, vector, Context32, Stop};
use otw_vm::kernel::abi64;
use otw_vm::kernel::eh;
use otw_vm::kernel::memory::{self, ApiOutcome, FullRegisters, Registers, Resume};
use otw_vm::kernel::traps::{self, Raised, Trap};
use otw_vm::kernel::x86emu::{reg, Access, Config, Cpu, Exit, Fault, Mode, Seg};
use otw_vm::kernel::x86guest::{self, user_address};

use crate::paging::AddressSpace;
use crate::runner::{Ended, Runner, UserStep, CALLBACK_RETURN};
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

/// Whether `cpu` runs an x64 program's code.
fn long(cpu: &Cpu) -> bool {
    cpu.mode == Mode::Long64
}

/// What a register of `cpu`'s width holds of a value.
fn width(cpu: &Cpu) -> u64 {
    if long(cpu) {
        u64::MAX
    } else {
        0xFFFF_FFFF
    }
}

/// The segment whose base is the thread's TEB: GS for an x64 thread, FS
/// for a 32-bit one.
fn teb_segment(long: bool) -> usize {
    if long {
        Seg::Gs as usize
    } else {
        Seg::Fs as usize
    }
}

impl Thread {
    /// A thread at `ip` with its stack pointer at `sp`, its TEB at `teb`,
    /// the selectors and the TEB's segment a thread has on 64-bit Windows:
    /// an x64 (`long`) one's GS base, a 32-bit one's FS base (WOW64).
    pub(crate) fn new(ip: u64, sp: u64, teb: u64, long: bool) -> Box<Self> {
        let mut cpu = Cpu::new();
        cpu.rip = ip;
        cpu.gpr[reg::ESP] = sp;
        let (code, data, fs) = if long {
            cpu.mode = Mode::Long64;
            (abi64::CODE_SELECTOR, abi64::DATA_SELECTOR, abi64::FS_SELECTOR)
        } else {
            (abi32::CODE_SELECTOR, abi32::DATA_SELECTOR, abi32::FS_SELECTOR)
        };
        cpu.selector = [data, code, data, data, fs, data];
        cpu.base[teb_segment(long)] = teb;
        cpu.config = Config { rdtsc: time_stamp, ..Config::default() };
        // The x87 state a Windows thread starts with (as the x86_64
        // kernel's): every exception masked, 53-bit precision; MXCSR
        // 0x1F80 (the interpreter's reset value).
        cpu.ext.fpu.cw = 0x027F;
        Box::new(Thread { cpu, exit: None })
    }

    /// EAX (RAX).
    fn ax(&self) -> u64 {
        self.cpu.gpr[reg::EAX] & width(&self.cpu)
    }

    /// ESP (RSP).
    fn sp(&self) -> u64 {
        self.cpu.gpr[reg::ESP] & width(&self.cpu)
    }

    fn long(&self) -> bool {
        long(&self.cpu)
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

/// The guest's memory as EL0 code would see it (what it may not access
/// is its page fault), with the process's other threads on other CPUs:
/// `otw_kernel::x86guest` (locked instructions atomic, x86's order of
/// loads and stores, the page cache dropped when the space changes).
pub(crate) type Guest<'a> = x86guest::Guest<'a, AddressSpace>;

impl x86guest::Pages for AddressSpace {
    fn user_page(&self, page: u64, write: bool, execute: bool) -> Option<usize> {
        self.user_access(page, write, execute).map(|pointer| pointer as usize)
    }

    fn generation(&self) -> u64 {
        AddressSpace::generation(self)
    }

    fn split_lock(&self) -> &AtomicBool {
        AddressSpace::split_lock(self)
    }

    fn readers(&self) -> &x86guest::Readers {
        AddressSpace::readers(self)
    }
}

/// The reader slot (`x86guest::Guest::reader`) of the run each CPU is in
/// (0: none). The kernel never switches away from a run, so the only task
/// that can be found here in the middle of one is the one running it,
/// stopped for good where an interrupt found it or where it panicked.
static RUNS: [AtomicUsize; crate::apic::MAX_CPUS] = [const { AtomicUsize::new(0) }; crate::apic::MAX_CPUS];

/// The running task stops for good (`Arch::clear_thread_block`): if it
/// stops in the middle of a run of the interpreter, its reader slot is let
/// go, or every unmap in its process would wait for it (#1356).
pub(crate) fn abandon_run() {
    let run = RUNS[crate::apic::cpu_index()].swap(0, Ordering::AcqRel);
    if run != 0 {
        // SAFETY: the slot of the run this task was in, which never goes
        // on; its process's space lives until this thread has stopped.
        unsafe { x86guest::abandon_reader(run as *const AtomicU64) };
    }
}

/// Run the thread's code until something the runner handles (a system
/// call, a callback's return, a fault), as `user::run` and the ARM64
/// `step_unlocked`: true when it stopped only because the process ends
/// or is interrupted.
pub(crate) fn step_unlocked(runner: &Runner, regs: &mut UserRegs) -> bool {
    let thread = thread_mut(regs);
    let long = thread.long();
    loop {
        let started = crate::apic::now_us();
        let before = thread.cpu.retired;
        // A reader of the space for the run (#1356), noted for this CPU
        // with no interrupt in between: a task stopped where one found it
        // has either no slot or one `abandon_run` lets go.
        let index = crate::apic::cpu_index();
        let interrupts = crate::arch::interrupts_enabled();
        crate::arch::disable_interrupts();
        let mut guest = Guest::new(&runner.space, long, index);
        RUNS[index].store(guest.reader() as usize, Ordering::Relaxed);
        if interrupts {
            crate::arch::enable_interrupts();
        }
        let exit = thread.cpu.run(&mut guest, BUDGET);
        crate::arch::disable_interrupts();
        RUNS[index].store(0, Ordering::Relaxed);
        drop(guest);
        if interrupts {
            crate::arch::enable_interrupts();
        }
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
                let at = thread.cpu.rip.wrapping_sub(abi32::INT_LENGTH);
                let cpu = &mut thread.cpu;
                if long {
                    // A call that needs nothing of the process (a clock):
                    // answered without taking the lock, as the x86_64
                    // kernel answers it (#102).
                    let args = [cpu.gpr[reg::ECX], cpu.gpr[reg::EDX], cpu.gpr[reg::R8], cpu.gpr[reg::R8 + 1]];
                    let rsp = cpu.gpr[reg::ESP];
                    if let Some((value, return_address)) = runner.lockless_call(at, cpu.base[Seg::Gs as usize], &args, Some(rsp)) {
                        cpu.gpr[reg::EAX] = value;
                        cpu.gpr[reg::ESP] = rsp + 8;
                        cpu.rip = return_address;
                        if cpu.eflags & memory::EFLAGS_TF != 0 {
                            // The step over the call, for `step_sync` (#2301).
                            thread.exit = Some(Exit::Debug);
                            return false;
                        }
                        continue;
                    }
                    // A call that ends the process, noted before it waits
                    // for the lock (#583).
                    runner.note_exit_call(at, [args[0], args[1]], rsp);
                } else {
                    runner.note_exit_call(at, [0, 0], thread.sp());
                }
            }
            _ => {}
        }
        thread.exit = Some(exit);
        return false;
    }
}

/// The exit [`step_unlocked`] stopped at, with the process's lock:
/// what the x86_64 kernel's CPU makes of it (`abi32::stop_for`,
/// `abi64::stop_for`).
pub(crate) fn step_sync(runner: &Runner, regs: &mut UserRegs) -> UserStep {
    let Some(exit) = thread_mut(regs).exit.take() else { return UserStep::Resume };
    let ip = thread(regs).cpu.rip;
    let long = thread(regs).long();
    let stop = if long { abi64::stop_for(exit) } else { abi32::stop_for(exit) };
    match stop {
        Stop::SystemCall => {
            let at = ip.wrapping_sub(abi32::INT_LENGTH);
            let (start, end) = runner.code.get();
            if (start..end).contains(&at) {
                return UserStep::SystemCall { at };
            }
            software(runner, regs, abi32::SYSTEM_CALL)
        }
        Stop::Service if long => {
            let cpu = &mut thread_mut(regs).cpu;
            // RIP is after the `syscall`, as the CPU leaves it.
            match abi64::service(runner.syscalls.service_thunk(cpu.gpr[reg::EAX] as u32), cpu.gpr[reg::R8 + 2]) {
                Some((thunk, rcx)) => {
                    cpu.gpr[reg::ECX] = rcx;
                    cpu.rip = thunk;
                }
                None => {
                    cpu.gpr[reg::EAX] = abi64::STATUS_INVALID_SYSTEM_SERVICE;
                    if stepping(regs) {
                        return raise_step(runner, regs);
                    }
                }
            }
            UserStep::Resume
        }
        Stop::Service => raise(runner, regs, vector::INVALID_OPCODE, 0, 0),
        Stop::CallbackReturn => UserStep::CallbackReturn(thread(regs).ax()),
        Stop::FastFail => {
            let code = thread(regs).cpu.gpr[reg::ECX] & width(&thread(regs).cpu);
            crate::log!("OTW kernel: {}", eh::fast_fail_message(code, ip - abi32::INT_LENGTH));
            runner.end(Ended::Exited(eh::STATUS_STACK_BUFFER_OVERRUN));
            UserStep::Ended
        }
        Stop::PageFault(fault) => page_fault(runner, regs, fault),
        Stop::Software(n) => software(runner, regs, n),
        Stop::Raise(vector) => raise(runner, regs, vector, 0, 0),
        Stop::Unsupported => {
            unsupported(runner, ip, long);
            raise(runner, regs, vector::INVALID_OPCODE, 0, 0)
        }
        Stop::Resume => UserStep::Resume,
    }
}

/// An `int n` that is not OTW's (`int3` too), RIP after it: what Windows
/// makes of it (`traps::software_interrupt`).
fn software(runner: &Runner, regs: &mut UserRegs, n: u8) -> UserStep {
    let thread = thread_mut(regs);
    let (after, ax, long) = (thread.cpu.rip, thread.ax(), thread.long());
    match traps::software_interrupt(n, after, ax, long) {
        Trap::Raise(raised) => deliver(runner, regs, raised, "software interrupt", 0),
        Trap::GoOn(pc) => {
            thread.cpu.rip = pc;
            UserStep::Resume
        }
    }
}

/// The thread's code runs with the trap flag on.
pub(crate) fn stepping(regs: &UserRegs) -> bool {
    thread(regs).cpu.eflags & memory::EFLAGS_TF != 0
}

/// The trap flag's step at RIP.
pub(crate) fn raise_step(runner: &Runner, regs: &mut UserRegs) -> UserStep {
    raise(runner, regs, vector::DEBUG, 0, 0)
}

/// An instruction the interpreter does not have yet: logged (the first
/// few, with their bytes).
fn unsupported(runner: &Runner, ip: u64, long: bool) {
    if UNSUPPORTED.fetch_add(1, Ordering::Relaxed) < 32 {
        let bytes = runner.read(ip, 15).or_else(|| runner.read(ip, 4)).unwrap_or_default();
        let kind = if long { "x64" } else { "x86" };
        crate::log!("OTW kernel: x86 interpreter: {kind} instruction not implemented at {ip:#x}: {bytes:02x?}");
    }
}

/// A page fault: the page made (a reserved one first touched), copied
/// (a write to a page shared copy-on-write), let run (DEP: code), as for
/// an EL0 fault; else the program's access violation.
fn page_fault(runner: &Runner, regs: &mut UserRegs, fault: Fault) -> UserStep {
    let address = fault.address;
    let (write, execute) = (fault.access == Access::Write, fault.access == Access::Execute);
    let space = &runner.space;
    if user_address(thread(regs).long(), address) {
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
    // A guard page (#2073): the stack grows (the access again), or the
    // guard page's own exception.
    let guard = if execute { None } else { runner.guard_page(regs, address) };
    if guard == Some(0) {
        return UserStep::Resume;
    }
    raise_as(runner, regs, vector::PAGE, abi32::page_error(fault.access), address, guard)
}

/// A fault the program's exception handlers get: the dispatcher runs
/// with the record and the context on the thread's stack, as on the
/// x86_64 kernel (`abi32::dispatch_frame`; an x64 thread's,
/// `abi64::dispatch_frame` with RCX and RDX at them).
fn raise(runner: &Runner, regs: &mut UserRegs, vector: u8, error: u64, fault_address: u64) -> UserStep {
    raise_as(runner, regs, vector, error, fault_address, None)
}

/// [`raise`], with another exception code than the vector's (a guard
/// page's, #2073) when `code_as` says one.
fn raise_as(runner: &Runner, regs: &mut UserRegs, vector: u8, error: u64, fault_address: u64, code_as: Option<u32>) -> UserStep {
    let (code, params) = abi32::exception_for(vector, error, fault_address);
    let pc = thread(regs).cpu.rip;
    let raised = Raised { code: code_as.unwrap_or(code), address: pc, pc, params };
    let raised = traps::as_privileged(raised, vector, error, thread(regs).long(), |at, len| runner.read(at, len));
    let raised = traps::as_floating_point(raised, vector, thread(regs).long(), || x86guest::cpu_registers(&thread(regs).cpu));
    deliver(runner, regs, raised, abi32::exception_name(vector), fault_address)
}

/// The exception `raised` (`name` in the log) given to the program.
fn deliver(runner: &Runner, regs: &mut UserRegs, raised: Raised, name: &str, fault_address: u64) -> UserStep {
    let Raised { code, address, pc: at, params } = raised;
    // The dispatcher runs with `traps::handler_eflags`; whether the
    // context says the trap flag was on is `traps::context_eflags`'
    // (#1562, #2301).
    let stopped_with = u64::from(thread(regs).cpu.eflags);
    thread_mut(regs).cpu.eflags = traps::handler_eflags(stopped_with) as u32;
    let cpu = &thread(regs).cpu;
    let long = long(cpu);
    let eflags = traps::context_eflags(code, stopped_with, long);
    let r = |index: usize| cpu.gpr[index] & width(cpu);
    crate::log!("OTW kernel: {name} at {at:#x} ({fault_address:#x}), {} program", if long { "x64" } else { "x86" });
    runner.log_fault_context(
        at,
        fault_address,
        r(reg::ESP),
        &[("ax", r(reg::EAX)), ("cx", r(reg::ECX)), ("dx", r(reg::EDX)), ("si", r(reg::ESI)), ("di", r(reg::EDI))],
    );
    if runner.dispatcher == 0 {
        return runner.fail_step(format!("{name} at {at:#x}"));
    }
    if long {
        let mut full = x86guest::cpu_registers(cpu);
        full.rip = at;
        full.eflags = eflags;
        let (rsp, record, context, frame) = abi64::dispatch_frame(code, address, &params, &full);
        if !runner.write(rsp, &frame) {
            return runner.fail_step(format!("{name} at {at:#x} (cannot raise it)"));
        }
        let cpu = &mut thread_mut(regs).cpu;
        cpu.gpr[reg::ESP] = rsp;
        cpu.gpr[reg::ECX] = record;
        cpu.gpr[reg::EDX] = context;
        cpu.rip = runner.dispatcher;
        return UserStep::Resume;
    }
    let r = |index: usize| r(index) as u32;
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
        eflags: eflags as u32,
        cs: abi32::CODE_SELECTOR,
        ss: abi32::DATA_SELECTOR,
    };
    let (base, frame) = abi32::dispatch_frame(code, address as u32, &params, &context);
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
// kernel's x86 and x64 processes).

pub(crate) fn init_thread_regs(runner: &Runner, x64: bool, tib: u64, top: u64, entry: u64, param: Option<u64>, return_thunk: u64) -> UserRegs {
    if x64 {
        let (rsp, stack) = abi64::thread_stack(top, param, return_thunk);
        runner.write(rsp, &stack);
        let mut thread = Thread::new(entry, rsp, tib, true);
        thread.cpu.gpr[reg::ECX] = param.unwrap_or(0);
        return regs(thread);
    }
    let (esp, stack) = abi32::thread_stack(top, param, return_thunk);
    runner.write(esp, &stack);
    regs(Thread::new(entry, esp, tib, false))
}

pub(crate) fn dll_init_caller(x64: bool, tib: u64, sp: u64) -> UserRegs {
    regs(Thread::new(0, sp, tib, x64))
}

pub(crate) fn stack_pointer(regs: &UserRegs) -> u64 {
    thread(regs).sp()
}

pub(crate) fn set_pc(regs: &mut UserRegs, pc: u64) {
    thread_mut(regs).cpu.rip = pc;
}

pub(crate) fn return_value(regs: &UserRegs) -> u64 {
    thread(regs).ax()
}

pub(crate) fn read_return_address(runner: &Runner, regs: &UserRegs) -> Option<u64> {
    let thread = thread(regs);
    if thread.long() {
        runner.read_u64(thread.sp())
    } else {
        runner.read_u32(thread.sp()).map(u64::from)
    }
}

pub(crate) fn read_arg(runner: &Runner, regs: &UserRegs, index: usize) -> Option<u64> {
    let thread = thread(regs);
    if thread.long() {
        let g = &thread.cpu.gpr;
        abi64::argument([g[reg::ECX], g[reg::EDX], g[reg::R8], g[reg::R8 + 1]], thread.sp(), index, |at| runner.read_u64(at))
    } else {
        abi32::argument(thread.sp(), index, |at| runner.read_u32(at))
    }
}

pub(crate) fn complete_call(regs: &mut UserRegs, return_address: u64, outcome: &ApiOutcome) {
    let cpu = &mut thread_mut(regs).cpu;
    if long(cpu) {
        (cpu.gpr[reg::EAX], cpu.gpr[reg::ESP]) = abi64::call_return(cpu.gpr[reg::ESP], outcome);
        cpu.rip = return_address;
        return;
    }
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
/// #541), returning to `int 0x81`. A 32-bit one: its arguments on the
/// stack under a gap, EBP and ECX as asked; an x64 one: RCX, RDX, R8, R9,
/// the home area and the rest on the stack (`abi64::callback_frame`).
pub(crate) fn setup_callback(runner: &Runner, caller: &UserRegs, function: u64, args: &[u64], ebp: Option<u64>, ecx: Option<u64>) -> Box<UserRegs> {
    let from = &thread(caller).cpu;
    let long = long(from);
    let mut cpu = Cpu::new();
    cpu.mode = from.mode;
    cpu.ext = from.ext.clone();
    cpu.selector = from.selector;
    cpu.base = from.base;
    cpu.config = from.config;
    if cpu.base[teb_segment(long)] == 0 {
        cpu.base[teb_segment(long)] = runner.current_tib();
    }
    let mut full = x86guest::cpu_registers(&cpu);
    otw_vm::kernel::levels::inherit_nonvolatile(&mut full, &x86guest::cpu_registers(from), long);
    x86guest::set_cpu_registers(&mut cpu, &full, false);
    if long {
        let (rsp, stack, registers) = abi64::callback_frame(from.gpr[reg::ESP], args, CALLBACK_RETURN);
        runner.write(rsp, &stack);
        cpu.gpr[reg::ESP] = rsp;
        for (index, value) in [reg::ECX, reg::EDX, reg::R8, reg::R8 + 1].into_iter().zip(registers) {
            cpu.gpr[index] = value;
        }
    } else {
        let (esp, stack) = abi32::callback_stack(from.gpr[reg::ESP] & 0xFFFF_FFFF, args, CALLBACK_RETURN);
        runner.write(esp, &stack);
        cpu.gpr[reg::ESP] = esp;
        cpu.gpr[reg::EBP] = ebp.unwrap_or(from.gpr[reg::EBP]) & 0xFFFF_FFFF;
        cpu.gpr[reg::ECX] = ecx.unwrap_or(0) & 0xFFFF_FFFF;
    }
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
        eflags: None,
    }
}

pub(crate) fn xmm(regs: &UserRegs, index: usize) -> u64 {
    thread(regs).cpu.ext.xmm[index.min(15)] as u64
}

pub(crate) fn set_vector(regs: &mut UserRegs, index: usize, bits: u64) {
    thread_mut(regs).cpu.ext.xmm[index.min(15)] = bits as u128;
}

/// The arguments of a call with floating-point ones: a 32-bit call's all
/// on the stack, as any value; an x64 call's first four floats in XMM0-3
/// besides (`abi64::float_args`).
pub(crate) fn float_args(x64: bool, args: &[u64], floats: &[bool]) -> (Vec<u64>, Vec<(usize, u64)>) {
    if x64 {
        abi64::float_args(args, floats)
    } else {
        (args.to_vec(), Vec::new())
    }
}

/// A call's floating-point result: an x64 one's XMM0; a 32-bit one's
/// ST0, rounded to a double.
pub(crate) fn float_result(regs: &UserRegs) -> u64 {
    if thread(regs).long() {
        return xmm(regs, 0);
    }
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

/// The interpreter's registers (`x86guest::cpu_registers`): what
/// GetThreadContext, a suspension and the crash dump take of the thread
/// (#1341). Never while the interpreter runs: a thread on a CPU of its
/// own parks them in `suspend` itself between runs, with the lock
/// (`Runner::hold_if_suspended`), and another thread reads them only off
/// the CPU or in a call, which cannot end without the lock the reader
/// holds (`Runner::thread_registers`).
pub(crate) fn to_full_registers(regs: &UserRegs) -> FullRegisters {
    x86guest::cpu_registers(&thread(regs).cpu)
}

pub(crate) fn from_full_registers(regs: &mut UserRegs, full: &FullRegisters, teb: u64, with_pc: bool) {
    let cpu = &mut thread_mut(regs).cpu;
    x86guest::set_cpu_registers(cpu, full, with_pc);
    if teb != 0 {
        cpu.base[teb_segment(long(cpu))] = teb;
    }
}

pub(crate) fn resume_from_full(full: &FullRegisters) -> Resume {
    Resume { eip: full.rip as u32, esp: full.gpr[reg::ESP] as u32, ebp: full.gpr[reg::EBP] as u32, regs: None, eflags: None }
}

pub(crate) fn apply_resume(regs: &mut UserRegs, teb: u64, resume: Resume, full: Option<Box<FullRegisters>>) {
    if let Some(full) = full {
        return from_full_registers(regs, &full, teb, true);
    }
    let cpu = &mut thread_mut(regs).cpu;
    if let Some([eax, ebx, ecx, edx, esi, edi]) = resume.regs {
        for (index, value) in [(reg::EAX, eax), (reg::EBX, ebx), (reg::ECX, ecx), (reg::EDX, edx), (reg::ESI, esi), (reg::EDI, edi)] {
            cpu.gpr[index] = value as u64;
        }
    }
    if let Some(eflags) = resume.eflags {
        cpu.eflags = memory::merge_eflags(cpu.eflags, eflags, memory::USER_EFLAGS_32);
    }
    cpu.gpr[reg::ESP] = resume.esp as u64;
    cpu.gpr[reg::EBP] = resume.ebp as u64;
    cpu.rip = resume.eip as u64;
    if teb != 0 {
        cpu.base[teb_segment(long(cpu))] = teb;
    }
}
