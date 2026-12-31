//! Invalidation and painting: update regions, BeginPaint and EndPaint.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Invalidation ─────────────────────────────────────────────────────────

/// A rectangle a program gives in `hwnd`'s client coordinates
/// (InvalidateRect's, ValidateRect's) in the device units the update
/// region is kept in: mirrored for a mirrored window (#811).
pub(super) fn device_rect(gui: &GuiState, hwnd: u32, rect: Option<Rect>) -> Option<Rect> {
    match (rect, gui.window(hwnd)) {
        (Some(rect), Some(window)) => Some(rtl::client_rect_flip(window, rect.normalized())),
        (rect, _) => rect,
    }
}

/// The part of `hwnd`'s client area (client coordinates) that lies in
/// the client areas of all the windows it is a child of: empty for a
/// window with no width or height, or wholly outside its parent's or a
/// grandparent's client area.
fn shown_client(gui: &GuiState, hwnd: u32) -> Rect {
    let Some(mut window) = gui.window(hwnd) else { return Rect::new(0, 0, 0, 0) };
    let (width, height) = client_size(window);
    let mut shown = Rect::new(0, 0, width, height);
    // From `hwnd`'s client coordinates to the current window's.
    let (mut dx, mut dy) = (0, 0);
    for _ in 0..32 {
        if window.style & WS_CHILD == 0 {
            break;
        }
        let Some(parent) = gui.window(window.parent) else { break };
        let (l, t, _, _) = nc_insets(window);
        dx += rtl::child_left(parent, window) + l;
        dy += window.y + t;
        let (width, height) = client_size(parent);
        shown = shown.intersect(&Rect::new(-dx, -dy, width - dx, height - dy));
        window = parent;
    }
    shown
}

/// Add `rect` (client coordinates, `None` = whole client) to the update
/// region. Children overlapping the area are invalidated too unless the
/// window clips its children. Only what [`shown_client`] leaves of it
/// goes in: a window with nothing to see gets no update region and so no
/// WM_PAINT (#2899; zeropaint2899.c, run 52629588605, Windows Server
/// 2022 and 2025). A region already pending stays when the window is
/// shrunk or moved out of sight, as there.
pub fn invalidate(
    gui: &mut GuiState,
    hwnd: u32,
    rect: Option<Rect>,
    erase: bool,
    all_children: bool,
) {
    let Some(window) = gui.window(hwnd) else {
        return;
    };
    // (Nothing while redraw is off here or above, #2901.)
    if super::redraw::redraw_is_off(gui, hwnd) {
        return;
    }
    let shown = shown_client(gui, hwnd);
    let area = rect
        .map(|r| r.normalized().intersect(&shown))
        .unwrap_or(shown);
    let clip_children = window.style & WS_CLIPCHILDREN != 0;
    if !area.is_empty() {
        super::queuestatus::to_paint(gui, hwnd);
    }
    if let Some(window) = gui.window_mut(hwnd) {
        if !area.is_empty() {
            window.update = window.update.union_rect(&area);
            window.erase |= erase;
        }
        if rect.is_none() {
            window.nc_dirty = true;
        }
    }
    gui.mark_dirty();
    if area.is_empty() {
        return;
    }
    if all_children || !clip_children {
        let Some(parent) = gui.window(hwnd).cloned() else {
            return;
        };
        for child in children(gui, hwnd) {
            let Some(child_window) = gui.window(child) else {
                continue;
            };
            if !child_window.visible {
                continue;
            }
            // (Where it is in a mirrored parent, #811; the update regions
            // are in device units.)
            let child_x = rtl::child_left(&parent, child_window);
            let child_rect = Rect::sized(
                child_x,
                child_window.y,
                child_window.width,
                child_window.height,
            );
            let overlap = area.intersect(&child_rect);
            if overlap.is_empty() {
                continue;
            }
            let (l, t, _, _) = nc_insets(child_window);
            let local = overlap.offset(-child_x - l, -child_window.y - t);
            if let Some(child_window) = gui.window_mut(child) {
                child_window.nc_dirty = true;
            }
            // A parent that paints over its children invalidates the
            // whole overlapping subtree, whatever the children clip.
            invalidate(gui, child, Some(local), erase, true);
        }
    }
}

/// Invalidate a window completely, including its frame and descendants.
pub fn invalidate_all(gui: &mut GuiState, hwnd: u32) {
    if let Some(window) = gui.window_mut(hwnd) {
        window.nc_dirty = true;
    }
    invalidate(gui, hwnd, None, true, true);
}

/// Invalidate the part of `parent`'s client area covered by `rect`
/// (parent client coordinates), e.g. after a child moved away.
pub(super) fn invalidate_parent_area(gui: &mut GuiState, parent: u32, rect: Rect) {
    if parent == 0 {
        return;
    }
    invalidate(gui, parent, Some(rect), true, false);
}

/// A child window that paints takes itself out of its parents' update
/// regions: what they paint later does not paint over it. Windows does
/// (#2134; sb2134.c round 2, run 51768803317, Windows Server 2022 and
/// 2025): a panel without WS_CLIPCHILDREN, invalidated whole (0 0 388 430)
/// with its status bar (0 407 388 430 in it), is left 0 0 388 407 once
/// SB_SETTEXT painted the bar, and the bar keeps its text on the screen
/// after the panel and the window under it paint. 7-Zip File Manager's
/// left panel's bar painted first that way after View > 2 Panels, and the
/// panel's later WM_ERASEBKGND wiped it white. (A WS_EX_TRANSPARENT child,
/// meant to show its parent under it, is left as it was: not measured.)
pub(super) fn validate_under_ancestors(gui: &mut GuiState, hwnd: u32) {
    let Some(window) = gui.window(hwnd) else { return };
    if window.ex_style & crate::win32::see_through::WS_EX_TRANSPARENT != 0 {
        return;
    }
    // In the current window's own window coordinates.
    let mut rect = Rect::new(0, 0, window.width, window.height);
    let mut current = hwnd;
    for _ in 0..32 {
        let Some(child) = gui.window(current) else { return };
        if child.style & WS_CHILD == 0 || child.parent == 0 {
            return;
        }
        let parent = child.parent;
        let Some(parent_window) = gui.window(parent) else { return };
        // (In the parent's client area, in device units, as `invalidate`.)
        let in_parent = rect.offset(rtl::child_left(parent_window, child), child.y);
        let (l, t, _, _) = nc_insets(parent_window);
        if let Some(parent_window) = gui.window_mut(parent) {
            if !parent_window.update.is_empty() {
                parent_window.update = parent_window.update.subtract_rect(&in_parent);
                if parent_window.update.is_empty() {
                    parent_window.erase = false;
                }
            }
        }
        rect = in_parent.offset(l, t);
        current = parent;
    }
}

pub(super) fn validate(gui: &mut GuiState, hwnd: u32, rect: Option<Rect>) {
    if let Some(window) = gui.window_mut(hwnd) {
        match rect {
            Some(rect) => window.update = window.update.subtract_rect(&rect.normalized()),
            None => {
                window.update = Region::empty();
                window.erase = false;
            }
        }
    }
}

/// Windows in painting order: top-level windows bottom to top, each followed
/// by its descendants (parents before children).
/// The order windows get WM_PAINT in, as Windows picks them: a window
/// before its children, and siblings from the top of the z-order down (so
/// where siblings that do not clip each other overlap, the lower one paints
/// last and shows: a dialog a program puts over controls of its parent).
pub(super) fn paint_order(gui: &GuiState) -> Vec<u32> {
    fn walk(gui: &GuiState, hwnd: u32, out: &mut Vec<u32>) {
        out.push(hwnd);
        for child in children(gui, hwnd).into_iter().rev() {
            walk(gui, child, out);
        }
    }
    let mut out = Vec::new();
    for window in &gui.windows {
        if window.parent == 0 || window.style & WS_CHILD == 0 {
            walk(gui, window.hwnd, &mut out);
        }
    }
    out
}

/// Whether [`next_paint`] has something for a GetMessage call of `thread`
/// with this filter (a window to hand WM_PAINT for, or a frame to paint
/// first), changing nothing: what such a call looks at once more before
/// it sleeps (#2319).
pub fn paint_waits(gui: &GuiState, thread: u32, filter: MessageFilter) -> bool {
    let MessageFilter { hwnd: only, min, max } = filter;
    if !(min == 0 && max == 0 || (min..=max).contains(&WM_PAINT)) {
        return false;
    }
    gui.windows.iter().any(|w| {
        (w.nc_dirty || !w.update.is_empty() || w.internal_paint)
            && owned_by(gui, w.hwnd, thread)
            && is_visible_chain(gui, w.hwnd)
            && (only == 0 || w.hwnd == only || is_descendant(gui, w.hwnd, only))
    })
}

/// [`next_paint`] for any window of `thread`, for a test elsewhere.
#[cfg(any(test, feature = "testing"))]
pub fn next_paint_for_test(ctx: &ApiContext, thread: u32) -> Option<u32> {
    next_paint(&mut ctx.shared.borrow_mut(), 0, thread)
}

/// Paint pending non-client areas and pick the next window that needs
/// WM_PAINT (optionally restricted to `filter` and its descendants).
pub(super) fn next_paint(shared: &mut SharedState, filter: u32, thread: u32) -> Option<u32> {
    let order = paint_order(&shared.gui);
    for hwnd in order {
        if !is_visible_chain(&shared.gui, hwnd) || !owned_by(&shared.gui, hwnd, thread) {
            continue;
        }
        if filter != 0 && hwnd != filter && !is_descendant(&shared.gui, hwnd, filter) {
            continue;
        }
        let (nc_dirty, needs_paint, internal) = match shared.gui.window(hwnd) {
            Some(w) => (w.nc_dirty, !w.update.is_empty(), w.internal_paint),
            None => continue,
        };
        if nc_dirty {
            if let Some(w) = shared.gui.window_mut(hwnd) {
                w.nc_dirty = false;
            }
            paint_nc(shared, hwnd);
        }
        if needs_paint || internal {
            // An internal WM_PAINT is handed out once: after GetMessage or
            // PeekMessage returned it, none comes again until the window is
            // invalidated or RDW_INTERNALPAINT asks again (WM_PAINT's
            // documentation). winit's request_redraw is only this (#2010).
            if let Some(w) = shared.gui.window_mut(hwnd) {
                w.internal_paint = false;
            }
            return Some(hwnd);
        }
    }
    None
}

pub fn is_descendant(gui: &GuiState, hwnd: u32, ancestor: u32) -> bool {
    let mut current = hwnd;
    for _ in 0..32 {
        let Some(window) = gui.window(current) else {
            return false;
        };
        if window.parent == 0 || window.style & WS_CHILD == 0 {
            return false;
        }
        if window.parent == ancestor {
            return true;
        }
        current = window.parent;
    }
    false
}

pub(super) const WM_QUERYENDSESSION: u32 = 0x0011;
pub(super) const WM_QUERYOPEN: u32 = 0x0013;

pub(super) fn fill_client(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    hwnd: u32,
    brush: u32,
) {
    let (cw, ch) = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .map(client_size)
        .unwrap_or((0, 0));
    let fill = {
        let shared = ctx.shared.borrow();
        let attrs = shared
            .gdi
            .dcs
            .get(&hdc)
            .map(|dc| dc.attrs.clone())
            .unwrap_or_default();
        shared.gdi.fill_of(&attrs, brush)
    };
    let solid = matches!(fill, gfx::Fill::Solid(_));
    gdi::with_dc_in(ctx, memory, hdc, |dctx| Some(gdi::Reach::filling(dctx.rect(0, 0, cw, ch), solid)), |target, dctx| {
        let rect = dctx.rect(0, 0, cw, ch);
        target.fill_rect(rect, &fill, gfx::R2_COPYPEN, dctx.brush_origin(), dctx.mono);
    });
}

pub fn begin_paint(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    ps: u32,
) -> u32 {
    begin_paint_at(ctx, memory, hwnd, u64::from(ps))
}

/// `begin_paint` with the PAINTSTRUCT at a whole address: a 64-bit
/// program's may be above 4 GiB (#2028).
pub fn begin_paint_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, ps: u64) -> u32 {
    let (update, erase, top_offset) = {
        let mut shared = ctx.shared.borrow_mut();
        let shared = &mut *shared;
        let Some(window) = shared.gui.window(hwnd) else {
            return 0;
        };
        let update = window.update.clone();
        let erase = window.erase;
        let offset = dc_geometry(&shared.gui, hwnd, true)
            .map(|(_, ox, oy, _)| (ox, oy))
            .unwrap_or((0, 0));
        if let Some(window) = shared.gui.window_mut(hwnd) {
            window.update = Region::empty();
            window.erase = false;
        }
        validate_under_ancestors(&mut shared.gui, hwnd);
        // Its caret is hidden while it paints, as Windows hides it from
        // BeginPaint to EndPaint (#630).
        let gui = &mut shared.gui;
        if gui.caret.0 == hwnd && gui.caret_paint != hwnd {
            gui.caret_paint = hwnd;
            gui.caret_hides += 1;
            gui.caret.5 = false;
        }
        (update, erase, offset)
    };
    let mut paint_region = update.clone();
    paint_region.offset(top_offset.0, top_offset.1);
    // (Mirrored for a WS_EX_LAYOUTRTL window, #805.)
    let hdc = crate::win32::gdi::mirror::window_dc(&mut ctx.shared.borrow_mut(), DcTarget::Window {
        hwnd,
        client: true,
        paint: Some(paint_region),
    });
    // What the program drew on the screen DC goes where the window
    // repaints, as on Windows (#955).
    {
        let mut shared = ctx.shared.borrow_mut();
        if !shared.gdi.ink.is_empty() {
            if let Some(region) = crate::win32::gdi::system_region(&shared, hdc) {
                if shared.gdi.ink.forget(&region) {
                    shared.gui.mark_layer_dirty();
                }
            }
        }
    }
    let erased = if erase {
        send(ctx, memory, hwnd, WM_ERASEBKGND, hdc, 0) != 0
    } else {
        true
    };
    if ps != 0 {
        // PAINTSTRUCT in the process's layout: hdc, fErase, rcPaint, and
        // the reserved rest zeroed. (rcPaint in a mirrored window's own
        // coordinates, #811.)
        let bounds = ctx.shared.borrow().gui.window(hwnd).map_or(update.bounds(), |w| rtl::client_rect_flip(w, update.bounds()));
        let view = crate::win32::x64::View::new_at(memory, &crate::win32::x64::PAINTSTRUCT, ps);
        view.set(memory, 0, hdc);
        view.set(memory, 1, (!erased) as u32);
        let _ = crate::win32::gdi::write_rect_at(memory, view.at_whole(2), bounds);
        let _ = memory.write_bytes_at(view.at_whole(3), &[0u8; 40]);
    }
    hdc
}

pub fn end_paint(ctx: &ApiContext, hwnd: u32, hdc: u32) {
    let mut shared = ctx.shared.borrow_mut();
    shared.gdi.dcs.remove(&hdc);
    // The caret BeginPaint hid shows again (if nothing else hides it).
    let gui = &mut shared.gui;
    if gui.caret_paint == hwnd && hwnd != 0 {
        gui.caret_paint = 0;
        if gui.caret.0 == hwnd && gui.caret_hides > 0 {
            gui.caret_hides -= 1;
            gui.caret.5 = gui.caret_hides == 0;
        }
    }
    crate::win32::see_through::update_holes(&mut shared, hwnd);
}

/// GetUpdateRect's and GetUpdateRgn's `erase`: the window's background
/// erased now (WM_ERASEBKGND) if its update asks for that, once.
pub fn erase_if_pending(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let erase = ctx.shared.borrow().gui.window(hwnd).map(|w| w.erase).unwrap_or(false);
    if !erase {
        return;
    }
    let hdc = crate::win32::gdi::mirror::window_dc(&mut ctx.shared.borrow_mut(), DcTarget::Window { hwnd, client: true, paint: None });
    send(ctx, memory, hwnd, WM_ERASEBKGND, hdc, 0);
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.erase = false;
    }
}

/// GetUpdateRgn(hwnd, hrgn, erase): the window's update region (client
/// coordinates) copied into the region `hrgn`; NULLREGION, SIMPLEREGION
/// or COMPLEXREGION, ERROR (0) without such a window or region. Sublime
/// Text selects it as its paint DC's clip before blitting its frame
/// (#1980): a stub that left the region empty clipped every frame away.
pub fn get_update_rgn(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hrgn: u32, erase: bool) -> u32 {
    let region = {
        let shared = ctx.shared.borrow();
        let Some(window) = shared.gui.window(hwnd) else { return 0 };
        let rects = window.update.rects.iter().map(|r| rtl::client_rect_flip(window, *r)).collect();
        crate::win32::gfx::Region { rects }
    };
    let kind = crate::win32::gdi::region_kind(&region);
    {
        let mut shared = ctx.shared.borrow_mut();
        match shared.gdi.objects.get_mut(&hrgn) {
            Some(crate::win32::gdi::GdiObject::Region(target)) => *target = region,
            _ => return 0,
        }
    }
    if erase && kind != 1 {
        erase_if_pending(ctx, memory, hwnd);
    }
    kind
}

/// Send WM_PAINT now if the window has a pending update.
pub fn update_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let needs = {
        let mut shared = ctx.shared.borrow_mut();
        let nc = shared.gui.window(hwnd).map(|w| w.nc_dirty).unwrap_or(false);
        if nc && is_visible_chain(&shared.gui, hwnd) {
            if let Some(w) = shared.gui.window_mut(hwnd) {
                w.nc_dirty = false;
            }
            paint_nc(&mut shared, hwnd);
        }
        shared
            .gui
            .window(hwnd)
            .map(|w| !w.update.is_empty())
            .unwrap_or(false)
            && is_visible_chain(&shared.gui, hwnd)
    };
    if needs {
        dispatch_message(
            ctx,
            memory,
            GuestMessage {
                hwnd,
                message: WM_PAINT,
                wparam: 0,
                lparam: 0,
            },
        );
    }
}

#[cfg(test)]
#[path = "invalidate_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "invalidate_shown_tests.rs"]
mod shown_tests;
