//! The MSVC language runtime's exception handling for 32-bit programs:
//! C++ `try`/`catch` and `throw` ([`frame32`]) and `__try`/`__except`/
//! `__finally` (`_except_handler3`, `_except_handler4_common`), from
//! MSVCRT20.DLL, MSVCRT.DLL and ucrtbase.dll. These are frame handlers
//! called by the kernel's exception dispatcher (`kernel::eh`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::eh::{
        self, global_unwind, raise, rd, rdi, trace, wr, CONTINUE_EXECUTION, CONTINUE_SEARCH,
        EH_EXIT_UNWIND, EH_NONCONTINUABLE, EH_UNWINDING,
    },
    win32::{ApiContext, ApiOutcome, GuestMemory, Resume},
};

mod frame32;
pub use frame32::{frame_handler, throw, Cxx32};

#[cfg(test)]
mod except_handler4_tests;

pub const CXX_EXCEPTION: u32 = 0xE06D_7363;

/// The functions here that MSVCRT.DLL and ucrtbase.dll both export to
/// 32-bit programs (`__uncaught_exceptions` ucrtbase.dll alone), and
/// their arguments.
pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "__uncaught_exception" | "__uncaught_exceptions" => 0,
        "_CxxThrowException" => 2,
        "__CxxFrameHandler" | "__CxxFrameHandler2" | "__CxxFrameHandler3" | "_except_handler3" => 4,
        // What `__except` of code built with /GS calls (#2551).
        "_except_handler4_common" => 6,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    arg_count(name)?;
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    Some(match name {
        "_CxxThrowException" => throw(memory, arg(0), arg(1)),
        // `std::uncaught_exceptions` and its forerunner.
        "__uncaught_exceptions" => ApiOutcome::cdecl(crate::win32::ucrt::cxx_helpers::processing(ctx, memory) as u32),
        "__uncaught_exception" => ApiOutcome::cdecl(u32::from(crate::win32::ucrt::cxx_helpers::processing(ctx, memory) != 0)),
        "_except_handler3" => ApiOutcome::cdecl(except_handler3(ctx, memory, arg(0), arg(1), arg(2))),
        "_except_handler4_common" => ApiOutcome::cdecl(except_handler4_common(ctx, memory, args)),
        _ => {
            // The function's FuncInfo is in EAX.
            let funcinfo = memory.registers().map_or(0, |r| r.eax);
            frame_handler(ctx, memory, arg(0), arg(1), arg(2), funcinfo)
        }
    })
}

/// Name of the thrown C++ type, for diagnostics.
pub fn cxx_type_name(memory: &mut dyn GuestMemory, record: u32) -> Option<String> {
    if rd(memory, record) != CXX_EXCEPTION || rd(memory, record + 16) < 3 {
        return None;
    }
    let info = rd(memory, record + 28);
    let table = rd(memory, info + 12);
    if info == 0 || table == 0 || rd(memory, table) == 0 {
        return None;
    }
    let first = rd(memory, table + 4);
    let descriptor = rd(memory, first + 4);
    let name = crate::win32::read_cstr(memory, descriptor + 8);
    Some(String::from_utf8_lossy(&name).into_owned())
}

// ── SEH (_except_handler3) ───────────────────────────────────────────────

/// Run `__finally` blocks from the current try level down to `stop`
/// (`_local_unwind2`).
pub fn seh_local_unwind(memory: &mut dyn GuestMemory, frame: u32, stop: i32) {
    let scope_table = rd(memory, frame + 8);
    local_unwind(memory, frame, scope_table, stop);
}

/// [`seh_local_unwind`] by the scopes at `scope_table`; whether a block ran.
fn local_unwind(memory: &mut dyn GuestMemory, frame: u32, scope_table: u32, stop: i32) -> bool {
    let ebp = frame + 16;
    let mut level = rdi(memory, frame + 12);
    let mut ran = false;
    for _ in 0..1024 {
        if level == -1 || level == stop || level < 0 {
            break;
        }
        let entry = scope_table + level as u32 * 12;
        let prev = rdi(memory, entry);
        let filter = rd(memory, entry + 4);
        let handler = rd(memory, entry + 8);
        wr(memory, frame + 12, prev as u32);
        if filter == 0 && handler != 0 {
            ran = true;
            memory.call_guest_ex(handler, &[], Some(ebp), None);
            if memory.resume_pending() || memory.stopping() {
                return ran;
            }
        }
        level = prev;
    }
    ran
}

/// `_except_handler3(record, frame, context, dispatcher)`.
pub fn except_handler3(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    record: u32,
    frame: u32,
    context: u32,
) -> u32 {
    let scope_table = rd(memory, frame + 8);
    except_handler(ctx, memory, record, frame, context, scope_table, &mut |_| ())
}

/// `_except_handler4_common(cookie, check, record, frame, context,
/// dispatcher)` (#2551), what a 32-bit program's own `_except_handler4`
/// (code built with /GS) calls. The frame is `_except_handler3`'s with
/// its scope table's address XORed with the security cookie; -2 is the
/// level outside every `__try`. Before its scopes the table says where
/// the frame keeps its two cookies (LLVM's EH4ScopeTable,
/// lib/CodeGen/AsmPrinter/WinException.cpp): GSCookieOffset (-2: none),
/// GSCookieXOROffset, EHCookieOffset, EHCookieXOROffset, from EBP, with
/// `(ebp + XOROffset) ^ [ebp + Offset]` the security cookie. The
/// program's `check` (`__fastcall`) is given each and does not return
/// from another value: at first, and again once a filter or a `__finally`
/// block of the frame's ran and before its `__except` block is entered,
/// as each could have written over them (eh2551.cpp's `seh4`).
pub fn except_handler4_common(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let &[cookie, check, record, frame, context, ..] = args else { return CONTINUE_SEARCH };
    let table = rd(memory, frame.wrapping_add(8)) ^ rd(memory, cookie);
    let ebp = frame.wrapping_add(16);
    let mut checks = |memory: &mut dyn GuestMemory| {
        for place in [0, 8] {
            let offset = rdi(memory, table.wrapping_add(place));
            if place == 0 && offset == -2 {
                continue;
            }
            let xor = rd(memory, table.wrapping_add(place + 4));
            let value = rd(memory, ebp.wrapping_add_signed(offset)) ^ ebp.wrapping_add(xor);
            memory.call_guest_ex(check, &[], None, Some(value));
            if memory.resume_pending() || memory.stopping() {
                return;
            }
        }
    };
    checks(memory);
    if memory.resume_pending() || memory.stopping() {
        return CONTINUE_SEARCH;
    }
    except_handler(ctx, memory, record, frame, context, table.wrapping_add(16), &mut checks)
}

/// A frame's `__try` blocks by the scopes at `scope_table` ({ the level
/// outside, filter or 0, `__except` block or `__finally` }). `checks` runs
/// after the program's functions did.
fn except_handler(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    record: u32,
    frame: u32,
    context: u32,
    scope_table: u32,
    checks: &mut dyn FnMut(&mut dyn GuestMemory),
) -> u32 {
    let flags = rd(memory, record + 4);
    if flags & (EH_UNWINDING | EH_EXIT_UNWIND) != 0 {
        if local_unwind(memory, frame, scope_table, -1) && !memory.resume_pending() && !memory.stopping() {
            checks(memory);
        }
        return CONTINUE_SEARCH;
    }
    let ebp = frame + 16;
    // GetExceptionInformation() reads EXCEPTION_POINTERS from [ebp-0x14].
    let pointers = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
    wr(memory, pointers, record);
    wr(memory, pointers + 4, context);
    wr(memory, frame - 4, pointers);
    let mut level = rdi(memory, frame + 12);
    let mut result = CONTINUE_SEARCH;
    let mut asked = false;
    for _ in 0..1024 {
        if level < 0 {
            break;
        }
        let entry = scope_table + level as u32 * 12;
        let prev = rdi(memory, entry);
        let filter = rd(memory, entry + 4);
        let handler = rd(memory, entry + 8);
        if filter != 0 {
            asked = true;
            let verdict = memory
                .call_guest_ex(filter, &[], Some(ebp), None)
                .unwrap_or(0) as i32;
            if memory.resume_pending() || memory.stopping() {
                break;
            }
            if trace() {
                eprintln!("[eh] __except filter {filter:#010x} at level {level} -> {verdict}");
            }
            if verdict < 0 {
                result = CONTINUE_EXECUTION;
                break;
            }
            if verdict > 0 {
                global_unwind(memory, frame, record, context);
                if memory.resume_pending() || memory.stopping() {
                    break;
                }
                local_unwind(memory, frame, scope_table, level);
                if memory.resume_pending() || memory.stopping() {
                    break;
                }
                checks(memory);
                if memory.resume_pending() || memory.stopping() {
                    break;
                }
                wr(memory, frame + 12, prev as u32);
                let tib = memory.current_tib();
                wr(memory, tib, frame);
                let esp = rd(memory, frame - 8);
                memory.request_resume(Resume {
                    eip: handler,
                    esp,
                    ebp,
                    regs: None,
                    eflags: None,
                });
                break;
            }
        }
        level = prev;
    }
    if asked && !memory.resume_pending() && !memory.stopping() {
        checks(memory);
    }
    ctx.shared.borrow_mut().heap.free(pointers);
    result
}

/// `_XcptFilter(code, pointers)`: the CRT's last-chance filter round
/// `main`, as MSVCRT's. An exception that raises a signal (an access
/// violation SIGSEGV, an illegal instruction SIGILL, a floating-point
/// fault SIGFPE) whose handler the program set with `signal()` has it
/// called, reset to SIG_DFL first, and goes on (EXCEPTION_CONTINUE_EXECUTION;
/// SIG_IGN too, without a call; #332). Otherwise it is
/// UnhandledExceptionFilter's answer: the program's top-level filter (its
/// crash reporter) first, else a report and EXCEPTION_EXECUTE_HANDLER, the
/// startup code's handler ending the process (#310).
pub fn xcpt_filter(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32, pointers: u64) -> u32 {
    if let Some(verdict) = crate::win32::ucrt::runtime::exception_filter(ctx, memory, code, pointers) {
        return verdict as u32;
    }
    if memory.ptr_size() == 4 {
        let record = rd(memory, pointers as u32);
        if let Some(name) = cxx_type_name(memory, record) {
            eprintln!("[eh] unhandled C++ exception of type {name} ({code:#010x})");
        }
    }
    crate::win32::xp::unhandled_exception_filter(ctx, memory, pointers) as u32
}
