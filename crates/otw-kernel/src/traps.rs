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
//!   as it was for every other exception, a 32-bit one's always off;
//! - the context's resume flag (RF, 0x10000) is set for faults and off for
//!   traps (`int3`, `int 2Ch`, `int 2Dh`, `into`, F1 and a single step,
//!   #2618).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::abi32::{exception_for, vector};
use crate::memory::{FullRegisters, EFLAGS_DF, EFLAGS_TF};

pub const STATUS_BREAKPOINT: u32 = 0x8000_0003;
pub const STATUS_SINGLE_STEP: u32 = 0x8000_0004;
pub const STATUS_INTEGER_OVERFLOW: u32 = 0xC000_0095;
pub const STATUS_PRIVILEGED_INSTRUCTION: u32 = 0xC000_0096;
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

/// The longest instruction a CPU runs.
const LONGEST: usize = 15;

/// What `raised` is for the CPU's exception `vector` with `error`: a
/// general protection fault at an instruction only a kernel may run is
/// STATUS_PRIVILEGED_INSTRUCTION without parameters, not the access
/// violation of the others (`cont2348.c`, section `privileged`, run
/// 52454166340, #2348). `read` reads the program's code.
pub fn as_privileged(raised: Raised, vector: u8, error: u64, x64: bool, mut read: impl FnMut(u64, usize) -> Option<Vec<u8>>) -> Raised {
    if vector != vector::PROTECTION || error != 0 {
        return raised;
    }
    // (Up to the page's end, where the next one is not there.)
    let left = (0x1000 - (raised.pc & 0xFFF)) as usize;
    let code = read(raised.pc, LONGEST).or_else(|| read(raised.pc, left.min(LONGEST))).unwrap_or_default();
    if !privileged(&code, x64) {
        return raised;
    }
    Raised { code: STATUS_PRIVILEGED_INSTRUCTION, params: Vec::new(), ..raised }
}

/// What `raised` is for the CPU's floating point fault `vector`, the
/// thread's registers with it `full` (`cont2348.c`, section `floating`,
/// run 52458150063, #2348): an exception of its own for each of the
/// fault's causes that is not masked. The x87's has one parameter, 0; SSE's
/// two, 0 and MXCSR, and in a 32-bit program one code for the faults
/// before the operation and one for those after it.
pub fn as_floating_point(raised: Raised, vector: u8, x64: bool, full: impl FnOnce() -> FullRegisters) -> Raised {
    let (flags, stack_fault, params) = match vector {
        vector::FLOATING_POINT => {
            let image = full().x87[0];
            let [control, status] = [0, 2].map(|at| u16::from_le_bytes([image[at], image[at + 1]]));
            (status & !control, status & 0x40 != 0, vec![0])
        }
        vector::SIMD => {
            let mxcsr = full().mxcsr;
            (mxcsr as u16 & !(mxcsr >> 7) as u16, false, vec![0, mxcsr.into()])
        }
        _ => return raised,
    };
    let code = match flags {
        // Invalid, division by zero, denormal; overflow, underflow, inexact.
        _ if vector == vector::SIMD && !x64 => if flags & 0b111 != 0 { 0xC000_02B5 } else { 0xC000_02B4 },
        _ if flags & 0x01 != 0 => if stack_fault { 0xC000_0092 } else { 0xC000_0090 },
        _ if flags & 0x04 != 0 => 0xC000_008E,
        _ if flags & 0x02 != 0 => 0xC000_0090,
        _ if flags & 0x08 != 0 => 0xC000_0091,
        _ if flags & 0x10 != 0 => 0xC000_0093,
        _ if flags & 0x20 != 0 => 0xC000_008F,
        _ => raised.code,
    };
    Raised { code, params, ..raised }
}

/// Whether `code` starts with an instruction only a kernel may run.
/// (`xsetbv` is none to Windows, nor one with a prefix it has twice; four
/// different ones it looks through.)
fn privileged(code: &[u8], x64: bool) -> bool {
    let is_prefix = |byte: &u8| {
        matches!(byte, 0x26 | 0x2E | 0x36 | 0x3E | 0x64..=0x67 | 0xF0 | 0xF2 | 0xF3) || (x64 && matches!(byte, 0x40..=0x4F))
    };
    let prefixes = code.iter().take_while(|byte| is_prefix(byte)).count();
    if (1..prefixes).any(|index| code[..index].contains(&code[index])) {
        return false;
    }
    let at = |index: usize| code.get(prefixes + index).copied();
    match at(0) {
        // ins, outs; in, out; hlt; cli, sti
        Some(0x6C..=0x6F | 0xE4..=0xE7 | 0xEC..=0xEF | 0xF4 | 0xFA | 0xFB) => true,
        Some(0x0F) => {
            let (reg, memory) = at(2).map_or((0, false), |modrm| (modrm >> 3 & 7, modrm < 0xC0));
            match at(1) {
                // clts, sysret, invd, wbinvd; mov with CR and DR; wrmsr,
                // rdmsr, rdpmc, sysexit
                Some(0x06..=0x09 | 0x20..=0x23 | 0x30 | 0x32 | 0x33 | 0x35) => true,
                // lldt, ltr
                Some(0x00) => matches!(reg, 2 | 3),
                // lgdt, lidt, invlpg; lmsw; swapgs
                Some(0x01) => (memory && matches!(reg, 2 | 3 | 7)) || (reg == 6 && at(2).is_some()) || (x64 && at(2) == Some(0xF8)),
                _ => false,
            }
        }
        _ => false,
    }
}

/// The EFlags the context of a CPU exception `code` has, for a program
/// stopped with `eflags`: RF set for faults and clear for traps (#2618);
/// TF clear for a single step and in a 32-bit program. (The dispatcher
/// itself runs without either.)
pub fn context_eflags(code: u32, eflags: u64, x64: bool) -> u64 {
    let eflags = if x64 && code != STATUS_SINGLE_STEP {
        eflags
    } else {
        eflags & !u64::from(EFLAGS_TF)
    };
    if matches!(code, STATUS_BREAKPOINT | STATUS_SINGLE_STEP | STATUS_ASSERTION_FAILURE | STATUS_INTEGER_OVERFLOW) {
        eflags & !crate::debugregs::EFLAGS_RF
    } else {
        eflags | crate::debugregs::EFLAGS_RF
    }
}

/// The EFlags an exception's dispatcher and handlers run with, for a
/// program stopped with `eflags`: without the trap or resume flags and
/// with the direction flag clear, as every function expects it. The
/// context still says how they were, and a thread that goes on from it has
/// them back (cont2348.c, "cc 602 ...", #2348, #2618).
pub fn handler_eflags(eflags: u64) -> u64 {
    eflags & !(u64::from(EFLAGS_TF | EFLAGS_DF) | crate::debugregs::EFLAGS_RF)
}

#[cfg(test)]
#[path = "traps_tests.rs"]
pub(crate) mod tests;
