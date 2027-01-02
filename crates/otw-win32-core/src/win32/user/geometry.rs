//! The frame, the non-client area, window and client geometry and hit-testing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Geometry ──────────────────────────────────────────────────────────────

pub fn has_menu_bar(window: &GuestWindow) -> bool {
    window.menu != 0 && window.style & WS_CHILD == 0
}

/// Frame width for a style with Windows' own frame sizes, as before any
/// SPI_SETNONCLIENTMETRICS (`FrameMetrics::frame_width`; a window's own
/// is `window.metrics.frame_width`).
pub fn frame_width(style: u32, ex_style: u32) -> i32 {
    FrameMetrics::default().frame_width(style, ex_style)
}

/// Whether a style's frame is the wide one Windows' DWM draws: a caption
/// or a sizing frame (7 or 8, one pixel of it shown).
pub fn wide_frame(style: u32) -> bool {
    style & WS_CAPTION == WS_CAPTION || style & WS_THICKFRAME != 0
}

/// The edges inside the frame: WS_EX_CLIENTEDGE's 2 and
/// WS_EX_STATICEDGE's 1 (3 with both); a wide frame takes in a static
/// edge (a WS_OVERLAPPEDWINDOW with it has its client area at 8,31).
pub fn edge_width(style: u32, ex_style: u32) -> i32 {
    let client = if ex_style & WS_EX_CLIENTEDGE != 0 { 2 } else { 0 };
    let fixed = ex_style & WS_EX_STATICEDGE != 0 && !wide_frame(style);
    client + fixed as i32
}

/// The part of a window that shows on the screen, in window coordinates
/// (#896): a top-level window with a wide frame (`wide_frame`) shows its
/// frame's top and, at the left, right and bottom, the one pixel next to
/// the client area's edge (DWMWA_EXTENDED_FRAME_BOUNDS: 7 0 193 93 of a
/// WS_OVERLAPPEDWINDOW 200 x 100, 6 0 194 94 of a WS_POPUP |
/// WS_THICKFRAME, 9 0 191 91 with WS_EX_CLIENTEDGE); the rest of the
/// frame is an invisible sizing border, the desktop or the windows behind
/// showing there. Maximized, none of its frame shows (0 0 1024 720 of a
/// window at -8 -8 1032 728: the work area). A child and any other frame
/// show all of the window. A window that drew its own frame
/// (WM_NCCALCSIZE) shows to a pixel outside its client area where that
/// is in the frame.
pub fn shown_bounds(window: &GuestWindow) -> Rect {
    if window.minimized {
        return Rect::sized(0, 0, window.width, window.height);
    }
    frame_bounds(window)
}

/// [`shown_bounds`] of a window as if it were not minimized.
fn frame_bounds(window: &GuestWindow) -> Rect {
    let whole = Rect::sized(0, 0, window.width, window.height);
    if window.style & WS_CHILD != 0 || !wide_frame(window.style) {
        return whole;
    }
    // (A client edge is in the frame's hidden part; a static edge shows,
    // inside the pixel that shows of the frame: 6 0 194 94 of a
    // WS_OVERLAPPEDWINDOW with WS_EX_STATICEDGE, whose client area is
    // still at 8,31.)
    let static_edge = window.ex_style & (WS_EX_STATICEDGE | WS_EX_CLIENTEDGE) == WS_EX_STATICEDGE;
    let frame = window.metrics.frame_width(window.style, window.ex_style) + edge_width(window.style, window.ex_style) - static_edge as i32;
    let (left, top, right, bottom) = match window.nc_override {
        Some((l, t, r, b)) => (l.min(frame), t.min(frame), r.min(frame), b.min(frame)),
        None => (frame, frame, frame, frame),
    };
    if window.maximized {
        return Rect::new(left, top, window.width - right, window.height - bottom).intersect(&whole);
    }
    let hidden = |inset: i32| (inset - 1).max(0);
    Rect::new(hidden(left), 0, window.width - hidden(right), window.height - hidden(bottom)).intersect(&whole)
}

/// What DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS) answers for a
/// top-level window, in screen coordinates (#2074; windows-oracle
/// `wda2042.c`, Windows Server 2025, x86 and x64 alike): the part of it
/// that shows ([`shown_bounds`]), whether it is shown, hidden or
/// minimized; a window too short for its frame and caption (a minimized
/// one, 160 x 28) shows down to its bottom, one shorter than its frame
/// (a WS_POPUP | WS_THICKFRAME one) to a pixel under its client area.
/// Maximized, it is cut to the screen (a window that took its frame into
/// its client area: 0,0-1024,728 of -8,-8-1032,728).
pub fn extended_frame_bounds(gui: &GuiState, window: &GuestWindow) -> Rect {
    let mut bounds = frame_bounds(window);
    if window.style & WS_CHILD == 0 && wide_frame(window.style) && !window.maximized {
        let (_, top, _, bottom) = nc_insets(window);
        let client_bottom = (window.height - bottom).max(top.min(window.height));
        bounds.bottom = bounds.bottom.max((client_bottom + 1).min(window.height));
    }
    let (x, y) = window_screen_origin(gui, window.hwnd);
    let bounds = bounds.offset(x, y);
    if window.maximized {
        return bounds.intersect(&Rect::new(0, 0, gui.screen.0, gui.screen.1));
    }
    bounds
}

/// Non-client insets (left, top, right, bottom) of a window.
pub fn nc_insets(window: &GuestWindow) -> (i32, i32, i32, i32) {
    if let Some(insets) = window.nc_override {
        return insets;
    }
    // (And what a child took inside it, `ncinside`.)
    let ((l, t, r, b), own) = (standard_insets(window), window.nc_inside);
    (l + own.0, t + own.1, r + own.2, b + own.3)
}

/// The standard frame's insets of a window: its styles', and the rows of
/// its menu bar beyond the first, 19 each (#897: a bar of three rows
/// under a caption that ends at 31 puts the client area at 89; Windows
/// Server 2022 and 2025, run 50468784227). AdjustWindowRectEx knows of
/// one row only, there as here.
pub fn standard_insets(window: &GuestWindow) -> (i32, i32, i32, i32) {
    window_fit(window).insets
}

/// What of a window's standard frame its size leaves room for
/// (`nc_fit`).
pub fn window_fit(window: &GuestWindow) -> NcFit {
    let rows = if has_menu_bar(window) { window.menu_rows * window.metrics.menu_row() } else { 0 };
    let mut fit = nc_fit(&window.metrics, scroll_style(window), window.ex_style, has_menu_bar(window), rows, window.width, window.height);
    // A control's own part inside (a toolbar's divider, #1027).
    fit.insets.1 += window.nc_extra_top;
    fit
}

/// A window's frame as DefWindowProc's WM_NCCALCSIZE fits it to a window
/// `width` x `height` (#1018): the insets, and whether the client edge
/// and the scroll bars are there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NcFit {
    pub insets: (i32, i32, i32, i32),
    pub client_edge: bool,
    pub vscroll: bool,
    pub hscroll: bool,
}

/// The standard frame of a window `width` x `height` (`style` as far as
/// its own scroll bars go, `extra_rows` its menu bar's rows beyond the
/// first). Windows Server 2025 and 2022 (#1018;
/// `scripts/windows-oracle/nc1018.c`, runs 50516106991 and 50516485587,
/// kept as `testdata/nc1018-windows.txt`): the frame, caption, menu bar
/// and a static edge are always taken, the client area then empty (and
/// at their inside corner) when they do not fit; the client edge only
/// when the rest is 4 x 4 or more, and else not at all (a
/// WS_EX_CLIENTEDGE window 2 or 3 wide is all client area); the vertical
/// scroll bar only when the rest is at least 17 wide, the horizontal one
/// only when it is more than 17 high, both judged before either is taken
/// and neither when the frame leaves nothing (a WS_EX_CLIENTEDGE |
/// WS_VSCROLL window 100 x 4 has its bar, 79 x 0 left).
pub fn nc_fit(metrics: &FrameMetrics, style: u32, ex_style: u32, menu: bool, extra_rows: i32, width: i32, height: i32) -> NcFit {
    let frame = metrics.frame_width(style, ex_style);
    let bar = metrics.scroll_width();
    let mut insets = (frame, frame, frame, frame);
    if style & WS_CAPTION == WS_CAPTION {
        insets.1 += metrics.caption_for(ex_style);
    }
    if menu {
        insets.1 += metrics.menu() + extra_rows;
    }
    let client_edge_style = ex_style & WS_EX_CLIENTEDGE != 0;
    // (A static edge beside a client edge too, 3 in all, but not inside
    // a wide frame, which takes it in: `edge_width`, #896.)
    if ex_style & WS_EX_STATICEDGE != 0 && !wide_frame(style) {
        insets = (insets.0 + 1, insets.1 + 1, insets.2 + 1, insets.3 + 1);
    }
    let rest = |insets: (i32, i32, i32, i32)| ((width - insets.0 - insets.2).max(0), (height - insets.1 - insets.3).max(0));
    let (framed_w, framed_h) = rest(insets);
    let client_edge = client_edge_style && framed_w >= 4 && framed_h >= 4;
    if client_edge {
        insets = (insets.0 + 2, insets.1 + 2, insets.2 + 2, insets.3 + 2);
    }
    let (w, h) = rest(insets);
    let vscroll = style & WS_VSCROLL != 0 && w >= bar && framed_h > 0;
    let hscroll = style & WS_HSCROLL != 0 && h > bar && framed_w > 0;
    if vscroll {
        // (At the left of a mirrored window, #811, or one with
        // WS_EX_LEFTSCROLLBAR, #1038.)
        if rtl::scroll_bar_left(ex_style) {
            insets.0 += bar;
        } else {
            insets.2 += bar;
        }
    }
    if hscroll {
        insets.3 += bar;
    }
    NcFit { insets, client_edge, vscroll, hscroll }
}

/// The scroll bar styles of `style` a window has room for (`nc_fit`); a
/// window that chose its own frame keeps them all.
pub fn fitted_bars(window: &GuestWindow, style: u32) -> u32 {
    if window.nc_override.is_some() {
        return style;
    }
    let fit = window_fit(window);
    let mut style = style;
    if !fit.vscroll {
        style &= !WS_VSCROLL;
    }
    if !fit.hscroll {
        style &= !WS_HSCROLL;
    }
    style
}

/// Ask a 64-bit program's top-level window for its client area
/// (WM_NCCALCSIZE with the window rectangle, on the screen): a program may
/// claim the caption for itself, or, maximized, answer the monitor's work
/// area (Audacity, #3020). The standard frame is what DefWindowProc gives.
/// (A child, a 32-bit program's too: `ncinside`.)
pub fn calc_nc_size(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if !ctx.shared.borrow().x64 {
        return;
    }
    let Some((x, y, width, height, style)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.x, w.y, w.width, w.height, w.style)) else {
        return;
    };
    if style & WS_CHILD != 0 {
        return;
    }
    // NCCALCSIZE_PARAMS: three RECTs and a WINDOWPOS pointer, then the
    // WINDOWPOS (hwnd, insert after, x, y, cx, cy, flags).
    let params = scratch(ctx, 128);
    let pos = params + 56;
    let mut bytes = Vec::new();
    for _ in 0..3 {
        for value in [x, y, x + width, y + height] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&(pos as u64).to_le_bytes());
    bytes.extend_from_slice(&(hwnd as u64).to_le_bytes());
    bytes.extend_from_slice(&0u64.to_le_bytes());
    for value in [x, y, width, height, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.resize(128, 0);
    let _ = memory.write_bytes(params, &bytes);
    send(ctx, memory, hwnd, WM_NCCALCSIZE, 1, params);
    let rect: Vec<i32> = memory
        .read_bytes(params, 16)
        .unwrap_or_default()
        .chunks_exact(4)
        .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    free_scratch(ctx, params);
    if rect.len() != 4 {
        return;
    }
    let insets = (rect[0] - x, rect[1] - y, x + width - rect[2], y + height - rect[3]);
    let mut shared = ctx.shared.borrow_mut();
    if let Some(window) = shared.gui.window_mut(hwnd) {
        let standard = standard_insets(window);
        let chosen = (insets != standard).then_some(insets);
        if window.nc_override != chosen {
            window.nc_override = chosen;
            window.nc_dirty = true;
        }
    }
}

/// A window's style as far as its own scroll bars go: a combo box passes
/// WS_VSCROLL/WS_HSCROLL on to its drop-down list and shows none itself.
pub fn scroll_style(window: &GuestWindow) -> u32 {
    if crate::win32::edit_fonts::is_combo_window(window) {
        window.style & !(WS_VSCROLL | WS_HSCROLL)
    } else {
        window.style
    }
}

/// AdjustWindowRectEx's insets with Windows' own frame sizes, as before
/// any SPI_SETNONCLIENTMETRICS (`FrameMetrics::nc_insets_for`, the
/// session's: `frame_metrics`).
pub fn nc_insets_for(style: u32, ex_style: u32, menu: bool) -> (i32, i32, i32, i32) {
    FrameMetrics::default().nc_insets_for(style, ex_style, menu)
}

/// Client rectangle size of a window, clamped at `0` for internal surfaces,
/// hit-testing, clipping and scroll bars (for `GetClientRect` and `WM_SIZE`,
/// see [`client_extent`]).
pub fn client_size(window: &GuestWindow) -> (i32, i32) {
    let (l, t, r, b) = nc_insets(window);
    (
        (window.width - l - r).max(0),
        (window.height - t - b).max(0),
    )
}

/// Signed client rectangle extent (`GetClientRect`'s `right`, `bottom` and
/// `WM_SIZE`'s `LOWORD`, `HIWORD`), as Windows keeps it (#2951;
/// `scripts/windows-oracle/riched2951.c`, run 53254828633): `DefWindowProc`'s
/// standard frame never goes below `0`, while a window's own `WM_NCCALCSIZE`
/// (`nc_override`, `nc_inside`) may inset past `0` (`6 x -4` for wxMaxima's
/// `10 x 0` `RICHEDIT50W` under wxWidgets's `InflateRect(rect, -2, -2)`).
pub fn client_extent(window: &GuestWindow) -> (i32, i32) {
    if let Some((l, t, r, b)) = window.nc_override {
        return (window.width - l - r, window.height - t - b);
    }
    let (sl, st, sr, sb) = standard_insets(window);
    let (sw, sh) = ((window.width - sl - sr).max(0), (window.height - st - sb).max(0));
    let (ol, ot, or, ob) = window.nc_inside;
    (sw - ol - or, sh - ot - ob)
}

/// Position of a window's top-left corner inside its top-level window, and
/// that top-level window's handle.
pub fn origin_in_top(gui: &GuiState, hwnd: u32) -> Option<(u32, i32, i32)> {
    let window = gui.window(hwnd)?;
    if window.parent == 0 || window.style & WS_CHILD == 0 {
        return Some((hwnd, 0, 0));
    }
    let parent = gui.window(window.parent)?;
    let (top, px, py) = origin_in_top(gui, window.parent)?;
    let (l, t, _, _) = nc_insets(parent);
    // (In a mirrored parent x is measured from its right edge, #811.)
    Some((top, px + l + rtl::child_left(parent, window), py + t + window.y))
}

/// Screen position of a window's top-left corner.
pub fn window_screen_origin(gui: &GuiState, hwnd: u32) -> (i32, i32) {
    match origin_in_top(gui, hwnd) {
        Some((top, x, y)) => {
            let top = gui.window(top);
            (
                top.map(|w| w.x).unwrap_or(0) + x,
                top.map(|w| w.y).unwrap_or(0) + y,
            )
        }
        None => (0, 0),
    }
}

/// Where a window's client area starts as WM_MOVE says it: in its
/// parent's client area (the screen for a top-level window), in device
/// (left to right) units.
pub fn client_move_point(gui: &GuiState, hwnd: u32) -> Option<(i32, i32)> {
    let window = gui.window(hwnd)?;
    let (l, t, _, _) = nc_insets(window);
    Some((rtl::device_left(gui, window) + l, window.y + t))
}

/// Screen position of a window's client origin.
pub fn client_screen_origin(gui: &GuiState, hwnd: u32) -> (i32, i32) {
    if hwnd == 0 || hwnd == DESKTOP_HWND {
        return (0, 0);
    }
    let (x, y) = window_screen_origin(gui, hwnd);
    let (l, t, _, _) = gui.window(hwnd).map(nc_insets).unwrap_or((0, 0, 0, 0));
    (x + l, y + t)
}

/// Where the top-level window `hwnd` is in (or is) has its corner and its
/// client area's corner on the screen: what a file dialog it owns comes
/// up by (#2464). A minimised one's are both -32000, as Windows says of
/// it (None: no window).
pub fn top_corners(gui: &GuiState, hwnd: u32) -> Option<((i32, i32), (i32, i32))> {
    let top = gui.top_level_for(hwnd).unwrap_or(hwnd);
    let window = gui.window(top)?;
    if window.minimized {
        return Some(((-32000, -32000), (-32000, -32000)));
    }
    Some((window_screen_origin(gui, top), client_screen_origin(gui, top)))
}

pub fn window_screen_rect(gui: &GuiState, hwnd: u32) -> Rect {
    if hwnd == DESKTOP_HWND || hwnd == 0 {
        return Rect::new(0, 0, gui.screen.0, gui.screen.1);
    }
    let (x, y) = window_screen_origin(gui, hwnd);
    let (w, h) = gui
        .window(hwnd)
        .map(|w| (w.width, w.height))
        .unwrap_or((0, 0));
    Rect::sized(x, y, w, h)
}

/// A window and all its ancestors are visible and drawn: none of them a
/// minimized top-level window (IsWindowVisible's answer is
/// [`is_window_visible`]'s).
pub fn is_visible_chain(gui: &GuiState, hwnd: u32) -> bool {
    let mut current = hwnd;
    for _ in 0..32 {
        let Some(window) = gui.window(current) else {
            return false;
        };
        // (An MDI child minimized is an icon in its MDICLIENT, #1057.)
        if !window.visible || (window.minimized && window.ex_style & super::mdi::WS_EX_MDICHILD == 0) {
            return false;
        }
        if window.parent == 0 || window.style & WS_CHILD == 0 {
            return true;
        }
        current = window.parent;
    }
    false
}

/// IsWindowVisible: a window and all its ancestors have WS_VISIBLE. A
/// minimized window keeps it, and so do its children (#1855: Windows
/// Server 2025 and 2022, `minmax1855.c`, run 51544999553:
/// `visible=1` and `child-visible=1` after each minimizing command);
/// [`is_visible_chain`] is whether it is drawn, which a minimized
/// top-level window is not.
pub fn is_window_visible(gui: &GuiState, hwnd: u32) -> bool {
    let mut current = hwnd;
    for _ in 0..32 {
        let Some(window) = gui.window(current) else {
            return false;
        };
        // (The style's bit, which WM_SETREDRAW FALSE takes from a window
        // that stays on the screen: #2303.)
        if !style_visible(window) {
            return false;
        }
        if window.parent == 0 || window.style & WS_CHILD == 0 {
            return true;
        }
        current = window.parent;
    }
    false
}

/// Children of `parent` in z-order from bottom to top.
pub fn children(gui: &GuiState, parent: u32) -> Vec<u32> {
    gui.windows
        .iter()
        .filter(|w| w.parent == parent && w.style & WS_CHILD != 0)
        .map(|w| w.hwnd)
        .collect()
}

/// The children the window walks find (GetTopWindow, GetWindow,
/// EnumChildWindows): one still in its WM_NCCREATE is not among them,
/// though GetParent and IsChild know it (#2797). Bottom to top, as
/// `children`.
pub(super) fn linked_children(gui: &GuiState, parent: u32) -> Vec<u32> {
    children(gui, parent).into_iter().filter(|&hwnd| gui.window(hwnd).is_some_and(|w| !w.unlinked)).collect()
}

/// The width of a DC on `hwnd`: its client area's, or with `client`
/// false its whole window's. A mirrored DC (WS_EX_LAYOUTRTL) is mirrored
/// in it.
pub fn dc_width(gui: &GuiState, hwnd: u32, client: bool) -> Option<i32> {
    let window = gui.window(hwnd)?;
    if !client {
        return Some(window.width);
    }
    let (l, _, r, _) = nc_insets(window);
    Some((window.width - l - r).max(0))
}

/// Geometry of a DC on `hwnd`: top-level window, device origin inside its
/// surface and the visible clip region in surface coordinates.
pub fn dc_geometry(gui: &GuiState, hwnd: u32, client: bool) -> Option<(u32, i32, i32, Region)> {
    let window = gui.window(hwnd)?;
    let (top, wx, wy) = origin_in_top(gui, hwnd)?;
    let (l, t, r, b) = nc_insets(window);
    let area = if client {
        Rect::new(
            wx + l,
            wy + t,
            wx + window.width - r,
            wy + window.height - b,
        )
    } else {
        Rect::sized(wx, wy, window.width, window.height)
    };
    let (ox, oy) = (area.left, area.top);
    if !is_visible_chain(gui, hwnd) {
        return Some((top, ox, oy, Region::empty()));
    }
    let mut clip = Region::from_rect(area);
    // A window region (SetWindowRgn) clips the window's drawing, and its
    // children's.
    let shaped = |clip: Region, window: &GuestWindow, x: i32, y: i32| match &window.region {
        Some(region) => {
            let mut region = region.clone();
            region.offset(x, y);
            clip.intersect(&region)
        }
        None => clip,
    };
    clip = shaped(clip, window, wx, wy);
    // Clip to every ancestor's client area.
    let mut current = window;
    while current.parent != 0 && current.style & WS_CHILD != 0 {
        let Some(parent) = gui.window(current.parent) else {
            break;
        };
        let (_, px, py) = origin_in_top(gui, parent.hwnd)?;
        let (pl, pt, pr, pb) = nc_insets(parent);
        clip = clip.intersect_rect(&Rect::new(
            px + pl,
            py + pt,
            px + parent.width - pr,
            py + parent.height - pb,
        ));
        clip = shaped(clip, parent, px, py);
        // Ancestors with WS_CLIPSIBLINGS also hide siblings above them
        // (as Windows' visible region of a child is inside its parent's):
        // a file dialog's template, below its standard controls, does not
        // paint over them with its own controls (#740).
        if parent.style & WS_CHILD != 0 && parent.style & WS_CLIPSIBLINGS != 0 {
            clip = without_siblings_above(gui, parent, clip)?;
        }
        current = parent;
    }
    if client && window.style & WS_CLIPCHILDREN != 0 {
        for child in children(gui, hwnd) {
            let Some(child_window) = gui.window(child) else {
                continue;
            };
            if !covers(child_window) {
                continue;
            }
            let (_, cx, cy) = origin_in_top(gui, child)?;
            clip = clip.subtract_rect(&Rect::sized(
                cx,
                cy,
                child_window.width,
                child_window.height,
            ));
        }
    }
    if window.style & WS_CHILD != 0 && window.style & WS_CLIPSIBLINGS != 0 {
        clip = without_siblings_above(gui, window, clip)?;
    }
    Some((top, ox, oy, clip))
}

/// Whether `window` takes its place out of the visible region of its
/// parent (WS_CLIPCHILDREN) and of the siblings below it
/// (WS_CLIPSIBLINGS): a visible one does, a WS_EX_TRANSPARENT one does
/// not (`clip2801-windows.txt`). Chromium lays such a child over its whole
/// WS_CLIPCHILDREN window, whose DC its GPU process draws the page with
/// (#2801).
fn covers(window: &GuestWindow) -> bool {
    window.visible && window.ex_style & crate::win32::see_through::WS_EX_TRANSPARENT == 0
}

/// `clip` less the visible siblings above `window` (WS_CLIPSIBLINGS).
fn without_siblings_above(gui: &GuiState, window: &GuestWindow, mut clip: Region) -> Option<Region> {
    let siblings = children(gui, window.parent);
    let position = siblings.iter().position(|s| *s == window.hwnd).unwrap_or(0);
    for sibling in &siblings[position + 1..] {
        let Some(sibling_window) = gui.window(*sibling) else {
            continue;
        };
        if !covers(sibling_window) {
            continue;
        }
        let (_, sx, sy) = origin_in_top(gui, *sibling)?;
        clip = clip.subtract_rect(&Rect::sized(sx, sy, sibling_window.width, sibling_window.height));
    }
    Some(clip)
}

/// The windows a program shows on the taskbar, in its order: visible
/// top-level windows with a title (minimized ones too), by Windows' rule:
/// not owned by another window and not a tool window, unless
/// WS_EX_APPWINDOW asks for a button. A process with no such window has
/// none (the waiting half of an installer that re-ran itself elevated).
pub fn taskbar_windows(gui: &GuiState) -> impl Iterator<Item = &GuestWindow> {
    gui.windows.iter().filter(|w| {
        let own_button = w.ex_style & WS_EX_APPWINDOW != 0 || (w.owner == 0 && w.ex_style & WS_EX_TOOLWINDOW == 0);
        w.visible && w.parent == 0 && w.style & WS_CHILD == 0 && !w.title.is_empty() && own_button
    })
}

/// The user clicked a window's taskbar button: the program's own thread
/// brings it back if minimized and activates it, or its last active popup
/// (`fetch_message`; `shell_target` is what is then in front).
pub fn activate_from_taskbar(gui: &mut GuiState, hwnd: u32) {
    if gui.window(hwnd).is_some() {
        gui.pending_activate = Some(hwnd);
        gui.pending_restore = true;
        gui.arrived();
        gui.mark_dirty();
    }
}

/// A dialog of the shell's over the program closed: the window that was
/// in use is activated again, as Windows activates the window under a
/// closing one (#654). Only a window that is not minimized: Windows never
/// brings a minimized window back by activating it (#698). Whether it is
/// to be activated.
pub fn activate_again(gui: &mut GuiState, hwnd: u32) -> bool {
    if gui.window(hwnd).is_none_or(|w| w.minimized || !w.visible) {
        return false;
    }
    activate_plainly(gui, hwnd);
    gui.arrived();
    gui.mark_dirty();
    true
}

/// Topmost visible top-level window under a screen point (inside its
/// window region, if it has one; not where a layered window lets the
/// mouse through, #337).
pub fn top_level_at(gui: &GuiState, sx: i32, sy: i32) -> Option<u32> {
    tops_at(gui, sx, sy).next()
}

/// Every top-level window [`top_level_at`] would find there, the topmost
/// first.
pub fn top_levels_at(gui: &GuiState, sx: i32, sy: i32) -> Vec<u32> {
    tops_at(gui, sx, sy).collect()
}

fn tops_at(gui: &GuiState, sx: i32, sy: i32) -> impl Iterator<Item = u32> + '_ {
    gui.windows
        .iter()
        .rev()
        .filter(|w| (w.parent == 0 || w.style & WS_CHILD == 0) && w.visible && !w.minimized)
        .filter(move |w| Rect::sized(w.x, w.y, w.width, w.height).contains(sx, sy) && in_window_region(w, sx - w.x, sy - w.y) && !crate::win32::see_through::lets_mouse_through(w, sx - w.x, sy - w.y))
        .map(|w| w.hwnd)
}

/// Whether (x, y), relative to the window's top-left corner, is inside its
/// window region (`SetWindowRgn`): anywhere when it has none.
pub fn in_window_region(window: &GuestWindow, x: i32, y: i32) -> bool {
    window.region.as_ref().is_none_or(|region| region.contains(x, y))
}

/// Where a top-level window shows on the screen, `width` by `height`
/// (its surface's size) at its position, less what its window region
/// and its frame's invisible sizing border (`shown_bounds`, #896) leave
/// out: screen rectangles, banded as Windows keeps regions. The
/// compositor copies the window's surface only there, and the desktop
/// shows elsewhere.
pub fn shown_rects(window: &GuestWindow, width: i32, height: i32) -> Vec<Rect> {
    let mut rects = match shown_shape(window, width, height) {
        None => {
            let bounds = Rect::sized(0, 0, width, height);
            if bounds.is_empty() { Vec::new() } else { vec![bounds] }
        }
        Some(region) => region.banded(),
    };
    for rect in &mut rects {
        *rect = rect.offset(window.x, window.y);
    }
    rects
}

/// The part of a top-level window's surface (`width` by `height`) that
/// shows, in its coordinates: inside its window region (SetWindowRgn) and
/// its frame's shown bounds (`shown_bounds`). None: all of it.
pub fn shown_shape(window: &GuestWindow, width: i32, height: i32) -> Option<Region> {
    let bounds = Rect::sized(0, 0, width, height);
    let shown = shown_bounds(window);
    let framed = shown != Rect::sized(0, 0, window.width, window.height);
    match &window.region {
        None if !framed => None,
        None => Some(Region::from_rect(shown.intersect(&bounds))),
        Some(region) if !framed => Some(region.intersect_rect(&bounds)),
        Some(region) => Some(region.intersect_rect(&shown.intersect(&bounds))),
    }
}

/// Rectangles of the caption buttons in window coordinates:
/// (close, maximize, minimize). A mirrored window's are at its left, the
/// close button leftmost (#811).
pub fn caption_buttons(window: &GuestWindow) -> (Option<Rect>, Option<Rect>, Option<Rect>) {
    let (close, max, min) = caption_buttons_ltr(window);
    let flip = |rect: Option<Rect>| rect.map(|r| rtl::window_rect_flip(window, r));
    (flip(close), flip(max), flip(min))
}

/// [`caption_buttons`] as a window laid out left to right has them.
///
/// Where Windows' hit test finds them (#883, #896: WM_NCHITTEST of
/// windows-oracle runs 50393678413 and 50521084241), from the frame's
/// inner edge at the top, SM_CYSIZE high: the close button SM_CXSIZE - 1
/// wide (35) at the frame's right, then the maximize button and, 2
/// pixels apart, the minimize button, SM_CXSIZE - 3 (33) each; a tool
/// window's close button SM_CXSMSIZE - 1 (21).
pub(super) fn caption_buttons_ltr(window: &GuestWindow) -> (Option<Rect>, Option<Rect>, Option<Rect>) {
    if window.style & WS_CAPTION != WS_CAPTION || window.style & WS_SYSMENU == 0 {
        return (None, None, None);
    }
    let frame = window.metrics.frame_width(window.style, window.ex_style);
    let tool = window.ex_style & WS_EX_TOOLWINDOW != 0;
    let (bw, bh) = if tool { window.metrics.small_button() } else { window.metrics.caption_button };
    let top = frame;
    let close = Rect::new(window.width - frame - (bw - 1), top, window.width - frame, top + bh);
    if tool || window.style & (WS_MAXIMIZEBOX | WS_MINIMIZEBOX) == 0 {
        return (Some(close), None, None);
    }
    let max = Rect::new(close.left - (bw - 3), top, close.left, top + bh);
    let min = Rect::new(max.left - 2 - (bw - 3), top, max.left - 2, top + bh);
    (Some(close), Some(max), Some(min))
}

/// The help button (WS_EX_CONTEXTHELP) of a captioned window with a
/// system menu and neither box: beside the close button, SM_CXSIZE - 2
/// (34) wide (#896). A mirrored window's at its left.
pub fn help_button(window: &GuestWindow) -> Option<Rect> {
    if window.ex_style & (WS_EX_CONTEXTHELP | WS_EX_TOOLWINDOW) != WS_EX_CONTEXTHELP || window.style & (WS_MAXIMIZEBOX | WS_MINIMIZEBOX) != 0 {
        return None;
    }
    let (close, _, _) = caption_buttons_ltr(window);
    let close = close?;
    let help = Rect::new(close.left - (window.metrics.caption_button.0 - 2), close.top, close.left, close.bottom);
    Some(rtl::window_rect_flip(window, help))
}

/// Whether a window's caption shows its icon (the system menu's): a
/// captioned window with a system menu, not a tool window, and a dialog
/// frame's (WS_EX_DLGMODALFRAME) only when it was given an icon of its
/// own (#896: a dialog made from a DS_MODALFRAME template has none).
pub fn shows_caption_icon(window: &GuestWindow) -> bool {
    window.style & WS_CAPTION == WS_CAPTION
        && window.style & WS_SYSMENU != 0
        && window.ex_style & WS_EX_TOOLWINDOW == 0
        && (window.ex_style & WS_EX_DLGMODALFRAME == 0 || window.icon_small != 0 || window.icon_big != 0)
}

/// How far Windows' sizing corners reach (#896, run 50521084241): along
/// a captioned window's top 19 from the left and 18 from the right, along
/// its bottom 18 and 17; a tool window's top 15 and 14. A frame without
/// a caption's: the frame and SM_CYSIZE (29 of a frame of 7) each way.
const CORNER_TOP: (i32, i32) = (19, 18);
const CORNER_BOTTOM: (i32, i32) = (18, 17);
const TOOL_CORNER_TOP: (i32, i32) = (15, 14);

/// Default non-client hit test in window coordinates.
///
/// As Windows' DefWindowProc answers WM_NCHITTEST (#883, #896: every
/// pixel of 37 kinds of frame, windows-oracle run 50521084241, kept in
/// testdata/frame896-windows.txt): a captioned window's frame is 8 and
/// all of it sizes, the invisible part too; a caption's sizing band is
/// wider where nothing is in the caption (19 at the left, 18 at the
/// right) and a tool window's narrower (3); the caption of a window that
/// does not size takes its frame's top and sides, and the bottom of such
/// a frame is the client's but for its outer pixels; a maximized
/// window's caption takes its frame there too.
pub fn nc_hit_test(window: &GuestWindow, x: i32, y: i32) -> i32 {
    if x < 0 || y < 0 || x >= window.width || y >= window.height {
        return HTNOWHERE;
    }
    if let Some((l, t, r, b)) = window.nc_override {
        // The program drew its own frame: outside its client area is
        // border, or caption above it.
        if x >= l && y >= t && x < window.width - r && y < window.height - b {
            return HTCLIENT;
        }
        return if y < t && x >= l && x < window.width - r { HTCAPTION } else { HTBORDER };
    }
    let (w, h) = (window.width, window.height);
    let frame = window.metrics.frame_width(window.style, window.ex_style);
    let sized = window.style & WS_THICKFRAME != 0;
    let tool = window.ex_style & WS_EX_TOOLWINDOW != 0;
    let child = window.style & WS_CHILD != 0;
    if window.style & WS_CAPTION != WS_CAPTION {
        if sized {
            let corner = frame + window.metrics.caption_button.1;
            if let Some(hit) = crate::win32::cursor::frame_hit(Rect::sized(0, 0, w, h), x, y, frame, corner) {
                return hit;
            }
        }
        return inner_hit(window, x, y);
    }
    let bottom = frame + window.metrics.caption_for(window.ex_style);
    if y < bottom {
        return caption_hit(window, x, y, frame, sized && !window.maximized);
    }
    if sized {
        // The sides, and the bottom with its corners (a top-level
        // window's first row of it sizes sideways at its very ends).
        if y < h - frame {
            if x < frame {
                return HTLEFT;
            }
            if x >= w - frame {
                return HTRIGHT;
            }
            return inner_hit(window, x, y);
        }
        if y == h - frame && !child {
            if x <= frame {
                return HTLEFT;
            }
            if x >= w - frame {
                return HTRIGHT;
            }
        }
        return if x < CORNER_BOTTOM.0 {
            HTBOTTOMLEFT
        } else if x >= w - CORNER_BOTTOM.1 {
            HTBOTTOMRIGHT
        } else {
            HTBOTTOM
        };
    }
    // A frame that does not size: its outer pixels are border; the rest
    // of its bottom (and a tool window's sides) the client's.
    let (outer_left, outer_right) = (FIXED_FRAME, FIXED_FRAME - 1);
    if window.maximized {
        if y > h - frame && x >= frame && x < w - frame {
            return HTCLIENT;
        }
        if y >= h - frame || x < frame || x >= w - frame {
            return HTBORDER;
        }
        return inner_hit(window, x, y);
    }
    if y >= h - outer_right || x < outer_left || x >= w - outer_right {
        return HTBORDER;
    }
    let in_bands = x < frame || x >= w - frame;
    if y >= h - frame {
        return HTCLIENT;
    }
    if in_bands {
        // (A top-level tool window's first row under its caption is
        // border to its frame, as any other's.)
        return if tool && (child || y > bottom) { HTCLIENT } else { HTBORDER };
    }
    inner_hit(window, x, y)
}

/// [`nc_hit_test`] in a caption's rows (`frame` to the caption's bottom,
/// and the frame above it); `sizing`: its bands size the window.
fn caption_hit(window: &GuestWindow, x: i32, y: i32, frame: i32, sizing: bool) -> i32 {
    let w = window.width;
    let tool = window.ex_style & WS_EX_TOOLWINDOW != 0;
    let item = || {
        let (close, max, min) = caption_buttons(window);
        for (rect, hit) in [(close, HTCLOSE), (max, HTMAXBUTTON), (min, HTMINBUTTON), (help_button(window), HTHELP)] {
            if rect.is_some_and(|r| r.contains(x, y)) {
                return Some(hit);
            }
        }
        // The icon: SM_CXSMICON and 3 beside it, as high as the buttons
        // (at a mirrored window's right, #811).
        let near = if rtl::mirrored(window) { w - 1 - x } else { x };
        (shows_caption_icon(window) && near >= frame && near < frame + window.metrics.caption_icon_width() && y >= frame && y < frame + window.metrics.caption_button.1).then_some(HTSYSMENU)
    };
    if !sizing {
        return item().unwrap_or(HTCAPTION);
    }
    if tool {
        // A band of 3 round its caption, the corners rounded off at the
        // top, sizing corners to 17 down.
        if y < 3 {
            return if x < TOOL_CORNER_TOP.0 {
                HTTOPLEFT
            } else if x >= w - TOOL_CORNER_TOP.1 {
                HTTOPRIGHT
            } else {
                HTTOP
            };
        }
        let side = match y {
            3 => 5,
            4 => 4,
            _ => 3,
        };
        let corner = y < 17;
        if x < side {
            return if corner { HTTOPLEFT } else { HTLEFT };
        }
        if x >= w - side {
            return if corner { HTTOPRIGHT } else { HTRIGHT };
        }
        return if y < frame { HTCAPTION } else { item().unwrap_or(HTCAPTION) };
    }
    if y < frame {
        return if x < CORNER_TOP.0 {
            HTTOPLEFT
        } else if x >= w - CORNER_TOP.1 {
            HTTOPRIGHT
        } else {
            HTTOP
        };
    }
    // The frame's sides; then what is in the caption; then the wider
    // band where nothing is. The frame's first row inside is still top.
    let corner = y == frame;
    let (left, right) = if corner { (HTTOPLEFT, HTTOPRIGHT) } else { (HTLEFT, HTRIGHT) };
    if x < frame {
        return left;
    }
    if x >= w - frame {
        return right;
    }
    if let Some(hit) = item() {
        return hit;
    }
    if x < CORNER_TOP.0 {
        return left;
    }
    if x >= w - CORNER_TOP.1 {
        return right;
    }
    if corner {
        HTTOP
    } else {
        HTCAPTION
    }
}

/// [`nc_hit_test`] inside the frame: the menu bar, the scroll bars and
/// their corner, the client area, and the edges (border).
fn inner_hit(window: &GuestWindow, x: i32, y: i32) -> i32 {
    let metrics = &window.metrics;
    let frame = metrics.frame_width(window.style, window.ex_style);
    let mut top = frame;
    if window.style & WS_CAPTION == WS_CAPTION {
        top += metrics.caption_for(window.ex_style);
    }
    // (All its rows and the line under them, between the frames, where
    // there is no item too, #897.)
    if has_menu_bar(window) && y >= top && y < top + metrics.menu() + window.menu_rows * metrics.menu_row() && x >= frame && x < window.width - frame {
        return HTMENU;
    }
    let (l, t, r, b) = nc_insets(window);
    let (vertical, horizontal, corner) = rtl::scroll_bar_rects(window, scroll_style(window));
    if vertical.is_some_and(|rect| rect.contains(x, y)) {
        return HTVSCROLL;
    }
    if horizontal.is_some_and(|rect| rect.contains(x, y)) {
        return HTHSCROLL;
    }
    // (The box between the bars sizes a window that sizes, #896.)
    // (Else it is HTSIZE, which sizes nothing: Windows' answer there in
    // a child without a sizing frame, nc1038.c, #1038.)
    if corner.is_some_and(|rect| rect.contains(x, y)) {
        if window.style & WS_THICKFRAME != 0 && !window.maximized {
            return if rtl::scroll_bar_left(window.ex_style) { HTBOTTOMLEFT } else { HTBOTTOMRIGHT };
        }
        return HTSIZE;
    }
    if x >= l && y >= t && x < window.width - r && y < window.height - b {
        return HTCLIENT;
    }
    if window.nc_inside != (0, 0, 0, 0) {
        return ncinside::hit(window, x, y);
    }
    HTBORDER
}

/// GetSystemMetrics with Windows' own frame sizes, as before any
/// SPI_SETNONCLIENTMETRICS (`FrameMetrics::system_metric`; the session's:
/// `frame_metrics`).
pub fn system_metric(index: u32, sw: i32, sh: i32) -> i32 {
    FrameMetrics::default().system_metric(index, sw, sh)
}
