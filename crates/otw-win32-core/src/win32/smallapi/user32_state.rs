//! USER32's SetDoubleClickTime, SwapMouseButton, SetSysColors and
//! SetClassWord (#2261), as Windows answered `gui2261.c`
//! (testdata/gui2261-windows-x64.txt):
//!
//! - SetDoubleClickTime: TRUE; 0 gives the default 500 ms, more than
//!   5000 gives 5000 (`user::session_small`).
//! - SwapMouseButton: whether the buttons were swapped before; any
//!   non-zero value swaps them; SM_SWAPBUTTON says so after.
//! - SetSysColors: TRUE, and every top-level window gets
//!   WM_SYSCOLORCHANGE before it returns, also when it set no colour; an
//!   index that is no system colour is left out; a COLORREF whose high
//!   byte is set gives black.
//! - SetClassWord: the word before, in the class's extra bytes; a word
//!   that does not fit them whole, a negative index (GCW_ATOM too) and a
//!   class with none: 0 with ERROR_INVALID_INDEX; no window: 0 with
//!   ERROR_INVALID_WINDOW_HANDLE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{gfx, user::session_small, ApiContext, GuestMemory};

use super::{api, set_error, whole_all};

const U32: &str = "USER32.dll";
const ERROR_INVALID_INDEX: u32 = 1413;
const WM_SYSCOLORCHANGE: u32 = 0x0015;
/// The most colours one call sets.
const MOST: usize = 256;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "SetDoubleClickTime" | "SwapMouseButton" => 1,
        "SetSysColors" | "SetClassWord" => 3,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    Some(match name {
        "SetDoubleClickTime" => {
            session_small::set_double_click_time(args[0]);
            1
        }
        "SwapMouseButton" => u32::from(session_small::swap_buttons(args[0] != 0)),
        // (count, indices, COLORREFs)
        "SetSysColors" => {
            let a = whole_all(ctx, args);
            let count = (args[0] as i32).clamp(0, MOST as i32) as usize;
            let words = |memory: &mut dyn GuestMemory, at: u64| -> Vec<u32> {
                memory.read_bytes_at(at, count * 4).unwrap_or_default().chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
            };
            let (indices, colours) = (words(memory, a[1]), words(memory, a[2]));
            for (&index, &colour) in indices.iter().zip(&colours) {
                let rgb = if colour >> 24 == 0 { gfx::colorref_to_rgb(colour) } else { 0 };
                session_small::set_colour(index, rgb);
            }
            // The colours are the session's: every other process's
            // top-level windows are told too, not waited for (#2438).
            crate::win32::tell::tell_others(ctx, memory, crate::win32::xmsg::Kind::Notify, WM_SYSCOLORCHANGE, 0, 0);
            let windows = crate::win32::user::broadcast_windows(&ctx.shared.borrow().gui, false);
            for hwnd in windows {
                api(ctx, memory, U32, "SendMessageW", &[hwnd, WM_SYSCOLORCHANGE, 0, 0]);
            }
            1
        }
        // (window, byte offset, word)
        "SetClassWord" => {
            let index = args[1] as i32;
            if index < 0 {
                // (Without a window too: its error first.)
                if ctx.shared.borrow().gui.window(args[0]).is_none() {
                    set_error(ctx, 1400);
                } else {
                    set_error(ctx, ERROR_INVALID_INDEX);
                }
                return Some(0);
            }
            crate::win32::user::class_extra(ctx, args[0], index as u32, 2, Some(u64::from(args[2] & 0xFFFF))).unwrap_or(0) as u32
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "user32_state_tests.rs"]
mod tests;
