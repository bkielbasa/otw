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
//! the left. WS_EX_LEFTSCROLLBAR swaps the vertical bar's side, whatever
//! the shell's language: at the left of a window laid out left to right,
//! at the right of a mirrored one (#1038, `scroll_bar_left`).
//!
//! OTW keeps a child's `x` as the program gave it (logical) and window
//! rectangles, update regions and surfaces in device (left to right)
//! units: [`child_left`] turns one into the other.

use super::{client_screen_origin, client_size, make_long, nc_insets, GuestWindow, GuiState, Rect, DESKTOP_HWND, WS_CHILD, WS_HSCROLL, WS_VSCROLL};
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

/// WS_EX_LEFTSCROLLBAR.
pub const WS_EX_LEFTSCROLLBAR: u32 = 0x4000;

/// The vertical scroll bar is at the window's left (on the screen): a
/// mirrored window's, or one's with WS_EX_LEFTSCROLLBAR, but not both.
/// Windows Server 2022 and 2025 (#1038; `scripts/windows-oracle/
/// nc1038.c`, run 50546922838, kept as testdata/nc1038-windows.txt):
/// WS_EX_LEFTSCROLLBAR alone, with WS_EX_RIGHT, WS_EX_RTLREADING or
/// WS_EX_CLIENTEDGE, in a child or a top-level window, puts the bar, the
/// size box and the client area's start 17 further right of the window's
/// left edge (WM_NCCALCSIZE 17 0 200 103 for a child 200 x 120,
/// GetScrollBarInfo's bar 0 0 17 103); with WS_EX_LAYOUTRTL the bar is
/// at the right again (WM_NCCALCSIZE 0 0 183 103), as if neither were
/// given. Set or taken with SetWindowLong it moves at once.
pub fn scroll_bar_left(ex_style: u32) -> bool {
    (ex_style & WS_EX_LAYOUTRTL != 0) != (ex_style & WS_EX_LEFTSCROLLBAR != 0)
}

/// A window's standard scroll bars in window coordinates: the vertical
/// one (at the left of the client area where `scroll_bar_left`), the horizontal
/// one, and the size box where they meet.
pub fn scroll_bar_rects(window: &GuestWindow, style: u32) -> (Option<Rect>, Option<Rect>, Option<Rect>) {
    // (None where the window has no room for it, #1018.)
    let style = super::fitted_bars(window, style);
    let (l, t, r, b) = nc_insets(window);
    let (w, h) = (window.width, window.height);
    let left = scroll_bar_left(window.ex_style);
    let bar = window.metrics.scroll_width();
    let column = |top: i32, bottom: i32| if left { Rect::new(l - bar, top, l, bottom) } else { Rect::new(w - r, top, w - r + bar, bottom) };
    let vertical = (style & WS_VSCROLL != 0).then(|| column(t, h - b));
    let horizontal = (style & WS_HSCROLL != 0).then(|| Rect::new(l, h - b, w - r, h - b + bar));
    let corner = (style & WS_VSCROLL != 0 && style & WS_HSCROLL != 0).then(|| column(h - b, h - b + bar));
    (vertical, horizontal, corner)
}

/// The process's default layout (SetProcessDefaultLayout): LAYOUT_RTL
/// mirrors the windows made afterwards with no parent or owner.
#[derive(Debug, Default, Clone, Copy)]
pub struct ProcessLayout(pub u32);

/// SetProcessDefaultLayout(layout): Windows takes LAYOUT_RTL, 2 and 4
/// (GetProcessDefaultLayout gives them back) and refuses 8
/// (LAYOUT_BITMAPORIENTATIONPRESERVED) and anything above with
/// ERROR_INVALID_PARAMETER, the layout left as it was (#828: measured on
/// Windows Server 2022 and 2025, run 50310332519).
pub fn set_process_layout(current: &mut ProcessLayout, layout: u32) -> Result<(), u32> {
    if layout & !0x7 != 0 {
        return Err(87); // ERROR_INVALID_PARAMETER
    }
    current.0 = layout;
    Ok(())
}

/// How far along a horizontal scroll bar `[left, right)` the x of a
/// point is from the bar's start. A mirrored window's bar (`reversed`)
/// starts at its right: on Windows a click on the arrow at the screen's
/// right of a WS_EX_LAYOUTRTL window's horizontal bar is SB_LINELEFT,
/// on the one at its left SB_LINERIGHT, and its thumb at position 0 is
/// at the right (#821, run 50310332519 of the MIRROR guest; a ScrollBar
/// control in a mirrored window likewise, through its mirrored client
/// coordinates).
pub fn along_bar(reversed: bool, left: i32, right: i32, x: i32) -> i32 {
    if reversed {
        right - 1 - x
    } else {
        x - left
    }
}

/// The dialog class's name: its windows take no default layout.
const DIALOG_CLASS: &str = "#32770";

/// CreateWindowEx's extended style with the process's default layout: a
/// window made with no parent or owner is mirrored after
/// SetProcessDefaultLayout(LAYOUT_RTL). Not a dialog (a property sheet,
/// a message box): "dialog boxes and message boxes do not inherit
/// layout", and on Windows a dialog made with no owner while the default
/// is LAYOUT_RTL is not mirrored (#828, run 50310332519).
pub fn with_process_layout(ex_style: u32, parent_arg: u32, class: &str, layout: ProcessLayout) -> u32 {
    if parent_arg == 0 && layout.0 & LAYOUT_RTL != 0 && class != DIALOG_CLASS {
        ex_style | WS_EX_LAYOUTRTL
    } else {
        ex_style
    }
}

/// WS_EX_RIGHT | WS_EX_RTLREADING | WS_EX_LEFTSCROLLBAR.
const WS_EX_RTL_BITS: u32 = 0x7000;
const ES_CENTER: u32 = 0x1;
const ES_RIGHT: u32 = 0x2;

/// An edit control's style and extended style as Windows makes them of
/// the ones it is created with (WS_EX_LAYOUTRTL inherited or given): an
/// edit is never mirrored. It drops WS_EX_LAYOUTRTL and turns its
/// right-to-left styles round instead: WS_EX_RIGHT, WS_EX_RTLREADING and
/// WS_EX_LEFTSCROLLBAR toggled, and ES_RIGHT toggled (ES_CENTER kept).
/// So a plain edit in a mirrored window is a right-aligned,
/// right-to-left reading one whose client x runs left to right (its text
/// at the same pixels a mirrored one would have it). (#821, #828: on
/// Windows Server 2022 and 2025 the edits of a WS_EX_LAYOUTRTL window
/// have: a plain one ES_RIGHT and 0x7000 (0x7200 with
/// WS_EX_CLIENTEDGE); an ES_RIGHT one no ES_RIGHT and 0x7000; an
/// ES_CENTER one ES_CENTER and 0x7000; a WS_EX_RIGHT | WS_EX_RTLREADING
/// one ES_RIGHT and 0x4000; a WS_EX_LAYOUTRTL edit with no parent
/// ES_RIGHT and 0x7000. Runs 50310332519 and 50311576625.)
pub fn edit_styles(style: u32, ex_style: u32) -> (u32, u32) {
    if ex_style & WS_EX_LAYOUTRTL == 0 {
        return (style, ex_style);
    }
    let style = if style & ES_CENTER == 0 { style ^ ES_RIGHT } else { style };
    (style, (ex_style & !WS_EX_LAYOUTRTL) ^ WS_EX_RTL_BITS)
}

/// A window's left edge in its parent's client area in device (left to
/// right) units, as WM_WINDOWPOSCHANGED's WINDOWPOS and WM_MOVE say it:
/// a mirrored parent's child's is [`child_left`], not the x it was given
/// (#822: a child at x 10, 80 wide, of a 400 wide mirrored window gets
/// WINDOWPOS.x 310 on Windows, and WM_MOVE 311 with a border of 1; run
/// 50310332519). A top-level window's is its x.
pub fn device_left(gui: &GuiState, window: &GuestWindow) -> i32 {
    match gui.window(window.parent) {
        Some(parent) if window.style & WS_CHILD != 0 => child_left(parent, window),
        _ => window.x,
    }
}

/// The window is a child of a mirrored window: its device x changes when
/// its width does.
pub fn in_mirrored_parent(gui: &GuiState, window: &GuestWindow) -> bool {
    window.style & WS_CHILD != 0 && gui.window(window.parent).is_some_and(mirrored)
}

#[cfg(test)]
mod tests;
