//! The window values the 32-bit Get/SetWindowLong of a 64-bit program
//! refuse (#2261), and what GetWindowWord and SetWindowWord reach (#2366).
//!
//! In a 64-bit process GWLP_WNDPROC (-4), GWLP_HINSTANCE (-6) and
//! GWLP_HWNDPARENT (-8) are pointers, and GetWindowLongA/W and
//! SetWindowLongA/W answer 0 with ERROR_INVALID_INDEX for them, changing
//! nothing; a 32-bit process's read and set them
//! (`scripts/windows-oracle/gui2261b.c`, part `winlong`, the same on
//! Server 2025 and 2022).
//! OTW's set the low half: a window procedure of 0xDEADBEEF, called
//! when the window was destroyed.
//!
//! The words (`scripts/windows-oracle/gui2366.c`, part `winword`, run
//! 51925434994, Server 2025 and 2022, 32-bit and 64-bit programs alike):
//! GetWindowWord and SetWindowWord read and write two of the window's
//! extra bytes at any offset that leaves two (0 to cbWndExtra - 2, odd
//! ones too) and the low word of GWLP_USERDATA (-21); SetWindowWord also
//! writes the low word of GWL_STYLE (-16), with no WM_STYLECHANGING or
//! WM_STYLECHANGED, though GetWindowWord does not read it. Every other
//! index (the procedure, the instance, the parent, the ID, the extended
//! style, an offset past the extra bytes, any other negative number): 0
//! with ERROR_INVALID_INDEX, nothing changed. A handle that is no window:
//! 0, the last error left as it was. OTW's SetWindowWord wrote the low
//! word of the window procedure, which DestroyWindow then called.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestWindow};

pub const ERROR_INVALID_INDEX: u32 = 1413;

const GWL_STYLE: i32 = -16;
const GWLP_USERDATA: i32 = -21;

/// Whether `index` is a value only Get/SetWindowLongPtr reach in a
/// 64-bit process.
pub fn pointer_only(index: u32) -> bool {
    matches!(index as i32, -4 | -6 | -8)
}

/// The word of `window` at `index` as GetWindowWord reads it; None for
/// an index it refuses.
fn word(window: &GuestWindow, index: i32) -> Option<u32> {
    match index {
        GWLP_USERDATA => Some(window.user_data as u32 & 0xFFFF),
        i if i >= 0 => {
            let bytes = window.extra.get(i as usize..i as usize + 2)?;
            Some(u32::from(u16::from_le_bytes([bytes[0], bytes[1]])))
        }
        _ => None,
    }
}

/// GetWindowWord(hwnd, index).
pub fn get_word(ctx: &ApiContext, hwnd: u32, index: u32) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let Some(window) = shared.gui.window(hwnd) else { return 0 };
    match word(window, index as i32) {
        Some(value) => value,
        None => {
            shared.last_error = ERROR_INVALID_INDEX;
            0
        }
    }
}

/// SetWindowWord(hwnd, index, value): the word that was there.
pub fn set_word(ctx: &ApiContext, hwnd: u32, index: u32, value: u32) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let Some(window) = shared.gui.window_mut(hwnd) else { return 0 };
    let value = value & 0xFFFF;
    let index = index as i32;
    // (The style's low word is written, not read.)
    if index == GWL_STYLE {
        let old = window.style & 0xFFFF;
        window.style = window.style & 0xFFFF_0000 | value;
        return old;
    }
    let Some(old) = word(window, index) else {
        shared.last_error = ERROR_INVALID_INDEX;
        return 0;
    };
    if index == GWLP_USERDATA {
        window.user_data = window.user_data & !0xFFFF | u64::from(value);
    } else {
        window.extra[index as usize..index as usize + 2].copy_from_slice(&(value as u16).to_le_bytes());
    }
    old
}

#[cfg(test)]
#[path = "long_index_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "window_word_tests.rs"]
mod word_tests;
