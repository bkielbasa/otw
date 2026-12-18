//! Mirrored windows (#811): how the window manager lays out a
//! WS_EX_LAYOUTRTL window, as Windows does ("Window layout and mirroring"
//! in Microsoft's Window Features; MapWindowPoints' and
//! SetProcessDefaultLayout's pages).
//!
//! A mirrored window's client x grows to the left from its client area's
//! right edge. So a child's x is measured from its parent's client right
//! edge (a control at x = 10, 80 wide, covers the parent's last 90..10
//! pixels), and keeps its place there when the parent is resized; its
//! window rectangle (GetWindowRect) is where it really is on the screen.
//! MapWindowPoints, ClientToScreen and ScreenToClient mirror x for a
//! mirrored window (each x times -1 when exactly one of the two is
//! mirrored, and two points taken as a RECT have their x swapped so that
//! left stays left of right); so do mouse messages' client coordinates.
//! The non-client area is mirrored: the caption buttons at the left, the
//! icon (the window menu) at the right with the title right-aligned
//! beside it, the menu bar right to left and the vertical scroll bar at
//! the left. (WS_EX_LEFTSCROLLBAR is ignored, as on Windows whose shell
//! language is not a right-to-left one.)
//!
//! OTW keeps a child's `x` as the program gave it (logical) and window
//! rectangles, update regions and surfaces in device (left to right)
//! units: [`child_left`] turns one into the other.

use super::{client_screen_origin, client_size, make_long, nc_insets, GuestWindow, GuiState, Rect, DESKTOP_HWND, SCROLL_SIZE, WS_CHILD, WS_HSCROLL, WS_VSCROLL};
pub use crate::win32::gdi::mirror::{LAYOUT_RTL, WS_EX_LAYOUTRTL};

/// The window lays out right to left (WS_EX_LAYOUTRTL).
pub fn mirrored(window: &GuestWindow) -> bool {
    window.ex_style & WS_EX_LAYOUTRTL != 0
}

/// Where a child's left edge is in its parent's client area, in device
/// units: its x, or in a mirrored parent the client width less its x and
/// its width (x measured from the client area's right edge).
pub fn child_left(parent: &GuestWindow, child: &GuestWindow) -> i32 {
    if mirrored(parent) && child.style & WS_CHILD != 0 {
        client_size(parent).0 - child.x - child.width
    } else {
        child.x
    }
}

/// A rectangle in a mirrored window's client coordinates as device units
/// of its client area (and back: its own inverse): `[l, r)` covers
/// `[width - r, width - l)`. Unchanged for any other window.
pub fn client_rect_flip(window: &GuestWindow, rect: Rect) -> Rect {
    if !mirrored(window) {
        return rect;
    }
    let width = client_size(window).0;
    Rect::new(width - rect.right, rect.top, width - rect.left, rect.bottom)
}

/// A rectangle in window coordinates mirrored in the window's width when
/// the window is mirrored (the non-client area's parts).
pub fn window_rect_flip(window: &GuestWindow, rect: Rect) -> Rect {
    if !mirrored(window) {
        return rect;
    }
    Rect::new(window.width - rect.right, rect.top, window.width - rect.left, rect.bottom)
}

/// How a window's client coordinates lie on the screen: screen x is
/// `x + sign * client x`, screen y `y + client y`. A mirrored window's
/// origin is its client area's right edge and its sign -1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientMap {
    pub x: i32,
    pub y: i32,
    pub sign: i32,
}

impl ClientMap {
    pub fn to_screen(self, x: i32, y: i32) -> (i32, i32) {
        (self.x + self.sign * x, self.y + y)
    }

    pub fn to_client(self, sx: i32, sy: i32) -> (i32, i32) {
        (self.sign * (sx - self.x), sy - self.y)
    }
}

/// [`ClientMap`] of `hwnd` (the screen's for the desktop or no window).
pub fn client_map(gui: &GuiState, hwnd: u32) -> ClientMap {
    let (x, y) = client_screen_origin(gui, hwnd);
    match gui.window(hwnd) {
        Some(window) if hwnd != DESKTOP_HWND && mirrored(window) => ClientMap { x: x + client_size(window).0, y, sign: -1 },
        _ => ClientMap { x, y, sign: 1 },
    }
}

/// A screen point in `hwnd`'s client coordinates (ScreenToClient, a mouse
/// message's lParam).
pub fn screen_to_client(gui: &GuiState, hwnd: u32, sx: i32, sy: i32) -> (i32, i32) {
    client_map(gui, hwnd).to_client(sx, sy)
}

/// A point in `hwnd`'s client coordinates on the screen (ClientToScreen).
pub fn client_to_screen(gui: &GuiState, hwnd: u32, x: i32, y: i32) -> (i32, i32) {
    client_map(gui, hwnd).to_screen(x, y)
}

/// MapWindowPoints(from, to, points): each point from `from`'s client
/// coordinates to `to`'s. As Windows: `x' = sign * (x + dx)`, the sign -1
/// when exactly one of the two windows is mirrored, and then two points
/// are a RECT whose x are swapped (left stays left of right). The return
/// value: MAKELONG(dx, dy).
pub fn map_points(gui: &GuiState, from: u32, to: u32, points: &mut [(i32, i32)]) -> u32 {
    let (f, t) = (client_map(gui, from), client_map(gui, to));
    let sign = f.sign * t.sign;
    let (dx, dy) = (f.sign * (f.x - t.x), f.y - t.y);
    for point in points.iter_mut() {
        *point = (sign * (point.0 + dx), point.1 + dy);
    }
    if sign < 0 && points.len() == 2 {
        let left = points[0].0;
        points[0].0 = points[1].0;
        points[1].0 = left;
    }
    make_long(dx, dy)
}

/// The vertical scroll bar is at the window's left: a mirrored window's.
pub fn scroll_bar_left(ex_style: u32) -> bool {
    ex_style & WS_EX_LAYOUTRTL != 0
}

/// A window's standard scroll bars in window coordinates: the vertical
/// one (at the left of a mirrored window's client area), the horizontal
/// one, and the size box where they meet.
pub fn scroll_bar_rects(window: &GuestWindow, style: u32) -> (Option<Rect>, Option<Rect>, Option<Rect>) {
    let (l, t, r, b) = nc_insets(window);
    let (w, h) = (window.width, window.height);
    let left = scroll_bar_left(window.ex_style);
    let column = |top: i32, bottom: i32| if left { Rect::new(l - SCROLL_SIZE, top, l, bottom) } else { Rect::new(w - r, top, w - r + SCROLL_SIZE, bottom) };
    let vertical = (style & WS_VSCROLL != 0).then(|| column(t, h - b));
    let horizontal = (style & WS_HSCROLL != 0).then(|| Rect::new(l, h - b, w - r, h - b + SCROLL_SIZE));
    let corner = (style & WS_VSCROLL != 0 && style & WS_HSCROLL != 0).then(|| column(h - b, h - b + SCROLL_SIZE));
    (vertical, horizontal, corner)
}

/// The process's default layout (SetProcessDefaultLayout): LAYOUT_RTL
/// mirrors the windows made afterwards with no parent or owner.
#[derive(Debug, Default, Clone, Copy)]
pub struct ProcessLayout(pub u32);

/// SetProcessDefaultLayout(layout): 0 or LAYOUT_RTL; anything else is
/// ERROR_INVALID_PARAMETER.
pub fn set_process_layout(current: &mut ProcessLayout, layout: u32) -> Result<(), u32> {
    if layout & !LAYOUT_RTL != 0 {
        return Err(87); // ERROR_INVALID_PARAMETER
    }
    current.0 = layout;
    Ok(())
}

/// CreateWindowEx's extended style with the process's default layout: a
/// window made with no parent or owner is mirrored after
/// SetProcessDefaultLayout(LAYOUT_RTL).
pub fn with_process_layout(ex_style: u32, parent_arg: u32, layout: ProcessLayout) -> u32 {
    if parent_arg == 0 && layout.0 & LAYOUT_RTL != 0 {
        ex_style | WS_EX_LAYOUTRTL
    } else {
        ex_style
    }
}

#[cfg(test)]
mod tests;
