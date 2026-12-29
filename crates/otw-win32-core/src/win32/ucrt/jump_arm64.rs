//! `setjmp` and `longjmp` of an ARM64-native program (#2733), as Windows on
//! ARM's `_setjmpex` (MSVCRT, NTDLL), `__intrinsic_setjmpex` (UCRT,
//! VCRUNTIME140) and `longjmp` answered `jump2733.c`
//! (testdata/jump2733-windows-arm64.txt), all four DLLs alike:
//!
//! - The buffer is 192 bytes: the frame it was given, 8 bytes left as they
//!   were, X19-X28, Fp, Lr, Sp, FPCR and FPSR (4 bytes each), D8-D15.
//! - The compiler gives the stack pointer setjmp's caller was entered with
//!   as the frame: what an unwind knows the frame by.
//! - `longjmp` always unwinds to that frame (RtlUnwindEx, a STATUS_LONGJUMP
//!   record with the buffer's address), and every register then comes from
//!   the buffer, FPCR and FPSR among them; the upper halves of V8-V15 are 0.
//! - x64's jump without an unwind, for a frame of 0, is not there: it is an
//!   unwind to no frame. Every termination handler runs, and as the stack
//!   ends STATUS_BAD_FUNCTION_TABLE is raised at the call.
//! - `setjmp` returns the `int` given, as 64 bits with its sign, 1 for 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::FullRegisters;
use crate::win32::{seh64, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

/// `_JUMP_BUFFER` (ARM64). X19 is the first of eleven: X28 and Fp follow.
const FRAME: u64 = 0x00;
const X19: u64 = 0x10;
const LR: u64 = 0x68;
const SP: u64 = 0x70;
const FPCR: u64 = 0x78;
const FPSR: u64 = 0x7C;
const D8: u64 = 0x80;

/// Save where `setjmp` was called from: its caller's registers as they are
/// when it returns.
pub(super) fn set_jump(memory: &mut dyn GuestMemory, buffer: u64, frame: u64) {
    let Some(registers) = memory.full_registers() else { return };
    let _ = memory.write_u64_at(buffer + FRAME, frame);
    for (at, &value) in (buffer + X19..).step_by(8).zip(&registers.arm64_x[19..=29]) {
        let _ = memory.write_u64_at(at, value);
    }
    let _ = memory.write_u64_at(buffer + LR, registers.arm64_x[30]);
    let _ = memory.write_u64_at(buffer + SP, registers.arm64_sp);
    let _ = memory.write_u32_at(buffer + FPCR, registers.fpcr);
    let _ = memory.write_u32_at(buffer + FPSR, registers.fpsr);
    for (at, value) in (buffer + D8..).step_by(8).zip(&registers.v[8..16]) {
        let _ = memory.write_bytes_at(at, &value[..8]);
    }
}

/// `registers` as the thread goes on with them at the buffer's place.
pub(crate) fn restore(memory: &mut dyn GuestMemory, buffer: u64, registers: &mut FullRegisters) {
    let word = |memory: &mut dyn GuestMemory, offset: u64| memory.read_u64_at(buffer + offset).unwrap_or(0);
    for index in 0..11 {
        registers.arm64_x[19 + index] = word(memory, X19 + 8 * index as u64);
    }
    registers.arm64_x[30] = word(memory, LR);
    registers.arm64_pc = registers.arm64_x[30];
    registers.arm64_sp = word(memory, SP);
    registers.fpcr = memory.read_u32_at(buffer + FPCR).unwrap_or(0);
    registers.fpsr = memory.read_u32_at(buffer + FPSR).unwrap_or(0);
    for index in 0..8 {
        registers.v[8 + index] = u128::from(word(memory, D8 + 8 * index as u64)).to_le_bytes();
    }
}

/// Go back to where `setjmp` saved, `setjmp` returning `value`.
pub(super) fn long_jump(ctx: &ApiContext, memory: &mut dyn GuestMemory, buffer: u64, value: u64, count: usize) -> ApiOutcome {
    let value = match value as i32 {
        0 => 1,
        value => i64::from(value) as u64,
    };
    let frame = memory.read_u64_at(buffer + FRAME).unwrap_or(0);
    let target = memory.read_u64_at(buffer + LR).unwrap_or(0);
    seh64::long_jump(ctx, memory, frame, target, buffer, value, count)
}
