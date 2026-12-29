//! What Windows makes of the instructions a program traps with (#2301,
//! #2437): `int3` (CC, CD 03), `int 2Ch`, `int 2Dh` and any other `int n`,
//! the trap flag and F1, the same for the Unicorn runner, the x86
//! interpreter and the bare-metal kernel's CPU.
//!
//! Measured with scripts/windows-oracle/trap2301.c (runs 52408144845 and
//! 52408664081, Server 2025 and 2022, x86 under WOW64 and x64; kept in
//! `testdata/trap2301-windows.txt`), the same in the program's image, in
//! memory it allocated and across a page boundary:
//!
//! - `int3` is EXCEPTION_BREAKPOINT with one parameter, 0, its address and
//!   the context's program counter one byte before the end of the
//!   instruction: CC itself, the second byte of CD 03;
//! - `int 2Ch` is STATUS_ASSERTION_FAILURE at the instruction, without
//!   parameters;
//! - `int 2Dh` (the debugger's service EAX names) is EXCEPTION_BREAKPOINT
//!   with EAX as its parameter: the byte after the instruction is skipped,
//!   the address is after that byte and the program counter at it. The
//!   services that only tell a debugger something (1, 3, 4, 5) are no
//!   exception to an x64 program, which goes on after the skipped byte;
//! - any other `int n`, `int 1` too, is a general protection fault: an
//!   access violation at the instruction, its parameters 0 and all ones;
//! - F1 and the trap flag's step are EXCEPTION_SINGLE_STEP after the
//!   instruction, without parameters;
//! - the context's trap flag is off for a single step; an x64 program's is
//!   as it was for every other exception, a 32-bit one's always off.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::abi32::{exception_for, vector};
use crate::memory::EFLAGS_TF;

pub const STATUS_BREAKPOINT: u32 = 0x8000_0003;
pub const STATUS_SINGLE_STEP: u32 = 0x8000_0004;
pub const STATUS_ASSERTION_FAILURE: u32 = 0xC000_0420;

/// `int 2Ch` (`__int2c`, NT_ASSERT) and `int 2Dh` (the debugger's service).
const ASSERTION: u8 = 0x2C;
const DEBUG_SERVICE: u8 = 0x2D;
/// The length of `int n`.
const INT_LENGTH: u64 = 2;

/// An exception as the program's handlers are given it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raised {
    pub code: u32,
    /// ExceptionAddress.
    pub address: u64,
    /// The context's program counter.
    pub pc: u64,
    pub params: Vec<u64>,
}

/// What becomes of a trap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trap {
    Raise(Raised),
    /// No exception: the program goes on there.
    GoOn(u64),
}

/// `int n` (or CC, for 3), with the program counter `after` the
/// instruction and EAX (RAX) `ax`. (OTW's own doors, `int 80h`, `int 81h`
/// and `int 29h`, are the caller's.)
pub fn software_interrupt(n: u8, after: u64, ax: u64, x64: bool) -> Trap {
    let mask = if x64 { u64::MAX } else { 0xFFFF_FFFF };
    let at = |from: u64| from & mask;
    let raise = |code, address, pc, params| Trap::Raise(Raised { code, address, pc, params });
    match n {
        vector::BREAKPOINT => {
            let at = at(after.wrapping_sub(1));
            raise(STATUS_BREAKPOINT, at, at, vec![0])
        }
        // `into`, and CD 04: after the instruction, as the CPU's trap.
        vector::OVERFLOW => {
            let (code, params) = exception_for(n, 0, 0);
            raise(code, at(after), at(after), params)
        }
        ASSERTION => {
            let at = at(after.wrapping_sub(INT_LENGTH));
            raise(STATUS_ASSERTION_FAILURE, at, at, Vec::new())
        }
        DEBUG_SERVICE => {
            let past = at(after.wrapping_add(1));
            if x64 && matches!(ax as u32, 1 | 3 | 4 | 5) {
                return Trap::GoOn(past);
            }
            raise(STATUS_BREAKPOINT, past, at(after), vec![ax & mask])
        }
        _ => {
            let at = at(after.wrapping_sub(INT_LENGTH));
            let (code, params) = exception_for(vector::PROTECTION, 0, 0);
            raise(code, at, at, params)
        }
    }
}

/// The fault or trap `vector` as an x86_64 CPU raises it in a program,
/// with its `error` code, the address a page fault was at and the program
/// counter it left. An `int n` whose gate is closed to programs comes as a
/// general protection fault at the instruction, the gate in its error
/// code (n << 3, bit 1 set).
pub fn cpu_exception(vector: u8, error: u64, fault_address: u64, pc: u64, ax: u64, x64: bool) -> Trap {
    match vector {
        vector::BREAKPOINT => software_interrupt(vector, pc, ax, x64),
        vector::PROTECTION if error & 0b111 == 0b010 => software_interrupt((error >> 3) as u8, pc.wrapping_add(INT_LENGTH), ax, x64),
        _ => {
            let (code, params) = exception_for(vector, error, fault_address);
            Trap::Raise(Raised { code, address: pc, pc, params })
        }
    }
}

/// The EFlags the context of an exception `code` has, for a program
/// stopped with `eflags`. (The dispatcher itself runs without the trap
/// flag.)
pub fn context_eflags(code: u32, eflags: u64, x64: bool) -> u64 {
    if x64 && code != STATUS_SINGLE_STEP {
        eflags
    } else {
        eflags & !u64::from(EFLAGS_TF)
    }
}

#[cfg(test)]
#[path = "traps_tests.rs"]
pub(crate) mod tests;
