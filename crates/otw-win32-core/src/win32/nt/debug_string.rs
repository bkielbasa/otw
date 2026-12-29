//! OutputDebugString: its exception to the vectored handlers and the debug monitor.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// OutputDebugStringA's exception: (length with its NUL, ANSI string).
pub const DBG_PRINTEXCEPTION_C: u32 = 0x4001_0006;

/// The process's vectored exception and continue handlers and its
/// top-level filter, for an exception dispatch (`eh::dispatcher_with`).
pub fn exception_handlers(ctx: &ApiContext) -> crate::kernel::eh::Vectored {
    let shared = ctx.shared.borrow();
    crate::kernel::eh::Vectored {
        exception: shared.nt.vectored.iter().map(|&(_, handler)| handler).collect(),
        continue_: shared.nt.continue_handlers.iter().map(|&(_, handler)| handler).collect(),
        filter: shared.unhandled_filter,
        check: crate::win32::seh32::handler_check(ctx),
    }
}

/// OutputDebugStringW's, since Windows 10: (length with its NUL in UTF-16
/// units, wide string, length with its NUL, the string in the ANSI code
/// page).
pub const DBG_PRINTEXCEPTION_WIDE_C: u32 = 0x4001_000A;

/// `OutputDebugStringA`/`W(text)`. There is no debugger (OTW has none):
/// on Windows the call raises DBG_PRINTEXCEPTION_C inside an `__except`
/// of its own, so the process's vectored handlers see it (crash reporters
/// and loggers collect debug strings that way) and its frame handlers
/// never do; then it is handled and the call returns, the last error as
/// it was. OutputDebugStringW raises DBG_PRINTEXCEPTION_WIDE_C first; a
/// vectored handler returning EXCEPTION_CONTINUE_EXECUTION ends it there,
/// else the A exception follows with the ANSI copy (Wine's tests of
/// Windows 10). With no vectored handler there is nothing to raise to.
/// OTW prints the string when OTW_DEBUG_STRINGS is set (#263). Then a
/// debug monitor (DbgView), if one listens, is handed the string
/// (`debug_monitor`, #285).
pub(super) fn output_debug_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, pointer: u64) {
    // (W with no string does nothing; A takes it as an empty one.)
    if wide && pointer == 0 {
        return;
    }
    let call = if wide { "OutputDebugStringW" } else { "OutputDebugStringA" };
    // (The string at its whole address, above 4 GiB as well, #2246; its
    // low half only tells this call from another when it is made again.)
    let text = pointer as u32;
    let units = wide.then(|| unicode::read_wstr_at(memory, pointer));
    let ansi = match &units {
        Some(units) => unicode::wide_to_ansi(units),
        None if pointer == 0 => Vec::new(),
        None => crate::win32::read_cstr_at(memory, pointer),
    };
    if crate::win32::kobj::debug_monitor_maybe() && crate::win32::sync::made_again(ctx, memory.current_thread(), call, &[text]) == Some(MONITOR_STEP) {
        // Made again after waiting for the monitor off the CPU: the rest
        // was done.
        debug_monitor(ctx, memory, call, text, &ansi);
        return;
    }
    // Made again after its exception's vectored handlers ran in guest
    // code (`seh64::Raise::InGuest`, #489): on from that raise.
    let raised = crate::win32::seh64::raised_before(ctx, memory);
    if raised.is_none() && std::env::var_os("OTW_DEBUG_STRINGS").is_some() {
        eprint!("[debug] {}", String::from_utf8_lossy(&ansi));
    }
    if (raised.is_some() || !ctx.shared.borrow().nt.vectored.is_empty()) && !raise_debug_string(ctx, memory, units.as_deref(), pointer, &ansi, raised) {
        return;
    }
    debug_monitor(ctx, memory, call, text, &ansi);
}

/// The step OutputDebugString comes off the CPU at: waiting for a debug
/// monitor to take the last string (`made_again`).
const MONITOR_STEP: u32 = 1;

/// How many ms OutputDebugString waits for a busy monitor, as Windows' does.
const MONITOR_WAIT_MS: u32 = 10_000;

/// OutputDebugString hands `ansi` to a debug monitor (DbgView, or any
/// program that made the DBWIN_BUFFER section and the DBWIN_BUFFER_READY
/// and DBWIN_DATA_READY events), as Windows' does once the exception is
/// handled (#285): it waits up to 10 seconds for the monitor's buffer to
/// be free, then writes the process id and the string into it and sets
/// DATA_READY (`kobj::Kernel::debug_monitor_write`). A thread that comes
/// off the CPU while it waits goes on waiting when the call is made again,
/// for the rest of the 10 seconds (#2631).
fn debug_monitor(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: &'static str, text: u32, ansi: &[u8]) {
    if !crate::win32::kobj::debug_monitor_maybe() {
        return;
    }
    let pid = ctx.shared.borrow().pid;
    crate::win32::sync::limits::limited(ctx, memory, call, &[u64::from(text)], |_| MONITOR_WAIT_MS, |memory, limit| loop {
        if crate::win32::kobj::with(|k| k.debug_monitor_write(pid, ansi)) != crate::win32::kobj::DebugMonitor::Busy {
            return;
        }
        if limit.over() {
            return;
        }
        let last_error = ctx.shared.borrow().last_error;
        let went_on = crate::win32::sync::pause(ctx, memory, 5);
        ctx.shared.borrow_mut().last_error = last_error;
        if !went_on {
            crate::win32::sync::came_off_in(ctx, memory.current_thread(), call, &[text], MONITOR_STEP);
            return;
        }
    })
}

/// OutputDebugString's exceptions, to the process's vectored handlers
/// (see `output_debug_string`): false when the call is over for now, a
/// handler having gone on elsewhere, or the call returning into the
/// handlers (they run in guest code, and the call is made again when
/// they are done: `before` is then how the exception raised before
/// ended, with the ANSI copy and the last error it carried).
fn raise_debug_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, units: Option<&[u16]>, pointer: u64, ansi: &[u8], before: Option<(u32, bool, [u64; 2])>) -> bool {
    use crate::win32::seh64::{raise_to_vectored, Raise};
    // The ANSI string the exception points at: the program's own for A,
    // the conversion for W.
    let (copy, last_error) = match before {
        Some((_, _, [copy, last_error])) => (copy as u32, last_error as u32),
        None => {
            let copy = if units.is_some() || pointer == 0 {
                let at = alloc(ctx, ansi.len() as u32 + 1);
                let _ = memory.write_bytes(at, &[ansi, &[0u8][..]].concat());
                at
            } else {
                0
            };
            (copy, ctx.shared.borrow().last_error)
        }
    };
    let carried = [copy as u64, last_error as u64];
    let (ansi_at, ansi_length) = (if copy != 0 { copy as u64 } else { pointer }, ansi.len() as u64 + 1);
    let call = if units.is_some() { "OutputDebugStringW" } else { "OutputDebugStringA" };
    // The wide exception, then, unless a handler continued it, the ANSI
    // one; each once.
    let mut done = before.map(|(code, continued, _)| (code, continued));
    if let (None, Some(units)) = (done, units) {
        let params = [units.len() as u64 + 1, pointer, ansi_length, ansi_at];
        match raise_to_vectored(ctx, memory, call, DBG_PRINTEXCEPTION_WIDE_C, &params, carried) {
            Raise::InGuest => return false,
            Raise::Done(continued) => done = Some((DBG_PRINTEXCEPTION_WIDE_C, continued)),
        }
    }
    if matches!(done, None | Some((DBG_PRINTEXCEPTION_WIDE_C, false))) && raise_to_vectored(ctx, memory, call, DBG_PRINTEXCEPTION_C, &[ansi_length, ansi_at], carried) == Raise::InGuest {
        return false;
    }
    if memory.resume_pending() || memory.stopping() {
        return false;
    }
    let mut shared = ctx.shared.borrow_mut();
    if copy != 0 {
        shared.heap.free(copy);
    }
    shared.last_error = last_error;
    true
}
