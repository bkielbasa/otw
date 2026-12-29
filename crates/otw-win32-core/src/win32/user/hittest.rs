//! Which window is under the pointer (#2710): the mouse's own hit test,
//! `WindowFromPoint`, and the ChildWindowFromPoint functions.
//!
//! As measured on Windows Server 2025 (scripts/windows-oracle/hit2710.c,
//! run 52463733731, testdata/hit2710-windows.txt; the same for x86 and x64
//! and for comctl32 5 and 6):
//!
//! - The windows at the point are asked from the top one down, a window's
//!   children before itself, each with WM_NCHITTEST; one that answers
//!   HTTRANSPARENT passes the mouse on to what is under it: a sibling (and
//!   what is inside it), then the parent, then the next top-level window.
//!   Hidden and disabled child windows, and ones whose window region does
//!   not have the point, are passed over unasked, with everything in them.
//! - `WindowFromPoint` and the wheel go the same way. The disabled
//!   top-level window is the answer, unasked.
//! - Only within a thread: a window of another thread under a transparent
//!   one is not given the mouse, and `WindowFromPoint` answers it unasked.
//! - A window that answers HTNOWHERE or HTERROR has the point, but gets no
//!   mouse message, only WM_SETCURSOR; the wheel it does get.
//! - A group box answers HTTRANSPARENT wherever it is asked, disabled or
//!   with BS_NOTIFY too; a static without SS_NOTIFY too; every other kind
//!   of button HTCLIENT.
//! - ChildWindowFromPoint(Ex) asks nobody: the parent's own children, what
//!   the flags say skipped. RealChildWindowFromPoint passes over hidden
//!   children, and over a group box when another child is under it (not
//!   over disabled, WS_EX_TRANSPARENT or static ones). All three keep to
//!   the children's window regions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What a hit test found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Under {
    /// No window of this process, or only ones that pass the mouse on.
    Nothing,
    /// A disabled top-level window (a dialog's owner): not asked.
    Disabled(u32),
    /// Another thread's window than the one that would ask: not asked.
    Foreign(u32),
    /// This window, and its answer to WM_NCHITTEST.
    Window(u32, i32),
}

/// The windows of the subtree of `hwnd` at screen point (sx, sy), in the
/// order they are asked: the topmost first, children before their parent;
/// hidden and disabled children left out with what is in them.
fn stack_in(gui: &GuiState, hwnd: u32, sx: i32, sy: i32, depth: u32, out: &mut Vec<u32>) {
    let Some(window) = gui.window(hwnd) else { return };
    let (cx, cy) = client_screen_origin(gui, hwnd);
    let (cw, ch) = client_size(window);
    if depth < 32 && Rect::sized(cx, cy, cw, ch).contains(sx, sy) {
        for child in children(gui, hwnd).into_iter().rev() {
            let Some(w) = gui.window(child).filter(|w| w.visible && !w.disabled) else { continue };
            let rect = Rect::sized(cx + rtl::child_left(window, w), cy + w.y, w.width, w.height);
            if rect.contains(sx, sy) && in_window_region(w, sx - rect.left, sy - rect.top) {
                stack_in(gui, child, sx, sy, depth + 1, out);
            }
        }
    }
    out.push(hwnd);
}

/// The window of `hwnd`'s subtree that is asked first at the screen point:
/// the deepest visible and enabled child there, or `hwnd`.
pub fn child_at(gui: &GuiState, hwnd: u32, sx: i32, sy: i32) -> u32 {
    let mut stack = Vec::new();
    stack_in(gui, hwnd, sx, sy, 0, &mut stack);
    stack.first().copied().unwrap_or(hwnd)
}

/// Ask the windows at the screen point which one has it. `asks`: the
/// thread asking (`WindowFromPoint`'s caller), when a window of another
/// one is not to be asked at all; None: the first window's own.
pub fn under_point(ctx: &ApiContext, memory: &mut dyn GuestMemory, x: i32, y: i32, asks: Option<u32>) -> Under {
    let tops = top_levels_at(&ctx.shared.borrow().gui, x, y);
    let mut asks = asks;
    for top in tops {
        let stack = {
            let shared = ctx.shared.borrow();
            match shared.gui.window(top) {
                // (Destroyed or hidden by a window asked before it.)
                None => continue,
                Some(w) if !w.visible => continue,
                Some(w) if w.disabled => return Under::Disabled(top),
                Some(_) => {}
            }
            let mut stack = Vec::new();
            stack_in(&shared.gui, top, x, y, 0, &mut stack);
            stack
        };
        for hwnd in stack {
            let Some(thread) = ctx.shared.borrow().gui.window(hwnd).map(|w| w.thread) else { continue };
            if thread != 0 && *asks.get_or_insert(thread) != thread {
                return Under::Foreign(hwnd);
            }
            let hit = send(ctx, memory, hwnd, WM_NCHITTEST, 0, make_long(x, y)) as i32;
            if hit != HTTRANSPARENT {
                return Under::Window(hwnd, hit);
            }
        }
    }
    Under::Nothing
}

/// `WindowFromPoint` among this process's windows.
pub fn window_from_point(ctx: &ApiContext, memory: &mut dyn GuestMemory, x: i32, y: i32) -> Option<u32> {
    let me = memory.current_thread();
    match under_point(ctx, memory, x, y, (me != 0).then_some(me)) {
        Under::Nothing => None,
        Under::Disabled(hwnd) | Under::Foreign(hwnd) | Under::Window(hwnd, _) => Some(hwnd),
    }
}

/// ChildWindowFromPointEx's CWP_SKIPINVISIBLE, CWP_SKIPDISABLED and
/// CWP_SKIPTRANSPARENT.
pub const CWP_SKIPINVISIBLE: u32 = 1;
pub const CWP_SKIPDISABLED: u32 = 2;
pub const CWP_SKIPTRANSPARENT: u32 = 4;

/// The children of `parent` at (x, y) of its client area, the topmost
/// first; None when the point is outside it (or there is no such window).
fn children_at<'a>(gui: &'a GuiState, parent: u32, x: i32, y: i32) -> Option<impl Iterator<Item = &'a GuestWindow>> {
    let (cw, ch) = client_size(gui.window(parent)?);
    if !Rect::new(0, 0, cw, ch).contains(x, y) {
        return None;
    }
    // (A mirrored parent's client x and its children's from its right
    // edge, #811.)
    Some(children(gui, parent).into_iter().rev().filter_map(|child| gui.window(child)).filter(move |w| Rect::sized(w.x, w.y, w.width, w.height).contains(x, y) && in_window_region(w, x - w.x, y - w.y)))
}

/// ChildWindowFromPointEx(parent, (x, y) in its client area, flags): the
/// child of `parent` (its own children only) at the point, the first in
/// Z order the flags do not skip; `parent` when none is there; 0 when the
/// point is outside its client area.
pub fn child_window_from_point(gui: &GuiState, parent: u32, x: i32, y: i32, flags: u32) -> u32 {
    let Some(mut at) = children_at(gui, parent, x, y) else { return 0 };
    at.find(|w| {
        !((flags & CWP_SKIPINVISIBLE != 0 && !w.visible)
            || (flags & CWP_SKIPDISABLED != 0 && w.disabled)
            || (flags & CWP_SKIPTRANSPARENT != 0 && w.ex_style & crate::win32::see_through::WS_EX_TRANSPARENT != 0))
    })
    .map_or(parent, |w| w.hwnd)
}

/// RealChildWindowFromPoint(parent, (x, y) in its client area): the first
/// visible child there that is no group box, else the group box, else
/// `parent`. (Notepad++ asks it whether the pointer is on its rebar for a
/// toolbar tip's text, #729.)
pub fn real_child_window_from_point(gui: &GuiState, parent: u32, x: i32, y: i32) -> u32 {
    let Some(at) = children_at(gui, parent, x, y) else { return 0 };
    let mut group = None;
    for w in at.filter(|w| w.visible) {
        if !is_group_box(w) {
            return w.hwnd;
        }
        group.get_or_insert(w.hwnd);
    }
    group.unwrap_or(parent)
}

/// A BUTTON of the style BS_GROUPBOX.
fn is_group_box(window: &GuestWindow) -> bool {
    window.class.eq_ignore_ascii_case("Button") && window.style & 0xF == 7
}
