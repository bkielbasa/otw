//! `setjmp` and `longjmp` of 64-bit programs: MSVCRT's `_setjmp`, and
//! the UCRT's `_setjmp`, `__intrinsic_setjmp` and `__intrinsic_setjmpex`
//! (what MSVC and clang compile `setjmp` to; GIMP 3's libraries call
//! `__intrinsic_setjmp`, which OTW's UCRT lacked, #2146) and `longjmp`.
//! Each takes the buffer and the frame of its caller; the buffer may be
//! above 4 GiB. An ARM64 program's are `jump_arm64`'s.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_setjmp" | "_setjmpex" | "__intrinsic_setjmp" | "__intrinsic_setjmpex" | "longjmp" | "_setjmp3" => 2,
        _ => return None,
    })
}

/// A 64-bit program's, and a 32-bit one's `_setjmp3` and `longjmp`
/// (`jump32`; its buffer is another).
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if memory.ptr_size() != 8 {
        return super::jump32::call(ctx, memory, name, a).map(|value| ApiOutcome::new(value, count));
    }
    if name == "_setjmp3" {
        return None;
    }
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(call64(ctx, memory, name, arg(0), arg(1), count))
}

/// `longjmp`, or for any other `name` a `setjmp`: an x64 program's, or an
/// ARM64 one's (`jump_arm64`), of whichever runtime DLL.
pub(crate) fn call64(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, buffer: u64, second: u64, count: usize) -> ApiOutcome {
    let arm64 = memory.is_arm64();
    if name == "longjmp" {
        if arm64 {
            return super::jump_arm64::long_jump(ctx, memory, buffer, second, count);
        }
        long_jump(memory, buffer, second);
        return ApiOutcome::wide(second, count);
    }
    if arm64 {
        super::jump_arm64::set_jump(memory, buffer, second);
    } else {
        set_jump(memory, buffer, second);
    }
    ApiOutcome::wide(0, count)
}

/// `_JUMP_BUFFER` (x64): Frame, Rbx, Rsp, Rbp, Rsi, Rdi, R12-R15, Rip,
/// MxCsr and FpCsr, then Xmm6-Xmm15.
const JUMP_GPRS: [(usize, u64); 9] = [(3, 0x08), (4, 0x10), (5, 0x18), (6, 0x20), (7, 0x28), (12, 0x30), (13, 0x38), (14, 0x40), (15, 0x48)];

/// Save where `setjmp` was called from: its caller's registers as they
/// are when it returns.
fn set_jump(memory: &mut dyn GuestMemory, buffer: u64, frame: u64) {
    let Some(mut regs) = memory.full_registers() else { return };
    let rsp = regs.gpr[4];
    regs.rip = memory.read_u64_at(rsp).unwrap_or(0);
    regs.gpr[4] = rsp + 8;
    let _ = memory.write_u64_at(buffer, frame);
    for (register, offset) in JUMP_GPRS {
        let _ = memory.write_u64_at(buffer + offset, regs.gpr[register]);
    }
    let _ = memory.write_u64_at(buffer + 0x50, regs.rip);
    let _ = memory.write_u32_at(buffer + 0x58, regs.mxcsr);
    let _ = memory.write_bytes_at(buffer + 0x5C, &0x27Fu16.to_le_bytes());
    for (index, xmm) in regs.xmm[6..16].iter().enumerate() {
        let _ = memory.write_bytes_at(buffer + 0x60 + index as u64 * 16, xmm);
    }
}

/// Go back to where `setjmp` saved, `setjmp` returning `value` (1 for 0).
fn long_jump(memory: &mut dyn GuestMemory, buffer: u64, value: u64) {
    let Some(mut regs) = memory.full_registers() else { return };
    for (register, offset) in JUMP_GPRS {
        regs.gpr[register] = memory.read_u64_at(buffer + offset).unwrap_or(0);
    }
    regs.rip = memory.read_u64_at(buffer + 0x50).unwrap_or(0);
    regs.mxcsr = memory.read_u32_at(buffer + 0x58).unwrap_or(0x1F80);
    for index in 0..10 {
        if let Some(bytes) = memory.read_bytes_at(buffer + 0x60 + index * 16, 16) {
            regs.xmm[6 + index as usize].copy_from_slice(&bytes);
        }
    }
    regs.gpr[0] = if value as u32 == 0 { 1 } else { value as u32 as u64 };
    memory.request_resume_full(regs);
}
