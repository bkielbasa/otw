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
//! - The parent is erased then, inside the call (`erase_now`, #2166), and
//!   EndDeferWindowPos' windows keep their bits together
//!   (`placed_together`, #2167): run 51794875330.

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
    let class_proc = class_of_window(gui, window).map_or(0, |c| c.wndproc);
    [class_proc, window.wndproc].iter().any(|proc_va| *proc_va != 0 && ctx.procs.get(proc_va).is_some_and(|name| name.starts_with("OTW_")))
}

/// A visible child window `hwnd` was placed by SetWindowPos (`flags`,
/// without SWP_NOREDRAW): its kept bits copied in its top-level window's
/// surface, it and its parent (and the parent's other children under
/// what it uncovered) invalidated where Windows does. `whole`: keep none
/// of its bits.
pub(super) fn placed(shared: &mut SharedState, hwnd: u32, before: &Before, flags: u32, whole: bool) {
    placed_together(shared, &[Placing { hwnd, before, flags, whole }]);
}

/// One window of a placement: `placed`'s arguments.
pub(super) struct Placing<'a> {
    pub hwnd: u32,
    pub before: &'a Before,
    pub flags: u32,
    pub whole: bool,
}

/// What one window of a placement keeps, in its top-level window's
/// surface, and what is left to paint.
struct Kept {
    hwnd: u32,
    top: u32,
    kept: Region,
    /// Its client area's lost part (client coordinates).
    lost: Region,
    frame_lost: bool,
    /// Where it was or is and keeps nothing (surface coordinates).
    uncovered: Region,
    parent: u32,
    parent_origin: Option<(i32, i32)>,
}

/// Windows placed together, EndDeferWindowPos' batch (#2167), every one
/// of them already where it goes: each keeps its bits as `placed` says,
/// in the batch's order, but nothing where an earlier one of the batch
/// was or is now, nor from there (Windows Server 2022 and 2025, wp2151.c's
/// DeferWindowPos cases, run 51794875330: two children swapping places,
/// the first keeps its bits and the second none; one moved where the
/// other was or the other moved onto where the first was, the second
/// keeps none). The parents are invalidated after, nowhere a window of
/// the batch kept its bits.
pub(super) fn placed_together(shared: &mut SharedState, windows: &[Placing]) {
    // (By top-level window: where an earlier one was or is, and what the
    // ones before kept.)
    let mut touched: Vec<(u32, Region)> = Vec::new();
    let mut done = Vec::new();
    for placing in windows {
        let earlier = touched.iter().find(|(top, _)| *top == placing.before.top).map(|(_, region)| region.clone()).unwrap_or_default();
        let Some(kept) = keep(shared, placing, &earlier) else { continue };
        let gui = &shared.gui;
        if let Some(window) = gui.window(placing.hwnd) {
            if let Some((top, ox, oy, _)) = dc_geometry(gui, placing.hwnd, false) {
                let both = Region::from_rect(placing.before.window).union_rect(&Rect::sized(ox, oy, window.width, window.height));
                match touched.iter_mut().find(|(t, _)| *t == top) {
                    Some((_, region)) => *region = region.union(&both),
                    None => touched.push((top, both)),
                }
            }
        }
        done.push(kept);
    }
    let gui = &mut shared.gui;
    for kept in &done {
        let elsewhere = done.iter().filter(|other| other.top == kept.top).fold(Region::empty(), |all, other| all.union(&other.kept));
        if kept.frame_lost {
            if let Some(window) = gui.window_mut(kept.hwnd) {
                window.nc_dirty = true;
            }
        }
        for piece in &kept.lost.rects {
            invalidate(gui, kept.hwnd, Some(*piece), true, true);
        }
        if let Some((px, py)) = kept.parent_origin {
            let mut uncovered = kept.uncovered.subtract(&elsewhere);
            uncovered.offset(-px, -py);
            for piece in &uncovered.rects {
                invalidate(gui, kept.parent, Some(*piece), true, true);
            }
        }
    }
    gui.mark_dirty();
}

/// `placed`'s bits of one window, copied; nothing kept in `earlier` or
/// from it (surface coordinates).
fn keep(shared: &mut SharedState, placing: &Placing, earlier: &Region) -> Option<Kept> {
    let Placing { hwnd, before, flags, whole } = *placing;
    let gui = &shared.gui;
    let window = gui.window(hwnd)?;
    let (top, ox, oy, seen) = dc_geometry(gui, hwnd, false)?;
    let (l, t, r, b) = nc_insets(window);
    let now = Rect::sized(ox, oy, window.width, window.height);
    let client = Rect::new(ox + l, oy + t, ox + window.width - r, oy + window.height - b);
    let sized = now.width() != before.window.width() || now.height() != before.window.height();
    let class_style = class_of_window(gui, window).map_or(0, |c| c.style);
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
    if !earlier.is_empty() {
        let mut from_earlier = earlier.clone();
        from_earlier.offset(dx, dy);
        kept = kept.subtract(earlier).subtract(&from_earlier);
    }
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
    Some(Kept { hwnd, top, kept, lost, frame_lost, uncovered, parent, parent_origin })
}

/// SetWindowPos' (and EndDeferWindowPos') erase of the parent of the
/// windows it placed, before WM_WINDOWPOSCHANGED, unless SWP_DEFERERASE
/// or SWP_NOREDRAW (#2166; wp2151.c's "sent:" lines, Windows Server 2022
/// and 2025, run 51794875330): a window whose update region asks for it
/// gets WM_ERASEBKGND at once, its DC clipped to that update region (and
/// its children taken out with WS_CLIPCHILDREN), even when that leaves
/// nothing (a parent with WS_CLIPCHILDREN made invalid only under the
/// child); its update region stays, nothing is erased at its WM_PAINT. Its
/// children are erased so too (WM_NCPAINT first, their frame drawn) only
/// when it has WS_CLIPCHILDREN: without it, the child it painted over is
/// erased at its own WM_PAINT. (A NULL class brush: DefWindowProc erases
/// nothing, the old bits stay. Grandchildren under a child with
/// WS_CLIPCHILDREN: not measured, erased as its children.)
pub(super) fn erase_now(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let (erase, clip_children) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) => (window.erase && !window.update.is_empty(), window.style & WS_CLIPCHILDREN != 0),
        None => return,
    };
    if erase {
        let region = {
            let shared = ctx.shared.borrow();
            let Some(window) = shared.gui.window(hwnd) else { return };
            let mut region = window.update.clone();
            let (ox, oy) = dc_geometry(&shared.gui, hwnd, true).map_or((0, 0), |(_, ox, oy, _)| (ox, oy));
            region.offset(ox, oy);
            region
        };
        let hdc = crate::win32::gdi::mirror::window_dc(&mut ctx.shared.borrow_mut(), DcTarget::Window { hwnd, client: true, paint: Some(region) });
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            window.erase = false;
        }
        send(ctx, memory, hwnd, WM_ERASEBKGND, hdc, 0);
        ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    }
    if !clip_children {
        return;
    }
    let children = children(&ctx.shared.borrow().gui, hwnd);
    for child in children {
        let (visible, erase, nc_dirty) = match ctx.shared.borrow().gui.window(child) {
            Some(window) => (window.visible, window.erase && !window.update.is_empty(), window.nc_dirty),
            None => continue,
        };
        if !visible {
            continue;
        }
        if erase && nc_dirty {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(window) = shared.gui.window_mut(child) {
                window.nc_dirty = false;
            }
            paint_nc(&mut shared, child);
        }
        erase_now(ctx, memory, child);
    }
}

const SWP_FRAMECHANGED_FLAG: u32 = 0x20;

#[cfg(test)]
#[path = "keptbits_tests.rs"]
mod tests;
