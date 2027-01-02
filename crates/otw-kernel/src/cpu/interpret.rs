//! The hosted runner's interpreter mode (#1323, #1338): a guest's code
//! runs under `otw-x86emu`, the interpreter the aarch64 kernel runs x86
//! and x64 programs with, instead of Unicorn's translator. `OTW_X86EMU=1`
//! turns it on for every CPU, 32-bit (protected mode) and 64-bit (long
//! mode) alike (the whole test corpus then checks the interpreter against
//! what the programs expect); off, nothing here runs.
//!
//! The interpreter runs the program's own instructions. Unicorn runs the
//! ones OTW hooks (an import thunk, a VxD gate) and every one the
//! interpreter stops at (a fault, a trap, one it does not have): one
//! instruction (`emu_start` with a count of 1) from the same registers,
//! so that its hooks (the system calls, faults made the program's
//! exceptions, pages another thread mapped) do what they always do.
//! Then the interpreter goes on from Unicorn's registers. The memory is
//! Unicorn's, accessed as its regions' rights allow (and DEP's record):
//! what they refuse is left to Unicorn too.
//!
//! Each CPU counts what it interpreted and what it handed over, and logs
//! (`[x86emu]`) every instruction Unicorn ran where the interpreter had
//! stopped without a reason Unicorn shared: one it does not have, or a
//! fault Unicorn did not make.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::x86emu::{Access, Cpu, Exit, Fault, Memory, Mode, Seg};
use unicorn_engine::Prot;

/// Whether CPUs interpret their code: OTW_X86EMU=1.
pub(super) fn wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("OTW_X86EMU").is_ok_and(|v| !v.is_empty() && v != "0"))
}

/// A CPU's interpreter: the addresses Unicorn must run (where OTW has
/// hooks), and its counts.
pub(crate) struct Interpreter {
    /// [start, end) ranges of code OTW hooks.
    hooked: Vec<(u64, u64)>,
    /// Instructions interpreted; handed to Unicorn: at a hooked address,
    /// at a trap (`int`), at a fault both agree on, and where the
    /// interpreter stopped but Unicorn ran on.
    pub(crate) interpreted: std::cell::Cell<u64>,
    pub(crate) hooks: std::cell::Cell<u64>,
    pub(crate) traps: std::cell::Cell<u64>,
    pub(crate) faults: std::cell::Cell<u64>,
    pub(crate) missing: std::cell::Cell<u64>,
    /// The time slice of threads that take turns (#1107), in
    /// instructions (0: none): Unicorn's counts only what it runs. What
    /// is left of it, and whether it ran out (`take_slice`).
    slice: u32,
    left: std::cell::Cell<u32>,
    over: std::cell::Cell<bool>,
}

impl Interpreter {
    pub(crate) fn new(hooked: Vec<(u64, u64)>, slice: u32) -> Self {
        let zero = || std::cell::Cell::new(0);
        let (left, over) = (std::cell::Cell::new(slice), std::cell::Cell::new(false));
        Interpreter { hooked, interpreted: zero(), hooks: zero(), traps: zero(), faults: zero(), missing: zero(), slice, left, over }
    }

    /// Whether the run that just ended was stopped by the time slice
    /// running out (as `CpuFlags::take_slice` for Unicorn's); the next
    /// one begins.
    pub(crate) fn take_slice(&self) -> bool {
        self.over.replace(false)
    }

    /// One more instruction of the slice: false when it is over.
    pub(super) fn tick(&self) -> bool {
        if self.slice == 0 {
            return true;
        }
        let left = self.left.get().saturating_sub(1);
        if left == 0 {
            self.left.set(self.slice);
            self.over.set(true);
            return false;
        }
        self.left.set(left);
        true
    }

    fn hooked(&self, at: u64) -> bool {
        self.hooked.iter().any(|&(start, end)| at >= start && at < end)
    }
}

impl Drop for Interpreter {
    fn drop(&mut self) {
        if self.interpreted.get() + self.hooks.get() > 0 {
            eprintln!(
                "[x86emu] cpu: {} interpreted, to Unicorn: {} hooked, {} traps, {} faults, {} the interpreter lacked",
                self.interpreted.get(),
                self.hooks.get(),
                self.traps.get(),
                self.faults.get(),
                self.missing.get()
            );
        }
    }
}

/// The instructions Unicorn ran where the interpreter had stopped, each
/// logged once.
static LACKED: std::sync::Mutex<Vec<Vec<u8>>> = std::sync::Mutex::new(Vec::new());

/// The guest's memory: Unicorn's, as its regions' rights (and DEP) let
/// the program access it.
struct Guest<'u, 'a> {
    uc: &'u mut Unicorn<'a, ()>,
    /// (begin, end inclusive, rights), by address.
    regions: Vec<(u64, u64, u32)>,
    space: Arc<AddressSpace>,
    dep: bool,
    /// The last page found executable.
    runs: u64,
}

const NO_PAGE: u64 = u64::MAX;

impl<'u, 'a> Guest<'u, 'a> {
    fn new(uc: &'u mut Unicorn<'a, ()>, space: Arc<AddressSpace>) -> Self {
        let mut regions: Vec<(u64, u64, u32)> = uc.mem_regions().unwrap_or_default().iter().map(|r| (r.begin, r.end, r.perms)).collect();
        regions.sort_unstable();
        let dep = space.keeps_data_from_running();
        Guest { uc, regions, space, dep, runs: NO_PAGE }
    }

    /// Whether every byte of [address, address + len) may be accessed
    /// with `rights`.
    fn allowed(&self, address: u64, len: usize, rights: u32) -> bool {
        let mut at = address;
        let end = address + len.max(1) as u64;
        while at < end {
            let index = self.regions.partition_point(|r| r.0 <= at);
            let Some(&(_, last, have)) = index.checked_sub(1).and_then(|i| self.regions.get(i)) else { return false };
            if last < at || have & rights != rights {
                return false;
            }
            at = last.saturating_add(1);
        }
        true
    }
}

impl Memory for Guest<'_, '_> {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        if !self.allowed(address, buf.len(), Prot::READ.0) {
            return Err(Fault { address, access: Access::Read });
        }
        self.uc.mem_read(address, buf).map_err(|_| Fault { address, access: Access::Read })
    }

    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault> {
        if !self.allowed(address, data.len(), Prot::WRITE.0) {
            return Err(Fault { address, access: Access::Write });
        }
        self.uc.mem_write(address, data).map_err(|_| Fault { address, access: Access::Write })
    }

    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        let page = address & !0xFFF;
        let fault = Fault { address, access: Access::Execute };
        if page != self.runs {
            if !self.allowed(address, 1, Prot::READ.0 | Prot::EXEC.0) || (self.dep && !self.space.may_execute(address)) {
                return Err(fault);
            }
            self.runs = page;
        }
        let n = buf.len().min((0x1000 - (address & 0xFFF)) as usize);
        self.uc.mem_read(address, &mut buf[..n]).map_err(|_| fault)?;
        Ok(n)
    }

    // A locked instruction's read and write are one step for every
    // interpreting CPU (threads that run at once, OTW_PARALLEL_THREADS).
    fn lock_begin(&mut self) {
        while LOCKED.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            std::hint::spin_loop();
        }
    }

    fn lock_end(&mut self) -> bool {
        LOCKED.store(false, Ordering::Release);
        true
    }
}

/// Held by an interpreting CPU through a locked instruction.
static LOCKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `f` as one step with the interpreters' locked instructions: OTW's own
/// atomic updates of guest memory (InterlockedIncrement's compare and
/// exchange), which an interpreted `lock inc` (a read and a write) would
/// otherwise come between.
pub(super) fn atomically<R>(f: impl FnOnce() -> R) -> R {
    if !wanted() {
        return f();
    }
    while LOCKED.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
        std::hint::spin_loop();
    }
    let result = f();
    LOCKED.store(false, Ordering::Release);
    result
}

const GPRS: [Reg; 8] = [Reg::EAX, Reg::ECX, Reg::EDX, Reg::EBX, Reg::ESP, Reg::EBP, Reg::ESI, Reg::EDI];
const GPRS64: [Reg; 16] = [
    Reg::RAX, Reg::RCX, Reg::RDX, Reg::RBX, Reg::RSP, Reg::RBP, Reg::RSI, Reg::RDI,
    Reg::R8, Reg::R9, Reg::R10, Reg::R11, Reg::R12, Reg::R13, Reg::R14, Reg::R15,
];
const SEGMENTS: [Reg; 6] = [Reg::ES, Reg::CS, Reg::SS, Reg::DS, Reg::FS, Reg::GS];
const STACK: [Reg; 8] = [Reg::ST0, Reg::ST1, Reg::ST2, Reg::ST3, Reg::ST4, Reg::ST5, Reg::ST6, Reg::ST7];
const XMMS: [Reg; 16] = [
    Reg::XMM0, Reg::XMM1, Reg::XMM2, Reg::XMM3, Reg::XMM4, Reg::XMM5, Reg::XMM6, Reg::XMM7,
    Reg::XMM8, Reg::XMM9, Reg::XMM10, Reg::XMM11, Reg::XMM12, Reg::XMM13, Reg::XMM14, Reg::XMM15,
];

/// The general registers and the vector registers a CPU of the mode has:
/// eight 32-bit ones, or sixteen 64-bit ones (#1338).
fn registers(long: bool) -> (&'static [Reg], &'static [Reg], u64) {
    if long {
        (&GPRS64, &XMMS, u64::MAX)
    } else {
        (&GPRS, &XMMS[..8], 0xFFFF_FFFF)
    }
}

/// The interpreter's CPU from Unicorn's registers; `long`: a 64-bit
/// engine's (an x64 program, run in long mode).
fn load(uc: &Unicorn<'_, ()>, cpu: &mut Cpu, long: bool) {
    let (gprs, xmms, width) = registers(long);
    cpu.mode = if long { Mode::Long64 } else { Mode::Protected32 };
    for (index, register) in gprs.iter().enumerate() {
        cpu.gpr[index] = uc.reg_read(*register).unwrap_or(0) & width;
    }
    cpu.rip = uc.reg_read(if long { Reg::RIP } else { Reg::EIP }).unwrap_or(0);
    cpu.eflags = uc.reg_read(Reg::EFLAGS).unwrap_or(0x202) as u32 | 2;
    for (index, register) in SEGMENTS.iter().enumerate() {
        cpu.selector[index] = uc.reg_read(*register).unwrap_or(0) as u16;
    }
    cpu.base = [0; 6];
    cpu.base[Seg::Fs as usize] = uc.reg_read(Reg::FS_BASE).unwrap_or(0);
    // An x64 thread's TEB is GS's base. (GS is 0's in a 32-bit Windows
    // thread; Unicorn has no GS_BASE in 32-bit mode.)
    if long {
        cpu.base[Seg::Gs as usize] = uc.reg_read(Reg::GS_BASE).unwrap_or(0);
    }
    let fpu = &mut cpu.ext.fpu;
    fpu.set_status(uc.reg_read(Reg::FPSW).unwrap_or(0) as u16);
    fpu.cw = uc.reg_read(Reg::FPCW).unwrap_or(0x37F) as u16;
    for (i, register) in STACK.iter().enumerate() {
        if let Ok(bytes) = uc.reg_read_long(*register) {
            let physical = fpu.phys(i as u8);
            fpu.regs[physical].sig = u64::from_le_bytes(bytes[..8].try_into().unwrap());
            fpu.regs[physical].se = u16::from_le_bytes(bytes[8..10].try_into().unwrap());
        }
    }
    fpu.set_tag_word(uc.reg_read(Reg::FPTAG).unwrap_or(0xFFFF) as u16);
    for (i, register) in xmms.iter().enumerate() {
        if let Ok(bytes) = uc.reg_read_long(*register) {
            cpu.ext.xmm[i] = u128::from_le_bytes(bytes[..16].try_into().unwrap());
        }
    }
    cpu.ext.mxcsr = uc.reg_read(Reg::MXCSR).unwrap_or(0x1F80) as u32;
}

/// Unicorn's registers from the interpreter's CPU.
fn store(uc: &mut Unicorn<'_, ()>, cpu: &Cpu) {
    let long = cpu.mode == Mode::Long64;
    let (gprs, xmms, width) = registers(long);
    for (index, register) in gprs.iter().enumerate() {
        let _ = uc.reg_write(*register, cpu.gpr[index] & width);
    }
    let _ = uc.reg_write(Reg::EFLAGS, cpu.eflags as u64);
    let fpu = &cpu.ext.fpu;
    let _ = uc.reg_write(Reg::FPCW, fpu.cw as u64);
    let _ = uc.reg_write(Reg::FPSW, fpu.status() as u64);
    for (i, register) in STACK.iter().enumerate() {
        let value = fpu.st(i as u8);
        let mut bytes = [0u8; 10];
        bytes[..8].copy_from_slice(&value.sig.to_le_bytes());
        bytes[8..].copy_from_slice(&value.se.to_le_bytes());
        let _ = uc.reg_write_long(*register, &bytes);
    }
    let _ = uc.reg_write(Reg::FPTAG, fpu.tag_word() as u64);
    for (i, register) in xmms.iter().enumerate() {
        let _ = uc.reg_write_long(*register, &cpu.ext.xmm[i].to_le_bytes());
    }
    let _ = uc.reg_write(Reg::MXCSR, cpu.ext.mxcsr as u64);
    // Last: writing EIP is what moves Unicorn there.
    let _ = uc.reg_write(if long { Reg::RIP } else { Reg::EIP }, cpu.rip & width);
}

/// The trap flag is on: the next instruction is single-stepped.
fn stepping(cpu: &Cpu) -> bool {
    cpu.eflags & crate::memory::EFLAGS_TF != 0
}

/// Where a trap the interpreter stopped after began (traps leave EIP
/// after the instruction; Unicorn runs it again).
fn trap_start(uc: &Unicorn<'_, ()>, exit: Exit, eip: u64) -> Option<u64> {
    match exit {
        Exit::Interrupt(n) => {
            let mut two = [0u8; 2];
            let int_n = uc.mem_read(eip.wrapping_sub(2), &mut two).is_ok() && two == [0xCD, n];
            Some(eip.wrapping_sub(if int_n { 2 } else { 1 }))
        }
        // (F1: the trap flag's steps are Unicorn's.)
        Exit::Breakpoint | Exit::Debug => Some(eip.wrapping_sub(1)),
        Exit::Sysenter | Exit::Syscall => Some(eip.wrapping_sub(2)),
        _ => None,
    }
}

/// Whether the run must end and go back to `emulate`: what Unicorn's
/// hooks stop it for (the program or thread ends, a fault to deliver,
/// exception handling elsewhere, a wait), or another thread's stop.
fn must_return(state: &RefCell<RunState<'_>>, flags: &super::space::CpuFlags) -> bool {
    let s = state.borrow();
    s.exit_code.is_some()
        || s.error.is_some()
        || s.thread_signal.is_some()
        || s.fault.is_some()
        || s.resume.is_some()
        || s.yielding
        || (s.worker && s.process.ending.load(Ordering::SeqCst))
        || flags.stop.load(Ordering::SeqCst)
        || flags.interrupt.load(Ordering::SeqCst)
}

/// `flags.run_guest` for an interpreting CPU: guest code from `begin`
/// until EIP reaches `until`, as Unicorn would run it. None: a stop was
/// asked for before anything ran.
pub(super) fn run_guest(
    uc: &mut Unicorn<'_, ()>,
    state: &RefCell<RunState<'_>>,
    interpreter: &Interpreter,
    begin: u64,
    until: u64,
) -> Option<Result<(), uc_error>> {
    let flags = state.borrow().flags.clone();
    if flags.stop.load(Ordering::SeqCst) {
        return None;
    }
    let (space, shared_clock) = {
        let s = state.borrow();
        (s.process.space.clone(), s.process.shared_clock.clone())
    };
    let long = state.borrow().x64;
    let mut cpu = Cpu::new();
    let _ = uc.reg_write(if long { Reg::RIP } else { Reg::EIP }, begin);
    load(uc, &mut cpu, long);
    let mut steps = 0u64;
    loop {
        // Run the program's instructions until one Unicorn must run.
        let stopped = {
            let mut memory = Guest::new(uc, space.clone());
            loop {
                // (An instruction under the trap flag runs in Unicorn,
                // whose single step raises EXCEPTION_SINGLE_STEP, #1562.)
                if cpu.rip == until || interpreter.hooked(cpu.rip) || stepping(&cpu) || !interpreter.tick() {
                    break None;
                }
                steps += 1;
                if steps % 4096 == 0 {
                    shared_clock.tick_from_host();
                    if flags.stop.load(Ordering::SeqCst) || flags.interrupt.load(Ordering::SeqCst) {
                        break None;
                    }
                }
                match cpu.step(&mut memory) {
                    Ok(()) => interpreter.interpreted.set(interpreter.interpreted.get() + 1),
                    Err(exit) => break Some(exit),
                }
            }
        };
        if let Some(exit) = stopped {
            if let Some(start) = trap_start(uc, exit, cpu.rip) {
                cpu.rip = start;
            }
        }
        store(uc, &cpu);
        if cpu.rip == until || (stopped.is_none() && !interpreter.hooked(cpu.rip) && !stepping(&cpu)) {
            // At the end, its time slice over, or stopped by another
            // thread.
            return Some(Ok(()));
        }
        let at = cpu.rip;
        let mut bytes = [0u8; 15];
        let _ = uc.mem_read(at, &mut bytes);
        let result = flags.run_guest(uc, at, until, 0, 1).unwrap_or(Ok(()));
        let after = uc.reg_read(if long { Reg::RIP } else { Reg::EIP }).unwrap_or(0);
        match stopped {
            None => interpreter.hooks.set(interpreter.hooks.get() + 1),
            Some(Exit::Interrupt(_) | Exit::Debug | Exit::Breakpoint | Exit::Sysenter | Exit::Syscall) => interpreter.traps.set(interpreter.traps.get() + 1),
            Some(exit) => {
                // Unicorn ran it where the interpreter stopped without a
                // fault of the program's: the interpreter lacks it.
                let ran = result.is_ok() && state.borrow().fault.is_none() && after != at && after != state.borrow().dispatcher as u64;
                if ran {
                    interpreter.missing.set(interpreter.missing.get() + 1);
                    let length = bytes.len().min(8);
                    let mut lacked = LACKED.lock().unwrap_or_else(|p| p.into_inner());
                    if !lacked.iter().any(|known| known[..] == bytes[..length]) {
                        lacked.push(bytes[..length].to_vec());
                        eprintln!("[x86emu] Unicorn ran what the interpreter stopped at ({exit:?}) at {at:#x}: {:02x?}", &bytes[..length]);
                    }
                } else {
                    interpreter.faults.set(interpreter.faults.get() + 1);
                }
            }
        }
        if result.is_err() || must_return(state, &flags) || after == until {
            return Some(result);
        }
        load(uc, &mut cpu, long);
    }
}
