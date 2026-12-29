//! A thread's debug registers (#1106): Dr0-Dr3, Dr6 and Dr7 as
//! SetThreadContext gives them and GetThreadContext reads them back, and
//! the hardware breakpoints they arm, by system-wide thread id (as
//! `suspend` keeps suspend counts).
//!
//! Windows (scripts/windows-oracle/ctx1108.c round 1105, Server 2025 and
//! 2022, notes/ctx1108.md) keeps what a CONTEXT_DEBUG_REGISTERS set gives,
//! cut down, and reads it back so:
//!
//! - an x64 thread: Dr7 to its local enables, LE, GE and the breakpoints'
//!   kinds and lengths (`& 0xFFFF0355`, the upper half gone); with none of
//!   L0-L3, LE or GE left (the global enables alone, GD, bit 10, only
//!   kinds) every debug register reads 0; an address above the user half
//!   reads 0; Dr6 reads 0. Read by the thread itself, or once it has run,
//!   Dr7 has bit 10 too (the processor's reserved bit: 0x401);
//! - a 32-bit (WOW64) thread: Dr7 `& 0xFFFF0155`, and 0x100 (LE) when no
//!   local enable is left; Dr0-Dr3 as given; Dr6 0; no bit 10.
//!
//! A breakpoint (L0-L3 and its kind: execute, write, read or write; an
//! I/O one is never hit) raises EXCEPTION_SINGLE_STEP with no parameters:
//! an execute one before the instruction at the address runs (the
//! exception's address and PC the breakpoint's), a data one after the
//! instruction that wrote or read the watched bytes (the next
//! instruction's address). The exception's context has Dr6 0xFFFF0FF0
//! and the breakpoint's bit (B0-B3) and Dr7 as read back. Continued
//! without RF set in its context, an execute breakpoint is hit again at
//! once; with RF, the instruction runs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::memory::{GuestMemory, GuestMemoryAt};

/// Dr0-Dr3, Dr6 and Dr7, as a CONTEXT holds them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DebugRegisters {
    pub dr: [u64; 4],
    pub dr6: u64,
    pub dr7: u64,
}

/// Dr6's bits that always read 1 in an exception's context; B0-B3 below.
pub const DR6_BASE: u64 = 0xFFFF_0FF0;
/// EFlags' resume flag: the next instruction's execute breakpoint is not
/// hit.
pub const EFLAGS_RF: u64 = 0x1_0000;
/// Dr7's processor-reserved bit 10, read back by an x64 thread itself.
const DR7_RESERVED: u64 = 0x400;
/// The highest address of an x64 program's half (MmHighestUserAddress).
const HIGHEST_USER: u64 = 0x7FFF_FFFE_FFFF;

/// What a data access is to a breakpoint's kind (Dr7's R/W bits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

impl DebugRegisters {
    /// What SetThreadContext keeps of `self` for a thread (`wide`: an x64
    /// or ARM64 one's rules; else a 32-bit thread's), as measured.
    pub fn kept(self, wide: bool) -> DebugRegisters {
        if wide {
            let dr7 = self.dr7 & 0xFFFF_0355;
            if dr7 & 0x355 == 0 {
                return DebugRegisters::default();
            }
            DebugRegisters { dr: self.dr.map(|a| if a > HIGHEST_USER { 0 } else { a }), dr6: 0, dr7 }
        } else {
            let mut dr7 = self.dr7 & 0xFFFF_0155;
            let dr = self.dr.map(|a| a & 0xFFFF_FFFF);
            // (All cleared: nothing kept, Dr7 reads 0; trap2301.c,
            // "step onto it after".)
            if dr7 == 0 && dr == [0; 4] {
                return DebugRegisters::default();
            }
            if dr7 & 0x55 == 0 {
                dr7 |= 0x100;
            }
            DebugRegisters { dr, dr6: 0, dr7 }
        }
    }

    /// Whether any breakpoint is enabled (L0-L3).
    pub fn armed(&self) -> bool {
        self.dr7 & 0x55 != 0
    }

    /// As the thread reads them itself (or once it has run): Dr6 with the
    /// bits that read 1 and an x64 thread's Dr7 with the processor's bit
    /// 10, when any is kept.
    pub fn as_loaded(self, wide: bool) -> DebugRegisters {
        if self == DebugRegisters::default() {
            return self;
        }
        DebugRegisters { dr6: self.dr6 | DR6_BASE, dr7: if wide { self.dr7 | DR7_RESERVED } else { self.dr7 }, ..self }
    }

    fn enabled(&self, index: usize) -> bool {
        self.dr7 & (1 << (2 * index)) != 0
    }

    /// Breakpoint `index`'s kind (R/W: 0 execute, 1 write, 2 I/O, 3 read
    /// or write) and length in bytes (LEN: 1, 2, 8, 4).
    fn kind(&self, index: usize) -> (u64, u64) {
        let bits = self.dr7 >> (16 + 4 * index);
        (bits & 3, [1, 2, 8, 4][((bits >> 2) & 3) as usize])
    }

    /// Dr6's B bits of the execute breakpoints at `pc` (0: none).
    pub fn execute_hits(&self, pc: u64) -> u64 {
        (0..4).filter(|&i| self.enabled(i) && self.kind(i).0 == 0 && self.dr[i] == pc).fold(0, |bits, i| bits | 1 << i)
    }

    /// Dr6's B bits of the data breakpoints an access of `size` bytes at
    /// `at` hits: a write those of kind write or read/write, a read those
    /// of kind read/write; each watches its length's bytes from its
    /// address rounded down to that length.
    pub fn data_hits(&self, at: u64, size: u64, access: Access) -> u64 {
        (0..4)
            .filter(|&i| {
                let (kind, len) = self.kind(i);
                let wanted = match access {
                    Access::Write => kind == 1 || kind == 3,
                    Access::Read => kind == 3,
                };
                let from = self.dr[i] & !(len - 1);
                self.enabled(i) && wanted && at < from + len && from < at.wrapping_add(size.max(1))
            })
            .fold(0, |bits, i| bits | 1 << i)
    }

    /// The data breakpoints' watched ranges (start, length), for runners
    /// that hook accesses.
    pub fn watched(&self) -> Vec<(u64, u64)> {
        (0..4)
            .filter(|&i| self.enabled(i) && matches!(self.kind(i).0, 1 | 3))
            .map(|i| {
                let len = self.kind(i).1;
                (self.dr[i] & !(len - 1), len)
            })
            .collect()
    }
}

struct Entry {
    thread: u32,
    registers: DebugRegisters,
    /// The thread has run since they were set (x64's Dr7 reads bit 10).
    ran: bool,
    /// The PC the thread goes on at with RF set: its execute breakpoint
    /// is not hit there once.
    resume_at: Option<u64>,
}

static LIST: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
/// How many threads have a breakpoint enabled, looked at without the lock
/// by the runners (usually none).
static ARMED: AtomicUsize = AtomicUsize::new(0);
/// Bumped at every change, for runners that install hooks per address.
static GENERATION: AtomicUsize = AtomicUsize::new(0);

fn list() -> std::sync::MutexGuard<'static, Vec<Entry>> {
    LIST.lock().unwrap_or_else(|p| p.into_inner())
}

fn recount(list: &mut Vec<Entry>) {
    list.retain(|e| e.registers != DebugRegisters::default());
    ARMED.store(list.iter().filter(|e| e.registers.armed()).count(), Ordering::SeqCst);
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// Thread `thread` has `registers` (as [`DebugRegisters::kept`] gives
/// them); `ran`: it goes on at once (the caller itself, a thread stopped
/// only for the set).
pub fn set(thread: u32, registers: DebugRegisters, ran: bool) {
    let mut list = list();
    match list.iter_mut().find(|e| e.thread == thread) {
        Some(entry) => {
            entry.ran = ran;
            // (As they were: no change for the runners to follow; every
            // exception a thread goes on from sets them, #2348.)
            if entry.registers == registers {
                return;
            }
            entry.registers = registers;
        }
        None if registers == DebugRegisters::default() => return,
        None => list.push(Entry { thread, registers, ran, resume_at: None }),
    }
    recount(&mut list);
}

/// Thread `thread`'s debug registers as kept (zeros when none), and
/// whether it has run since.
pub fn get(thread: u32) -> (DebugRegisters, bool) {
    if GENERATION.load(Ordering::SeqCst) == 0 {
        return (DebugRegisters::default(), false);
    }
    list().iter().find(|e| e.thread == thread).map_or((DebugRegisters::default(), false), |e| (e.registers, e.ran))
}

/// Thread `thread` goes on (ResumeThread to 0): it has run since.
pub fn resumed(thread: u32) {
    if GENERATION.load(Ordering::SeqCst) == 0 {
        return;
    }
    if let Some(entry) = list().iter_mut().find(|e| e.thread == thread) {
        entry.ran = true;
    }
}

/// Whether any thread has a breakpoint enabled (no lock taken).
pub fn any() -> bool {
    ARMED.load(Ordering::SeqCst) != 0
}

/// The addresses of every thread's enabled execute breakpoints, each
/// once, for runners that hook them.
pub fn execute_addresses() -> Vec<u64> {
    if !any() {
        return Vec::new();
    }
    let mut all: Vec<u64> = list()
        .iter()
        .flat_map(|e| (0..4).filter(|&i| e.registers.enabled(i) && e.registers.kind(i).0 == 0).map(|i| e.registers.dr[i]).collect::<Vec<_>>())
        .collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// A number that changes whenever any thread's registers do.
pub fn generation() -> usize {
    GENERATION.load(Ordering::SeqCst)
}

/// Thread `thread` goes on at `pc` from a context with RF set (NtContinue,
/// SetThreadContext): the execute breakpoint there is not hit once.
pub fn resume_with_rf(thread: u32, pc: u64) {
    if !any() {
        return;
    }
    if let Some(entry) = list().iter_mut().find(|e| e.thread == thread && e.registers.execute_hits(pc) != 0) {
        entry.resume_at = Some(pc);
    }
}

/// CONTEXT_DEBUG_REGISTERS' bit of ContextFlags (x64's and x86's).
const CONTEXT_DEBUG_REGISTERS: u32 = 0x10;
/// Dr6's BS bit: the trap flag's step.
const DR6_STEP: u64 = 0x4000;
/// The debug trap instruction (INT1): the other single step.
const INT1: u8 = 0xF1;

/// Where a CONTEXT (`x64`'s or x86's) has Dr0 (Dr1-Dr3, Dr6 and Dr7 after
/// it), a debug register's size, EFlags and the program counter.
fn places(x64: bool) -> (u64, u64, u64, u64) {
    if x64 {
        (0x48, 8, 0x44, 0xF8)
    } else {
        (4, 4, 0xC0, 0xB8)
    }
}

fn read(memory: &mut dyn GuestMemory, at: u64, x64: bool) -> u64 {
    if x64 {
        memory.read_ptr_at(at).unwrap_or(0)
    } else {
        memory.read_u32_at(at).unwrap_or(0).into()
    }
}

/// An exception `code`'s CONTEXT at `context` gets the running thread's
/// debug registers, with CONTEXT_DEBUG_REGISTERS in its flags, as Windows
/// gives a CPU's exceptions theirs (and WOW64 every one; trap2301.c,
/// section `debug`, #2348): all 0 while none is in use, else Dr6
/// 0xFFFF0FF0, 0xFFFF4FF0 for the trap flag's step. One that has them (a
/// breakpoint's, `cpu::hwbreak`) stays.
pub fn into_context(memory: &mut dyn GuestMemory, context: u64, x64: bool, code: u32) {
    let flags_at = if x64 { context + 0x30 } else { context };
    let Some(flags) = memory.read_u32_at(flags_at) else { return };
    if flags & CONTEXT_DEBUG_REGISTERS != 0 {
        return;
    }
    let mut loaded = get(memory.current_thread()).0.as_loaded(x64);
    let (at, size, _, pc) = places(x64);
    if loaded != DebugRegisters::default() && code == crate::traps::STATUS_SINGLE_STEP {
        // (F1's leaves BS off. The kernels' CPUs do not say which it was:
        // the byte before the program counter does.)
        let before = read(memory, context + pc, x64).wrapping_sub(1);
        if memory.read_bytes_at(before, 1).is_none_or(|byte| byte != [INT1]) {
            loaded.dr6 |= DR6_STEP;
        }
    }
    let values = [loaded.dr[0], loaded.dr[1], loaded.dr[2], loaded.dr[3], loaded.dr6, loaded.dr7];
    for (i, value) in values.into_iter().enumerate() {
        let _ = memory.write_bytes_at(context + at + size * i as u64, &value.to_le_bytes()[..size as usize]);
    }
    let _ = memory.write_u32_at(flags_at, flags | CONTEXT_DEBUG_REGISTERS);
}

/// The running thread goes on at the CONTEXT at `context` (a handler
/// continued its exception, NtContinue): with CONTEXT_DEBUG_REGISTERS in
/// its flags the thread has the context's debug registers, kept as
/// SetThreadContext keeps them, whatever the handler set otherwise; with
/// RF in its EFlags the execute breakpoint there is not hit once
/// (trap2301.c, #2348, #1721).
pub fn from_context(memory: &mut dyn GuestMemory, context: u64, x64: bool) {
    let Some(flags) = memory.read_u32_at(if x64 { context + 0x30 } else { context }) else { return };
    let thread = memory.current_thread();
    let (at, size, eflags, pc) = places(x64);
    if flags & CONTEXT_DEBUG_REGISTERS != 0 {
        let mut value = |i: u64| read(memory, context + at + size * i, x64);
        let given = DebugRegisters { dr: [value(0), value(1), value(2), value(3)], dr6: 0, dr7: value(5) };
        set(thread, given.kept(x64), true);
    }
    if flags & crate::eh::CONTEXT_CONTROL != 0 && any() {
        let eflags = memory.read_u32_at(context + eflags).unwrap_or(0);
        if u64::from(eflags) & EFLAGS_RF != 0 {
            let pc = read(memory, context + pc, x64);
            resume_with_rf(thread, pc);
        }
    }
}

/// The execute breakpoints thread `thread` hits at `pc` (Dr6's B bits, 0
/// for none), and its registers. A PC it went on at with RF set is let
/// through once.
pub fn execute_hit(thread: u32, pc: u64) -> Option<(u64, DebugRegisters)> {
    let mut list = list();
    let entry = list.iter_mut().find(|e| e.thread == thread)?;
    if let Some(at) = entry.resume_at.take() {
        if at == pc {
            return None;
        }
    }
    let hits = entry.registers.execute_hits(pc);
    (hits != 0).then_some((hits, entry.registers))
}

/// Thread `thread` has ended: its registers go.
pub fn forget(thread: u32) {
    if GENERATION.load(Ordering::SeqCst) == 0 {
        return;
    }
    let mut list = list();
    if list.iter().any(|e| e.thread == thread) {
        list.retain(|e| e.thread != thread);
        recount(&mut list);
    }
}

#[cfg(test)]
#[path = "debugregs_tests.rs"]
mod tests;
