//! TileWindows, CascadeWindows and ArrangeIconicWindows (#1558), and the
//! old TileChildWindows and CascadeChildWindows: for an MDICLIENT's
//! children (WM_MDITILE and WM_MDICASCADE are these, with no rectangle
//! and no list) and for top-level windows (the parent 0 or the desktop).
//!
//! What each does is Windows' (Server 2022 and 2025, windows-oracle run
//! 51291064131 of scripts/windows-oracle/mdi1057.c round d, kept as
//! testdata/mdi1057d-windows.txt and replayed by `arrange_tests`):
//!
//! - The windows: those of `lpKids` or, with none, the parent's in the
//!   z-order from the top; shown and not minimized (MDITILE_SKIPDISABLED:
//!   enabled). Of top-level windows also not WS_EX_TOPMOST, not
//!   WS_EX_TOOLWINDOW and with a caption (a WS_POPUP | WS_BORDER window is
//!   left); owned and disabled ones are arranged.
//! - The area: `lpRect`, else an MDICLIENT's client area above its icons
//!   (arranged first, a maximized child restored first) or the work area.
//! - Tiling places them in the list's order (`tile_rects`); cascading in
//!   the list's order backwards (with no list: from the bottom of the
//!   z-order), each 26 down and right of the one before and the size
//!   CW_USEDEFAULT gives an MDI child (`default_place`); MDITILE_ZORDER
//!   cascades from the bottom of the z-order whatever the list and brings
//!   each to the top in turn. SWP_NOACTIVATE | SWP_NOCOPYBITS |
//!   SWP_NOZORDER; a window without WS_THICKFRAME keeps its size
//!   (SWP_NOSIZE).
//! - A maximized top-level window counts but is restored to its own
//!   place, not placed.
//! - Each returns how many windows it arranged (the maximized one with
//!   them); ArrangeIconicWindows returns the number of minimized windows,
//!   and moves an MDICLIENT's (top-level ones stay where Windows hides
//!   them).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::mdi::*;
use super::*;

pub const MDITILE_ZORDER: u32 = 0x0004;
const SWP_NOSIZE: u32 = 0x1;
const SWP_NOZORDER: u32 = 0x4;
const SWP_NOACTIVATE: u32 = 0x10;
const SWP_FRAMECHANGED: u32 = 0x20;
const WS_EX_TOPMOST: u32 = 0x8;
const WS_EX_TOOLWINDOW: u32 = 0x80;

/// The windows to arrange and where.
struct Plan {
    windows: Vec<u32>,
    area: Rect,
    /// Top-level windows: the maximized ones are restored, not placed.
    top_level: bool,
}

fn style_of(ctx: &ApiContext, hwnd: u32) -> (u32, u32) {
    ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), |w| (w.style, w.ex_style))
}

/// Whether a window of an MDICLIENT's (`mdi`) or a top-level one is
/// arranged.
fn arrangeable(ctx: &ApiContext, hwnd: u32, how: u32, mdi: bool) -> bool {
    let shared = ctx.shared.borrow();
    let Some(w) = shared.gui.window(hwnd) else { return false };
    if !w.visible || w.minimized || (how & MDITILE_SKIPDISABLED != 0 && w.disabled) {
        return false;
    }
    mdi || (w.ex_style & (WS_EX_TOPMOST | WS_EX_TOOLWINDOW) == 0 && w.style & WS_CAPTION == WS_CAPTION)
}

/// The windows `parent` has (0 or the desktop: the top-level ones) from
/// the top of the z-order.
fn z_order_of(ctx: &ApiContext, parent: u32) -> Vec<u32> {
    if is_client(ctx, parent) {
        return z_order(ctx, parent);
    }
    let shared = ctx.shared.borrow();
    let top = parent == 0 || parent == DESKTOP_HWND;
    shared.gui.windows.iter().rev().filter(|w| if top { w.style & WS_CHILD == 0 } else { w.style & WS_CHILD != 0 && w.parent == parent }).map(|w| w.hwnd).collect()
}

/// What TileWindows and CascadeWindows arrange: `kids` (in their order)
/// or the parent's from the top; an MDICLIENT's maximized child restored
/// and its icons arranged first.
fn plan(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u32, how: u32, rect: Option<Rect>, kids: Option<Vec<u32>>) -> Plan {
    let mdi = is_client(ctx, parent);
    let mut area = None;
    if mdi {
        restore_maximized(ctx, memory, parent);
        let top = arrange_icons(ctx, memory, parent);
        area = Some(Rect::sized(0, 0, super::mdi::area(ctx, parent).0, top));
    }
    let listed = kids.unwrap_or_else(|| z_order_of(ctx, parent));
    let windows = listed.into_iter().filter(|&w| arrangeable(ctx, w, how, mdi)).collect();
    let area = rect.or(area).unwrap_or_else(|| {
        let shared = ctx.shared.borrow();
        if parent == 0 || parent == DESKTOP_HWND {
            work_area(&shared.gui)
        } else {
            let (w, h) = shared.gui.window(parent).map_or((0, 0), client_size);
            Rect::sized(0, 0, w, h)
        }
    });
    Plan { windows, area, top_level: !mdi && (parent == 0 || parent == DESKTOP_HWND) }
}

/// Place one window: moved only if it cannot be sized; a maximized
/// top-level one restored instead. With `zorder` (MDITILE_ZORDER) it is
/// brought to the top, else it keeps its place in the z-order.
fn place(ctx: &ApiContext, memory: &mut dyn GuestMemory, plan: &Plan, hwnd: u32, rect: Rect, zorder: bool) {
    let maximized = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.maximized);
    if plan.top_level && maximized {
        // (Windows: SWP_STATECHANGED | SWP_FRAMECHANGED | SWP_NOACTIVATE,
        // to the top of the z-order.)
        let normal = {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.window_mut(hwnd).and_then(|w| {
                w.maximized = false;
                w.style &= !WS_MAXIMIZE;
                super::show::restore_rect(w)
            })
        };
        if let Some(r) = normal {
            set_window_pos(ctx, memory, hwnd, 0, r.left, r.top, r.width(), r.height(), SWP_STATECHANGED | SWP_FRAMECHANGED | SWP_NOACTIVATE);
        }
        return;
    }
    let (style, _) = style_of(ctx, hwnd);
    let mut flags = ARRANGED;
    if zorder {
        flags &= !SWP_NOZORDER;
    }
    if style & WS_THICKFRAME == 0 {
        flags |= SWP_NOSIZE;
    }
    set_window_pos(ctx, memory, hwnd, 0, rect.left, rect.top, rect.width(), rect.height(), flags);
}

/// Arrange an MDICLIENT's children with its scroll bars hidden first and
/// no recalculation of them posted (#1555, mdi1557 round s); others as
/// they are.
fn without_bars(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u32, f: impl FnOnce(&mut dyn GuestMemory) -> u32) -> u32 {
    if !is_client(ctx, parent) {
        return f(memory);
    }
    super::mdi_scroll::quietly(ctx, parent, || {
        super::mdi_scroll::hide(ctx, memory, parent);
        f(memory)
    })
}

/// TileWindows: how many were tiled.
pub fn tile(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u32, how: u32, rect: Option<Rect>, kids: Option<Vec<u32>>) -> u32 {
    without_bars(ctx, memory, parent, |memory| tile_now(ctx, memory, parent, how, rect, kids))
}

fn tile_now(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u32, how: u32, rect: Option<Rect>, kids: Option<Vec<u32>>) -> u32 {
    let plan = plan(ctx, memory, parent, how, rect, kids);
    let a = plan.area;
    for (&w, r) in plan.windows.iter().zip(tile_rects(plan.windows.len(), how, a.width(), a.height())) {
        place(ctx, memory, &plan, w, Rect::sized(a.left + r.left, a.top + r.top, r.width(), r.height()), false);
    }
    plan.windows.len() as u32
}

/// CascadeWindows: how many were cascaded.
pub fn cascade(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u32, how: u32, rect: Option<Rect>, kids: Option<Vec<u32>>) -> u32 {
    without_bars(ctx, memory, parent, |memory| cascade_now(ctx, memory, parent, how, rect, kids))
}

fn cascade_now(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u32, how: u32, rect: Option<Rect>, kids: Option<Vec<u32>>) -> u32 {
    let zorder = how & MDITILE_ZORDER != 0;
    let mut plan = plan(ctx, memory, parent, how, rect, kids);
    if zorder {
        // (From the bottom of the z-order, whatever the list's order.)
        let order = z_order_of(ctx, parent);
        plan.windows.sort_by_key(|w| order.iter().position(|o| o == w).unwrap_or(usize::MAX));
    }
    plan.windows.reverse();
    let a = plan.area;
    for (n, &w) in plan.windows.clone().iter().enumerate() {
        let ((x, y), (cx, cy)) = default_place(n, (a.width(), a.height()));
        place(ctx, memory, &plan, w, Rect::sized(a.left + x, a.top + y, cx, cy), zorder);
    }
    plan.windows.len() as u32
}

/// ArrangeIconicWindows: the number of minimized windows of `parent`,
/// an MDICLIENT's arranged at its bottom.
pub fn arrange_iconic(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u32) -> u32 {
    let icons = z_order_of(ctx, parent).into_iter().filter(|&w| ctx.shared.borrow().gui.window(w).is_some_and(|w| w.visible && w.minimized)).count();
    if is_client(ctx, parent) {
        arrange_icons(ctx, memory, parent);
    }
    icons as u32
}

/// A RECT in guest memory (0: none).
fn read_rect(memory: &mut dyn GuestMemory, va: u64) -> Option<Rect> {
    if va == 0 {
        return None;
    }
    let mut v = [0i32; 4];
    for (i, slot) in v.iter_mut().enumerate() {
        *slot = crate::win32::GuestMemoryAt::read_u32_at(memory, va + 4 * i as u64)? as i32;
    }
    Some(Rect { left: v[0], top: v[1], right: v[2], bottom: v[3] })
}

/// An array of `count` window handles (pointer-sized) in guest memory.
fn read_kids(memory: &mut dyn GuestMemory, va: u64, count: u32) -> Option<Vec<u32>> {
    if va == 0 || count == 0 {
        return None;
    }
    let step = u64::from(memory.ptr_size());
    Some((0..u64::from(count.min(4096))).map(|i| crate::win32::GuestMemoryAt::read_u32_at(memory, va + step * i).unwrap_or(0)).collect())
}

/// user32's arranging functions: (name, the value returned), None if not one.
pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    Some(match name {
        "TileWindows" | "CascadeWindows" => {
            // (The rectangle and the list whole: a 64-bit program's may be
            // above 4 GiB, #2028; the windows in it are handles.)
            let whole = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
            let rect = read_rect(memory, whole(2));
            let kids = read_kids(memory, whole(4), args[3]);
            if name == "TileWindows" {
                tile(ctx, memory, args[0], args[1], rect, kids)
            } else {
                cascade(ctx, memory, args[0], args[1], rect, kids)
            }
        }
        "TileChildWindows" => tile(ctx, memory, args[0], args[1], None, None),
        "CascadeChildWindows" => cascade(ctx, memory, args[0], args[1], None, None),
        "ArrangeIconicWindows" => arrange_iconic(ctx, memory, args[0]),
        _ => return None,
    })
}

#[cfg(test)]
mod high_tests;
