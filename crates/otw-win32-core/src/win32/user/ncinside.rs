//! A child's own part of its non-client area (#2804): WM_NCCALCSIZE to a
//! child of a program's procedure, when it is made and each time its size
//! or its frame changes, and what it takes there. As Windows Server 2025
//! and 2022 (`scripts/windows-oracle/heidi2804.c`, part `tree`, kept in
//! `testdata/heidi2804-tree-windows.txt`):
//!
//! * Being made (after WM_NCCREATE) it is asked with wParam FALSE and a
//!   RECT on the screen; placed with wParam TRUE and an NCCALCSIZE_PARAMS:
//!   the window in its parent's client area, as it was, and its client
//!   area then, the WINDOWPOS's flags with SWP_NOCLIENTSIZE and
//!   SWP_NOCLIENTMOVE. Moved alone it is not asked.
//! * What it leaves is its client area. The scroll bars go beside and
//!   below that, so a header it takes at the top is over the vertical bar
//!   too; WS_BORDER stays round the window, and the rest is the program's
//!   to draw in WM_NCPAINT (HTNOWHERE for DefWindowProc's WM_NCHITTEST).
//! * A SWP_FRAMECHANGED that moves or resizes the client area says so in
//!   WM_WINDOWPOSCHANGED (0x0637), and WM_MOVE and WM_SIZE follow.
//!
//! HeidiSQL's session list (a virtual tree view) keeps its header there:
//! its rows start below it in Windows, and in OTW, which never asked a
//! child, lay under it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::x64::{View, WINDOWPOS};

/// The placement a child is asked about.
#[derive(Clone, Copy)]
pub(super) struct Placed {
    pub after: u32,
    pub flags: u32,
    /// Where it was, in its parent's client area, and its insets there.
    pub old: Rect,
    pub insets: (i32, i32, i32, i32),
}

/// Whether `hwnd` is a child whose messages the program has: one of OTW's
/// own controls has the frame of its styles.
fn asked(ctx: &ApiContext, hwnd: u32) -> bool {
    let shared = ctx.shared.borrow();
    let Some(window) = shared.gui.window(hwnd) else { return false };
    window.style & WS_CHILD != 0 && window.wndproc != 0 && !ctx.procs.get(&window.wndproc).is_some_and(|name| name.starts_with("OTW_"))
}

/// `rect` less `insets`, its right and bottom not before its left and top.
fn inside(rect: Rect, insets: (i32, i32, i32, i32)) -> Rect {
    let (left, top) = (rect.left + insets.0, rect.top + insets.1);
    Rect::new(left, top, (rect.right - insets.2).max(left), (rect.bottom - insets.3).max(top))
}

/// Ask the child `hwnd` for its client area, `placed` where it was moved
/// or its frame changed (None: it is being made), and keep it.
pub(super) fn ask(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, placed: Option<Placed>) {
    if !asked(ctx, hwnd) {
        return;
    }
    let rect = {
        let shared = ctx.shared.borrow();
        let Some(w) = shared.gui.window(hwnd) else { return };
        let (x, y) = if placed.is_some() { (w.x, w.y) } else { window_screen_origin(&shared.gui, hwnd) };
        Rect::sized(x, y, w.width, w.height)
    };
    // NCCALCSIZE_PARAMS: three RECTs and a WINDOWPOS pointer, the
    // WINDOWPOS after it.
    let params = scratch(ctx, 128);
    if params == 0 {
        return;
    }
    let pos = params + 56;
    let _ = memory.write_bytes(params, &[0u8; 128]);
    let _ = crate::win32::gdi::write_rect(memory, params, rect);
    if let Some(placed) = placed {
        let _ = crate::win32::gdi::write_rect(memory, params + 16, placed.old);
        let _ = crate::win32::gdi::write_rect(memory, params + 32, inside(placed.old, placed.insets));
        // (The pointer's high half, a 64-bit program's, is 0.)
        let _ = memory.write_u32(params + 48, pos);
        let view = View::new(memory, &WINDOWPOS, pos);
        for (index, value) in [hwnd, placed.after, rect.left as u32, rect.top as u32, rect.width() as u32, rect.height() as u32, placed.flags].into_iter().enumerate() {
            view.set(memory, index, value);
        }
    }
    send(ctx, memory, hwnd, WM_NCCALCSIZE, u32::from(placed.is_some()), params);
    let left = crate::win32::gdi::read_rect(memory, params);
    free_scratch(ctx, params);
    let Some(client) = left else { return };
    keep(&mut ctx.shared.borrow_mut().gui, hwnd, (client.left - rect.left, client.top - rect.top, rect.right - client.right, rect.bottom - client.bottom));
}

/// `insets` are what the child left round its client area: inside the
/// standard frame its own part (`nc_inside`), with any of that frame taken
/// away the frame is the program's (`nc_override`).
fn keep(gui: &mut GuiState, hwnd: u32, insets: (i32, i32, i32, i32)) {
    let Some(window) = gui.window_mut(hwnd) else { return };
    let before = nc_insets(window);
    // (What DefWindowProc leaves of a window smaller than its frame, an
    // MDI child's icon, is empty, not less than that: it took nothing.)
    let standard = inside(Rect::sized(0, 0, window.width, window.height), standard_insets(window));
    let (l, t, r, b) = (standard.left, standard.top, window.width - standard.right, window.height - standard.bottom);
    let own = (insets.0 - l, insets.1 - t, insets.2 - r, insets.3 - b);
    let takes = own.0 >= 0 && own.1 >= 0 && own.2 >= 0 && own.3 >= 0;
    window.nc_inside = if takes { own } else { (0, 0, 0, 0) };
    window.nc_override = (!takes).then_some(insets);
    if nc_insets(window) != before {
        window.nc_dirty = true;
    }
}

/// DefWindowProc's WM_NCHITTEST at `x`, `y` of a child with a part of its
/// own, outside its client area and its scroll bars: HTBORDER on the
/// window's border and on a client edge as wide as the client area and the
/// bars, what is past a bar the bar's, the child's own part HTNOWHERE.
pub(super) fn hit(window: &GuestWindow, x: i32, y: i32) -> i32 {
    let frame = window.metrics.frame_width(window.style, window.ex_style);
    if !Rect::sized(0, 0, window.width, window.height).inflate(-frame, -frame).contains(x, y) {
        return HTBORDER;
    }
    let client = inside(Rect::sized(0, 0, window.width, window.height), nc_insets(window));
    let (vertical, horizontal, corner) = rtl::scroll_bar_rects(window, scroll_style(window));
    let mut within = client;
    for bar in [vertical, horizontal, corner].into_iter().flatten() {
        within = Rect::new(within.left.min(bar.left), within.top.min(bar.top), within.right.max(bar.right), within.bottom.max(bar.bottom));
    }
    let edge = edge_width(window.style, window.ex_style);
    if edge > 0 && within.inflate(edge, edge).contains(x, y) {
        return HTBORDER;
    }
    if vertical.is_some_and(|bar| (bar.top..bar.bottom).contains(&y) && (x >= bar.left) == (bar.left >= client.right)) {
        return HTVSCROLL;
    }
    if horizontal.is_some_and(|bar| (bar.left..bar.right).contains(&x) && y >= bar.top) {
        return HTHSCROLL;
    }
    HTNOWHERE
}

#[cfg(test)]
#[path = "ncinside_tests.rs"]
mod tests;
