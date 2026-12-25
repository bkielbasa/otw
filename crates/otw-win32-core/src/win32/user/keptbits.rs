//! What SetWindowPos of a child window keeps of its pixels and what it
//! leaves to be painted again (#2151), as Windows Server 2022 and 2025 do
//! (wp2151.c, run 51777530772; notes/wp2151.md):
//!
//! - The bits kept are copied to where the window is now: all of it,
//!   frame and children too, for a move or a change of Z order; its
//!   client area's top left part as large as both its old and its new
//!   client area for a change of size (or SWP_FRAMECHANGED). None with
//!   SWP_NOCOPYBITS, nor of a class with CS_HREDRAW whose width changed or
//!   CS_VREDRAW whose height did.
//! - Nothing is kept that was not seen before (a WS_CLIPSIBLINGS window
//!   under a sibling) or is not seen now, nor what is in its own update
//!   region, nor, in a parent without WS_CLIPCHILDREN, what is in the
//!   parent's update region where the window is now.
//! - The window is invalidated where its client area is not kept, its
//!   children with it (a child moves with its parent and is invalid only
//!   where its parent is).
//! - The parent is invalidated where the window was or is seen and its
//!   bits are not kept: where it was and no longer is for a plain move,
//!   the gained strips too for a window made larger, its frame for a
//!   change of size; WS_CLIPCHILDREN changes none of it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const CS_VREDRAW: u32 = 0x1;
const CS_HREDRAW: u32 = 0x2;
pub(super) const SWP_NOCOPYBITS: u32 = 0x100;

/// A child window as it was before it was placed: in its top-level
/// window's surface, its whole rectangle, its client area and what of it
/// was seen.
pub(super) struct Before {
    top: u32,
    window: Rect,
    client: Rect,
    seen: Region,
}

pub(super) fn before(gui: &GuiState, hwnd: u32) -> Option<Before> {
    let window = gui.window(hwnd)?;
    let (top, ox, oy, seen) = dc_geometry(gui, hwnd, false)?;
    let (l, t, r, b) = nc_insets(window);
    Some(Before {
        top,
        window: Rect::sized(ox, oy, window.width, window.height),
        client: Rect::new(ox + l, oy + t, ox + window.width - r, oy + window.height - b),
        seen,
    })
}

/// Its class's or its own procedure is one of OTW's controls: those are
/// painted again whole, their own WM_SIZE handling not being Windows'
/// (not measured).
pub(super) fn otw_control(ctx: &ApiContext, gui: &GuiState, hwnd: u32) -> bool {
    let Some(window) = gui.window(hwnd) else { return false };
    let class_proc = super::classes::find_class(gui, &window.class).map_or(0, |c| c.wndproc);
    [class_proc, window.wndproc].iter().any(|proc_va| *proc_va != 0 && ctx.procs.get(proc_va).is_some_and(|name| name.starts_with("OTW_")))
}

/// A visible child window `hwnd` was placed by SetWindowPos (`flags`,
/// without SWP_NOREDRAW): its kept bits copied in its top-level window's
/// surface, it and its parent (and the parent's other children under
/// what it uncovered) invalidated where Windows does. `whole`: keep none
/// of its bits.
pub(super) fn placed(shared: &mut SharedState, hwnd: u32, before: &Before, flags: u32, whole: bool) {
    let gui = &shared.gui;
    let Some(window) = gui.window(hwnd) else { return };
    let Some((top, ox, oy, seen)) = dc_geometry(gui, hwnd, false) else { return };
    let (l, t, r, b) = nc_insets(window);
    let now = Rect::sized(ox, oy, window.width, window.height);
    let client = Rect::new(ox + l, oy + t, ox + window.width - r, oy + window.height - b);
    let sized = now.width() != before.window.width() || now.height() != before.window.height();
    let class_style = super::classes::find_class(gui, &window.class).map_or(0, |c| c.style);
    let redrawn = (class_style & CS_HREDRAW != 0 && client.width() != before.client.width())
        || (class_style & CS_VREDRAW != 0 && client.height() != before.client.height());
    // (Which corner a mirrored window's client area keeps: not measured.)
    let mirrored = rtl::mirrored(window) || gui.window(window.parent).is_some_and(rtl::mirrored);
    let resized = sized || flags & SWP_FRAMECHANGED_FLAG != 0;
    let (keep, from) = if whole || top != before.top || flags & SWP_NOCOPYBITS != 0 || redrawn || (resized && mirrored) {
        (Rect::default(), before.window)
    } else if !resized {
        (now, before.window)
    } else {
        let width = client.width().min(before.client.width());
        let height = client.height().min(before.client.height());
        (Rect::sized(client.left, client.top, width, height), before.client)
    };
    let (dx, dy) = (keep.left - from.left, keep.top - from.top);
    let mut was_seen = before.seen.clone();
    was_seen.offset(dx, dy);
    let mut kept = Region::from_rect(keep).intersect(&seen).intersect(&was_seen);
    let mut own = window.update.clone();
    own.offset(client.left, client.top);
    kept = kept.subtract(&own);
    // (The parent's client area in the surface.)
    let parent = window.parent;
    let parent_origin = gui.window(parent).and_then(|p| {
        let (pl, pt, _, _) = nc_insets(p);
        origin_in_top(gui, parent).map(|(_, px, py)| (px + pl, py + pt, p))
    });
    if let Some((px, py, p)) = parent_origin {
        if p.style & WS_CLIPCHILDREN == 0 {
            let mut painted_over = p.update.clone();
            painted_over.offset(px, py);
            kept = kept.subtract(&painted_over);
        }
    }
    let parent_origin = parent_origin.map(|(px, py, _)| (px, py));
    if !kept.is_empty() && (dx, dy) != (0, 0) {
        if let Some(surface) = shared.gdi.surfaces.get_mut(&top) {
            let source = kept.bounds().offset(-dx, -dy);
            let pixels: Vec<Option<u32>> = (source.top..source.bottom).flat_map(|y| (source.left..source.right).map(move |x| (x, y))).map(|(x, y)| surface.get(x, y)).collect();
            let at = |x: i32, y: i32| pixels[((y - source.top) * source.width() + (x - source.left)) as usize];
            for rect in &kept.rects {
                for y in rect.top..rect.bottom {
                    for x in rect.left..rect.right {
                        if let Some(pixel) = at(x - dx, y - dy) {
                            surface.put(x, y, pixel);
                        }
                    }
                }
            }
        }
    }
    let mut kept_client = kept.clone();
    kept_client.offset(-client.left, -client.top);
    let lost = Region::from_rect(Rect::new(0, 0, client.width(), client.height())).subtract(&kept_client);
    let frame_lost = !Region::from_rect(now).subtract(&kept).is_empty();
    let uncovered = before.seen.union(&seen).subtract(&kept);
    let gui = &mut shared.gui;
    if frame_lost {
        if let Some(window) = gui.window_mut(hwnd) {
            window.nc_dirty = true;
        }
    }
    for piece in &lost.rects {
        invalidate(gui, hwnd, Some(*piece), true, true);
    }
    if let Some((px, py)) = parent_origin {
        let mut uncovered = uncovered;
        uncovered.offset(-px, -py);
        for piece in &uncovered.rects {
            invalidate(gui, parent, Some(*piece), true, true);
        }
    }
    gui.mark_dirty();
}

const SWP_FRAMECHANGED_FLAG: u32 = 0x20;

#[cfg(test)]
#[path = "keptbits_tests.rs"]
mod tests;
