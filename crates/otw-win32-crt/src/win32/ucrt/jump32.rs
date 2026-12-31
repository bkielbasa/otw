//! `_setjmp3` and `longjmp` of 32-bit programs (#2165): what MSVC and
//! MinGW compile `setjmp` to on x86, exported by the 32-bit UCRT (and
//! MSVCRT and VCRUNTIME140), as measured on Windows (`reg2162.c` `jmp`,
//! Server 2025, x86 under WOW64; `testdata/reg2162-windows.txt`).
//!
//! The x86 `jmp_buf` (`_JUMP_BUFFER`, 64 bytes) is sixteen DWORDs: Ebp,
//! Ebx, Edi, Esi, Esp, Eip, Registration, TryLevel, Cookie, UnwindFunc
//! and UnwindData[6]. `_setjmp3(buffer, count, ...)` saves the caller's
//! registers as they are when it returns, Esp the stack pointer it was
//! called with (its return address there: `esp-12` for two arguments)
//! and Eip that return address; Registration the head of the thread's
//! exception registration chain (FS:[0]); Cookie 'VC20' (0x56433230).
//! With no further argument (count 0) UnwindFunc is 0 and TryLevel the
//! try level of the registration (EH3/EH4's, at its +12: 1 inside a
//! second nested `__try`), UnwindData not written; otherwise the
//! arguments are UnwindFunc, TryLevel and up to six UnwindData, in that
//! order, as many as `count` says (with count 1 Windows reads on past
//! the argument and faults; OTW stops at it).
//!
//! `longjmp(buffer, value)` returns from that `setjmp` again, with
//! `value` (1 for 0), and unwinds on its way: the frames registered
//! after the buffer's Registration are unwound (a `__finally` left runs,
//! `through-finally`), as RtlUnwind does, then the buffer's UnwindFunc,
//! when it has the cookie and one, is called with the buffer (the
//! compiler's local unwind of the frame `setjmp` was in), then the
//! registers are the buffer's again.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::eh::rd;
use crate::win32::{ApiContext, GuestMemory, Resume};

/// `_JUMP_BUFFER`'s cookie: the buffer is `_setjmp3`'s.
pub const COOKIE: u32 = 0x5643_3230;
/// TryLevel of a chain with no registration (its end, -1).
const CHAIN_END: u32 = u32::MAX;

/// `_setjmp3` (0, the first return) or `longjmp` (the call does not
/// return: the thread goes on where the buffer says).
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u32> {
    let buffer = a.first().copied().unwrap_or(0) as u32;
    match name {
        "_setjmp3" => {
            set_jump3(memory, buffer, a.get(1).copied().unwrap_or(0) as u32);
            Some(0)
        }
        "longjmp" => {
            long_jump(ctx, memory, buffer, a.get(1).copied().unwrap_or(0) as u32);
            Some(0)
        }
        _ => None,
    }
}

/// `_setjmp3(buffer, count, ...)`, called with the stack at its return
/// address (the arguments after it).
pub fn set_jump3(memory: &mut dyn GuestMemory, buffer: u32, count: u32) {
    let Some(registers) = memory.registers() else { return };
    let esp = registers.esp;
    let tib = memory.current_tib();
    let registration = rd(memory, tib);
    let mut fields = vec![
        (0, registers.ebp),
        (1, registers.ebx),
        (2, registers.edi),
        (3, registers.esi),
        (4, esp),
        (5, rd(memory, esp)),
        (6, registration),
        (8, COOKIE),
    ];
    // The arguments after the count: at the return address + 12.
    let extra = |memory: &mut dyn GuestMemory, i: u32| rd(memory, esp + 12 + 4 * i);
    if count == 0 {
        fields.push((9, 0));
        let level = if registration == CHAIN_END { CHAIN_END } else { rd(memory, registration + 12) };
        fields.push((7, level));
    } else {
        fields.push((9, extra(memory, 0)));
        if count >= 2 {
            fields.push((7, extra(memory, 1)));
        }
        for i in 0..count.saturating_sub(2).min(6) {
            fields.push((10 + i, extra(memory, 2 + i)));
        }
    }
    for (field, value) in fields {
        let _ = memory.write_u32(buffer + 4 * field, value);
    }
}

/// `longjmp(buffer, value)`.
pub fn long_jump(ctx: &ApiContext, memory: &mut dyn GuestMemory, buffer: u32, value: u32) {
    let field = |memory: &mut dyn GuestMemory, i: u32| rd(memory, buffer + 4 * i);
    let registration = field(memory, 6);
    let tib = memory.current_tib();
    let head = rd(memory, tib);
    if registration != head && registration != 0 {
        crate::win32::seh32::unwind_for_jump(ctx, memory, registration);
        if memory.resume_pending() || memory.stopping() {
            return;
        }
    }
    let unwind = field(memory, 9);
    if field(memory, 8) == COOKIE && unwind != 0 {
        let _ = memory.call_guest(unwind, &[buffer]);
        if memory.resume_pending() || memory.stopping() {
            return;
        }
    }
    let registers = memory.registers().unwrap_or_default();
    let (ebx, edi, esi) = (field(memory, 1), field(memory, 2), field(memory, 3));
    let (eip, esp, ebp) = (field(memory, 5), field(memory, 4), field(memory, 0));
    memory.request_resume(Resume {
        eip,
        // As `ret` leaves it: past the return address.
        esp: esp + 4,
        ebp,
        regs: Some([if value == 0 { 1 } else { value }, ebx, registers.ecx, registers.edx, esi, edi]),
        eflags: None,
    });
}

#[cfg(test)]
#[path = "jump32_tests.rs"]
mod tests;
