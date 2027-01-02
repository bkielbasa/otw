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

/// Whether WM_SETREDRAW FALSE took WS_VISIBLE from the window or from one
/// it is a child in: nothing of it is invalidated then, so neither
/// UpdateWindow nor the message loop has it painted (Windows Server 2025
/// and 2022, x86 and x64, `redraw2901.c`, run 52648500686, kept as
/// `testdata/redraw2901-windows.txt`).
pub(super) fn redraw_is_off(gui: &GuiState, hwnd: u32) -> bool {
    let mut current = hwnd;
    for _ in 0..32 {
        let Some(window) = gui.window(current) else {
            return false;
        };
        if window.redraw_off {
            return true;
        }
        if window.parent == 0 || window.style & WS_CHILD == 0 {
            return false;
        }
        current = window.parent;
    }
    false
}

/// What waits to be painted of a window that redraw was taken from, and of
/// its children, is dropped: it does not come back with the bit.
fn drop_updates(gui: &mut GuiState, hwnd: u32) {
    let off: Vec<u32> = gui.windows.iter().map(|w| w.hwnd).filter(|&w| redraw_is_off(gui, w)).collect();
    for window in off {
        if window != hwnd && !super::invalidate::is_descendant(gui, window, hwnd) {
            continue;
        }
        if let Some(window) = gui.window_mut(window) {
            // (The erase it asked for stays pending: InvalidateRect
            // without one then still brings WM_ERASEBKGND, where after
            // ValidateRect it does not; eraseflag3004.c, run 52706773852.
            // NSIS destroys its welcome page, turns redraw off and on and
            // invalidates its window so: the page's picture stayed round
            // every later one, #3004.)
            window.update = Default::default();
        }
    }
}

/// ShowWindow(SW_HIDE) of a child whose bit WM_SETREDRAW took: Windows
/// does nothing and sends nothing, and the child is a hidden one from then
/// on, which its parent paints over (a window without WS_VISIBLE is not
/// clipped out of its parent and gets no WM_PAINT). A program that hides
/// a child while it is frozen and never thaws it counts on that: wxWidgets
/// sends WM_SETREDRAW TRUE to shown windows only, and PrusaSlicer hides
/// its "Export G-code" row so (#2962). OTW takes the child off the screen
/// at once: nothing would else draw over it. A top-level window is left
/// as it is.
pub(super) fn hide_child_with_redraw_off(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(window) = shared.gui.window_mut(hwnd) else {
        return;
    };
    if !(window.visible && window.redraw_off && window.style & WS_CHILD != 0) {
        return;
    }
    window.visible = false;
    window.redraw_off = false;
    let (parent, rect) = (window.parent, Rect::sized(window.x, window.y, window.width, window.height));
    invalidate_parent_area(&mut shared.gui, parent, rect);
    shared.gui.mark_dirty();
}

/// Erase `parent` at once after a shown child inside it was hidden or
/// destroyed, before the child's WM_WINDOWPOSCHANGED (#3042;
/// `eraseflag3004.c`, run 52706773852, cases D01 and DVI): Windows sends
/// WM_ERASEBKGND inside DestroyWindow and ShowWindow(SW_HIDE) while the
/// parent's redraw is on, so turning redraw off and on right after with no
/// WM_PAINT still leaves the parent's background in the child's place.
pub(super) fn erase_parent_now(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u32) {
    let shown = {
        let shared = ctx.shared.borrow();
        parent != 0 && is_visible_chain(&shared.gui, parent) && !redraw_is_off(&shared.gui, parent)
    };
    if shown {
        super::keptbits::erase_now(ctx, memory, parent);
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
        // (Only a window that has the bit loses it; it stays drawn.) What
        // was still to be painted is dropped, and turning redraw on
        // does not bring it back (#2899; zeropaint2899.c, run
        // 52635491280: GetUpdateRect none and no WM_PAINT). wxMaxima
        // moves an invalid rich edit out of its panel and turns redraw
        // off and on: a WM_PAINT then asked for a bitmap of no height.
        window.redraw_off = window.visible;
        drop_updates(&mut shared.gui, hwnd);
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
