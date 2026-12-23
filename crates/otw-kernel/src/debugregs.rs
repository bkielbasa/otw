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
            if dr7 & 0x55 == 0 {
                dr7 |= 0x100;
            }
            DebugRegisters { dr: self.dr.map(|a| a & 0xFFFF_FFFF), dr6: 0, dr7 }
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
            entry.registers = registers;
            entry.ran = ran;
        }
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
    if let Some(entry) = list().iter_mut().find(|e| e.thread == thread && e.registers.armed()) {
        entry.resume_at = Some(pc);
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
