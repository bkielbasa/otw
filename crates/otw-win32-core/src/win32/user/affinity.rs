//! SetWindowDisplayAffinity and GetWindowDisplayAffinity (#2042).
//!
//! KeePassXC asks WDA_EXCLUDEFROMCAPTURE for each of its top-level
//! windows and shows a warning banner when that fails. What each call
//! answers is Windows' (windows-oracle `wda2042.c`, run 51707365639 and
//! round b 51707719352, Windows Server 2025 and 2022, x86 and x64 alike;
//! replayed by `affinity_tests`):
//!
//! - A top-level window of the caller's (shown or hidden, owned, layered):
//!   Set takes 0 and any value with bit 0 or bit 4 set (WDA_MONITOR 1,
//!   WDA_EXCLUDEFROMCAPTURE 0x11, but also 3, 0x10, 0xFFFFFFFF) and
//!   returns TRUE, the last error untouched; any other (2, 4, 0x20,
//!   0x80000000) is FALSE, ERROR_INVALID_PARAMETER. Get gives back the
//!   value as set.
//! - A child or a message-only window: both FALSE,
//!   ERROR_INVALID_PARAMETER.
//! - Another process's window: Set FALSE, ERROR_ACCESS_DENIED; Get TRUE
//!   with what that process set. The desktop window: Set
//!   ERROR_ACCESS_DENIED, Get ERROR_INVALID_PARAMETER.
//! - No window (0, a stale or made-up handle): FALSE,
//!   ERROR_INVALID_WINDOW_HANDLE.
//! - Get with nowhere to write: FALSE, ERROR_NOACCESS.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NOACCESS: u32 = 998;
const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, "SetWindowDisplayAffinity" | "GetWindowDisplayAffinity").then_some(2)
}

/// Whether Windows takes `value` for SetWindowDisplayAffinity.
pub fn takes(value: u32) -> bool {
    value == 0 || value & 0x11 != 0
}

/// A window of the caller's that can have an affinity: a top-level one
/// that is not message-only. (Some(false): one of its own that cannot.)
pub(super) fn own_top_level(ctx: &ApiContext, hwnd: u32) -> Option<bool> {
    let shared = ctx.shared.borrow();
    let w = shared.gui.window(hwnd)?;
    let child = w.parent != 0 && w.style & WS_CHILD != 0;
    let message_only = w.parent == HWND_MESSAGE || w.owner == HWND_MESSAGE;
    Some(!child && !message_only)
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let hwnd = args[0];
    let fail = |error: u32| {
        ctx.shared.borrow_mut().last_error = error;
        0
    };
    let own = own_top_level(ctx, hwnd);
    if name == "SetWindowDisplayAffinity" {
        let value = args[1];
        match own {
            Some(true) if takes(value) => {
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.display_affinity = value;
                }
                // (Captures of the screen show it another way, #2754.)
                ctx.shared.borrow().gui.mark_layer_dirty();
                // (Other processes' GetWindowDisplayAffinity reads it.)
                crate::win32::embed::publish(ctx);
                1
            }
            Some(_) => fail(ERROR_INVALID_PARAMETER),
            None if hwnd == DESKTOP_HWND || crate::win32::xmsg::other_process(ctx, hwnd).is_some() => fail(ERROR_ACCESS_DENIED),
            None => fail(ERROR_INVALID_WINDOW_HANDLE),
        }
    } else {
        let value = match own {
            Some(true) => ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.display_affinity),
            Some(false) => return fail(ERROR_INVALID_PARAMETER),
            None if hwnd == DESKTOP_HWND => return fail(ERROR_INVALID_PARAMETER),
            None if crate::win32::xmsg::other_process(ctx, hwnd).is_some() => match crate::win32::embed::geometry_of(hwnd) {
                Some(g) if g.child => return fail(ERROR_INVALID_PARAMETER),
                Some(g) => g.affinity,
                // (Not published yet: none set.)
                None => 0,
            },
            None => return fail(ERROR_INVALID_WINDOW_HANDLE),
        };
        let at = crate::win32::x64::whole_arg(ctx, args, 1);
        if at == 0 || memory.write_u32_at(at, value).is_none() {
            return fail(ERROR_NOACCESS);
        }
        1
    }
}
