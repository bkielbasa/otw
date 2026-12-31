//! `SetWindowThemeAttribute` (#2588): what a window's caption leaves out,
//! for a program that draws there itself. The answers are Windows' as
//! measured (nana2588.cpp `theme`, Server 2025 and 2022, x64 and x86):
//! only WTA_NONCLIENT with a WTA_OPTIONS' eight bytes is taken, by any
//! window (a child, the desktop) and with bits that mean nothing too.
//!
//! WTNCA_NODRAWCAPTION and WTNCA_NODRAWICON leave the title and the icon
//! out of the caption. WTNCA_NOSYSMENU and WTNCA_NOMIRRORHELP (no system
//! menu from the icon; the help button's place in a mirrored window) are
//! kept, no more.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{E_FAIL, E_INVALIDARG, S_OK};
use crate::win32::{user, ApiContext, GuestMemory, GuestMemoryAt};

pub use crate::win32::theme::{caption_shows, NODRAWCAPTION, NODRAWICON};

const WTA_NONCLIENT: u32 = 1;

/// SetWindowThemeAttribute(hwnd, kind, &{ flags, mask }, size).
pub(super) fn set(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, kind: u32, data: u64, size: u32) -> u32 {
    if kind != WTA_NONCLIENT || size != 8 {
        return E_INVALIDARG;
    }
    let (Some(flags), Some(mask)) = (memory.read_u32_at(data), memory.read_u32_at(data + 4)) else { return E_INVALIDARG };
    let elsewhere = || hwnd == user::DESKTOP_HWND || crate::win32::xmsg::other_process(ctx, hwnd).is_some();
    if !user::is_window(ctx, hwnd) {
        return if hwnd != 0 && elsewhere() { S_OK } else { E_FAIL };
    }
    let mut shared = ctx.shared.borrow_mut();
    let kept = shared.uxtheme.caption_options.entry(hwnd).or_insert(0);
    let now = *kept & !mask | flags & mask;
    if core::mem::replace(kept, now) != now {
        if let Some(window) = shared.gui.window_mut(hwnd) {
            window.nc_dirty = true;
        }
    }
    S_OK
}

#[cfg(test)]
#[path = "options_tests.rs"]
mod tests;
