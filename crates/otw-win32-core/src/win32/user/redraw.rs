//! WM_SETREDRAW and the WS_VISIBLE bit (#2303).
//!
//! Windows Server 2025 and 2022, x64 and x86 alike
//! (`scripts/windows-oracle/vis2303.c`, run 51860926788, kept as
//! `testdata/vis2303-windows.txt`): DefWindowProc's WM_SETREDRAW does
//! nothing but change the style's WS_VISIBLE, with no message of its own.
//!
//! - FALSE takes the bit from a window that has it: GetWindowLong's style
//!   is without it and IsWindowVisible is FALSE (its children's too),
//!   while the window stays on the screen as it was. FALSE again, or to a
//!   hidden window, changes nothing.
//! - TRUE gives the bit to a window that lacks it, a hidden one too (one
//!   made without WS_VISIBLE or hidden by ShowWindow counts as visible
//!   from then on: `WM_SETREDRAW 1 -> 0: c style=50000000 visible=1`).
//! - A window whose bit WM_SETREDRAW took is a hidden one to ShowWindow
//!   and SetWindowPos: SW_SHOW sends WM_SHOWWINDOW 1 and the
//!   WM_WINDOWPOSCHANGING and WM_WINDOWPOSCHANGED of a show and answers 0
//!   ("was not visible"); SW_HIDE does nothing and answers 0.
//!
//! OTW keeps "on the screen" (`GuestWindow::visible`, what the desktop
//! draws and the pointer finds) apart from the bit taken this way
//! (`GuestWindow::redraw_off`): [`style_visible`] is the bit, which
//! GetWindowLong, IsWindowVisible, ShowWindow, SetWindowPos and
//! SetWindowLong go by.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// WM_SETREDRAW.
pub const WM_SETREDRAW: u32 = 0x000B;

/// Whether the window's style has WS_VISIBLE.
pub fn style_visible(window: &GuestWindow) -> bool {
    window.visible && !window.redraw_off
}

/// The style's WS_VISIBLE given or taken with no message (ShowWindow,
/// SetWindowPos and SetWindowLong once theirs are sent): given, the
/// window is on the screen; taken, it leaves it, unless WM_SETREDRAW had
/// taken the bit already (it stays where it is, as on Windows, where
/// nothing is drawn or erased then).
pub(super) fn set_style_visible(window: &mut GuestWindow, visible: bool) {
    if visible {
        window.visible = true;
        window.redraw_off = false;
    } else if !window.redraw_off {
        window.visible = false;
    }
}

/// DefWindowProc's WM_SETREDRAW: `on` gives the window WS_VISIBLE, else
/// it is taken. Answers 0.
pub(super) fn set_redraw(ctx: &ApiContext, hwnd: u32, on: bool) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let Some(window) = shared.gui.window_mut(hwnd) else {
        return 0;
    };
    if !on {
        // (Only a window that has the bit loses it; it stays drawn.)
        window.redraw_off = window.visible;
        return 0;
    }
    if style_visible(window) {
        return 0;
    }
    let shown = !window.visible;
    window.visible = true;
    window.redraw_off = false;
    if shown {
        // A hidden window is on the screen from now on. (Windows draws
        // nothing until the program invalidates it; OTW has it painted,
        // which a program that turns redraw on asks for next anyway.)
        invalidate_all(&mut shared.gui, hwnd);
        shared.gui.mark_dirty();
    }
    0
}
