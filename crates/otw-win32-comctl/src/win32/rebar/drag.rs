//! The pointer on the bar: hit tests, bands dragged, maximized and minimized, the chevron pushed and hot.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What is at a client point (Wine's REBAR_InternalHitTest): the band
/// and its part (RBHT_GRABBER, RBHT_CAPTION for its image or label,
/// RBHT_CLIENT, RBHT_CHEVRON), RBHT_NOWHERE and no band elsewhere.
///
/// A horizontal bar as Windows Server 2022 and 2025 answer, comctl32
/// version 5 (#985; `scripts/windows-oracle/bars985.c`, run 50504366329,
/// and the MIRROR guest's "leftovers", run 50497192720): a band's
/// rectangle counts its right and bottom edges too (band 0..150 of a bar
/// 24 high answers along x 150 and along y 24, and the last band along
/// the column past the bar), the band before winning a shared column;
/// across its whole height the gripper is from its left to the
/// gripper's right edge (0-5, the gripper drawn at 2-4), the caption
/// from there to the header's end, that edge too (6-9 for a header of
/// 9, a band without gripper or label 0 alone), then the child's part,
/// the chevron's 12 columns (138-149, not along the bottom edge) cut
/// out of it.
fn hit_test(rebar: &Rebar, client: (i32, i32), (x, y): (i32, i32)) -> (u32, Option<usize>) {
    if !rebar.vertical() {
        for placed in placed(rebar) {
            let r = placed.rect;
            if !(r.left <= x && x <= r.right && r.top <= y && y <= r.bottom) {
                continue;
            }
            let p = parts(rebar, &placed);
            let flags = if p.gripper.is_some_and(|g| x <= g.right) {
                RBHT_GRABBER
            } else if x <= r.left + placed.header.width {
                RBHT_CAPTION
            } else if p.chevron.is_some_and(|c| c.left <= x && x < c.right && c.top <= y && y < c.bottom) {
                RBHT_CHEVRON
            } else {
                RBHT_CLIENT
            };
            return (flags, Some(placed.index));
        }
        return (RBHT_NOWHERE, None);
    }
    if x < 0 || y < 0 || x >= client.0 || y >= client.1 {
        return (RBHT_NOWHERE, None);
    }
    let inside = |r: &Rect| r.left <= x && x < r.right && r.top <= y && y < r.bottom;
    for placed in placed(rebar) {
        if !inside(&placed.rect) {
            continue;
        }
        let p = parts(rebar, &placed);
        let flags = if p.gripper.as_ref().is_some_and(inside) {
            RBHT_GRABBER
        } else if inside(&p.image) || inside(&p.text) {
            RBHT_CAPTION
        } else if inside(&p.child) {
            RBHT_CLIENT
        } else if p.chevron.as_ref().is_some_and(inside) {
            RBHT_CHEVRON
        } else {
            RBHT_NOWHERE
        };
        return (flags, Some(placed.index));
    }
    (RBHT_NOWHERE, None)
}

pub(super) fn hit_at(ctx: &ApiContext, hwnd: u32, at: (i32, i32)) -> (u32, Option<usize>) {
    let client = ctx.shared.borrow().gui.window(hwnd).map(user::client_size).unwrap_or((0, 0));
    with_rebar(ctx, hwnd, |r| hit_test(r, client, at))
}

/// Move band `index` to where `offset` falls in the row `row` (Wine's
/// REBAR_MoveBandToRowOffset): before the first band starting past it
/// (`reorder`, a drag within the row) or past half of whose smallest
/// width it is (a band brought from another row); only the row's first
/// band keeps RBBS_BREAK. The band's new index.
fn move_to_offset(rebar: &mut Rebar, index: usize, row: &[usize], offset: i32, reorder: bool) -> usize {
    let sep = sep_width(rebar);
    let first = row[0];
    let set_break = rebar.bands[first].style & RBBS_BREAK != 0;
    let mut x = 0;
    let mut at = row.last().map_or(index, |&last| last + 1);
    for &i in row {
        let band = &rebar.bands[i];
        let past = if reorder { x > offset } else { x + band.min_band / 2 > offset };
        if past {
            at = i;
            break;
        }
        x += band.effective + sep;
    }
    let band = rebar.bands.remove(index);
    if at > index {
        at -= 1;
    }
    rebar.bands.insert(at, band);
    rebar.bands[at].style &= !RBBS_BREAK;
    // Only the row's first band (as the row is now) keeps RBBS_BREAK.
    let first = if index < first { first - 1 } else { first };
    if set_break {
        rebar.bands[at.min(first)].style |= RBBS_BREAK;
    }
    at
}

/// A drag across the bar (Wine's REBAR_HandleLRDrag): the bands before
/// the dragged one shrunk from the right and it widened (dragged left),
/// or it and those after shrunk and the one before widened (dragged
/// right); the first band of a row, or one that cannot be resized so,
/// moves to where the pointer is in its row instead (not with
/// RBS_FIXEDORDER).
fn drag_across(rebar: &mut Rebar, x: i32) {
    let Some(drag) = rebar.drag else { return };
    let index = drag.band;
    let row = rebar.row_of(index);
    let Some(k) = row.iter().position(|&i| i == index) else { return };
    let left = rebar.bands[index].rect.left;
    // (Wine subtracts the offset the other way; this keeps the point
    // grabbed under the pointer.)
    let movement = x - (left + PRE_GRIPPER + drag.offset);
    let mut resized = false;
    if k > 0 {
        if movement < 0 {
            let left_over = shrink_rtl(rebar, &row[..k], -movement, true);
            if left_over < -movement {
                let band = &mut rebar.bands[index];
                band.effective += -movement - left_over;
                band.cx = band.effective;
                resized = true;
            }
        } else if movement > 0 {
            let left_over = shrink_ltr(rebar, &row[k..], movement, true);
            if left_over < movement {
                let band = &mut rebar.bands[row[k - 1]];
                band.effective += movement - left_over;
                band.cx = band.effective;
                resized = true;
            }
        }
    }
    if !resized && movement != 0 && rebar.style & RBS_FIXEDORDER == 0 {
        let at = move_to_offset(rebar, index, &row, left + movement, true);
        if let Some(d) = rebar.drag.as_mut() {
            d.band = at;
        }
    }
    let row = rebar.row_of(rebar.drag.map_or(index, |d| d.band));
    set_row_x(rebar, &row);
}

/// A drag out of the band's row (Wine's REBAR_HandleUDDrag): above the
/// first row, a row of its own at the top; below the last, one at the
/// bottom; over another row, into it where the pointer is. With
/// RBS_FIXEDORDER the bands keep their order: a row's first band joins
/// the row above, its last starts the row below. True when it moved
/// (the bar is laid out again).
fn drag_between_rows(rebar: &mut Rebar, (x, y): (i32, i32)) -> bool {
    let Some(drag) = rebar.drag else { return false };
    let index = drag.band;
    let count = rebar.bands.len();
    if count <= 1 {
        return false;
    }
    if rebar.style & RBS_FIXEDORDER != 0 {
        let row = rebar.row_of(index);
        let band_rect = rebar.bands[index].rect;
        let next = rebar.visible().into_iter().find(|&i| i > index);
        if y < band_rect.top && row.first() == Some(&index) && rebar.bands[index].row > 0 {
            rebar.bands[index].style &= !RBBS_BREAK;
            if let Some(n) = next.filter(|&n| rebar.bands[n].row == rebar.bands[index].row) {
                rebar.bands[n].style |= RBBS_BREAK;
            }
            return true;
        }
        if y >= band_rect.bottom && row.last() == Some(&index) && row.len() > 1 {
            rebar.bands[index].style |= RBBS_BREAK;
            if let Some(n) = next {
                rebar.bands[n].style &= !RBBS_BREAK;
            }
            return true;
        }
        return false;
    }
    let bottom = rebar.bands[count - 1].rect.bottom;
    if y < 0 && index == 0 && rebar.bands[1].style & RBBS_BREAK != 0 {
        return false;
    }
    if y > bottom && index == count - 1 && rebar.bands[index].style & RBBS_BREAK != 0 {
        return false;
    }
    // Its RBBS_BREAK goes to the band after, which starts the row now.
    if rebar.bands[index].style & RBBS_BREAK != 0 && index + 1 < count {
        rebar.bands[index + 1].style |= RBBS_BREAK;
    }
    if y < 0 {
        let mut band = rebar.bands.remove(index);
        band.style &= !RBBS_BREAK;
        rebar.bands[0].style |= RBBS_BREAK;
        rebar.bands.insert(0, band);
        rebar.drag.as_mut().unwrap().band = 0;
    } else if y > bottom {
        let mut band = rebar.bands.remove(index);
        band.style |= RBBS_BREAK;
        rebar.bands.push(band);
        rebar.drag.as_mut().unwrap().band = count - 1;
    } else {
        let mut rows: Vec<Vec<usize>> = Vec::new();
        for i in rebar.visible() {
            match rows.last_mut() {
                Some(row) if rebar.bands[row[0]].row == rebar.bands[i].row => row.push(i),
                _ => rows.push(vec![i]),
            }
        }
        let Some(row) = rows.into_iter().find(|row| rebar.bands[row[0]].rect.bottom > y) else { return false };
        let at = move_to_offset(rebar, index, &row, x - PRE_GRIPPER - drag.offset, false);
        rebar.drag.as_mut().unwrap().band = at;
    }
    true
}

/// RB_MAXIMIZEBAND (Wine's REBAR_MaximizeBand): the band widened to its
/// ideal width (`ideal`, when narrower) or as far as it goes, the bands
/// before it then after it shrunk to make room.
pub(super) fn maximize(rebar: &mut Rebar, index: usize, ideal: bool) -> bool {
    if index >= rebar.bands.len() || !rebar.shown(&rebar.bands[index]) {
        return false;
    }
    let band = &rebar.bands[index];
    let ideal_width = band.ideal + band.measured.width + POST_CHILD;
    let wanted = if ideal && band.effective < ideal_width { ideal_width } else { rebar.calc.0 };
    let row = rebar.row_of(index);
    let k = row.iter().position(|&i| i == index).unwrap_or(0);
    let wanted_more = wanted - rebar.bands[index].effective;
    let mut extra = wanted_more;
    if extra > 0 {
        extra = shrink_rtl(rebar, &row[..k], extra, true);
    }
    if extra > 0 {
        extra = shrink_ltr(rebar, &row[k + 1..], extra, true);
    }
    let band = &mut rebar.bands[index];
    band.effective += wanted_more - extra;
    band.cx = band.effective;
    set_row_x(rebar, &row);
    true
}

/// RB_MINIMIZEBAND (Wine's REBAR_MinimizeBand): the band at its
/// smallest, the one before it taking the room; a row's first band by
/// maximizing the second.
pub(super) fn minimize(rebar: &mut Rebar, index: usize) -> bool {
    if index >= rebar.bands.len() || !rebar.shown(&rebar.bands[index]) {
        return false;
    }
    let row = rebar.row_of(index);
    let k = row.iter().position(|&i| i == index).unwrap_or(0);
    if k == 0 {
        if let Some(&next) = row.get(1) {
            maximize(rebar, next, false);
        }
        return true;
    }
    let (spare, smallest) = (rebar.bands[index].effective - rebar.bands[index].min_band, rebar.bands[index].min_band);
    let before = &mut rebar.bands[row[k - 1]];
    before.effective += spare;
    before.cx = before.effective;
    let band = &mut rebar.bands[index];
    band.effective = smallest;
    band.cx = smallest;
    set_row_x(rebar, &row);
    true
}

/// Whether a band is as wide as its row lets it be: the others in it at
/// their smallest.
fn maximized(rebar: &Rebar, index: usize) -> bool {
    rebar.row_of(index).into_iter().filter(|&i| i != index).all(|i| rebar.bands[i].effective <= rebar.bands[i].min_band)
}

/// A click on a band's header, or a double click with RBS_DBLCLKTOGGLE
/// (Microsoft's "Rebar Control Styles"): the band maximized, or
/// minimized when it is already, after RBN_MINMAX (a nonzero answer
/// stops it); RBN_LAYOUTCHANGED after.
pub(super) fn toggle(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) {
    if with_rebar(ctx, hwnd, |r| r.row_of(index).len()) < 2 {
        return;
    }
    if notify_plain(ctx, memory, hwnd, RBN_MINMAX) != 0 {
        return;
    }
    with_rebar(ctx, hwnd, |r| if maximized(r, index) { minimize(r, index) } else { maximize(r, index, false) });
    move_children(ctx, memory, hwnd);
    notify_plain(ctx, memory, hwnd, RBN_LAYOUTCHANGED);
}

/// Start a drag of band `index` from the client point `at` (Wine's
/// REBAR_LButtonDown; RB_BEGINDRAG with `mouse` false).
pub(super) fn begin_drag(ctx: &ApiContext, hwnd: u32, index: usize, at: (i32, i32), mouse: bool) {
    ctx.shared.borrow_mut().gui.capture = hwnd;
    with_rebar(ctx, hwnd, |r| {
        let Some(band) = r.bands.get(index) else { return };
        let start = r.to_layout(at);
        let offset = start.0 - (band.rect.left + PRE_GRIPPER);
        r.drag = Some(Drag { band: index, start, offset, began: !mouse, mouse });
    });
}

/// The pointer at client point `at` while dragging (Wine's
/// REBAR_MouseMove): nothing until it is more than SM_CXDRAG from where
/// the drag started; then RBN_BEGINDRAG once (a nonzero answer stops
/// the drag), and the band moved across its row or to another.
pub(super) fn drag_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: (i32, i32), threshold: bool) {
    let Some(drag) = with_rebar(ctx, hwnd, |r| r.drag) else { return };
    let point = with_rebar(ctx, hwnd, |r| r.to_layout(at));
    if threshold && (point.0 - drag.start.0).abs() <= DRAG_DISTANCE && (point.1 - drag.start.1).abs() <= DRAG_DISTANCE {
        return;
    }
    if !drag.began {
        if notify_band(ctx, memory, hwnd, Some(drag.band), RBN_BEGINDRAG) != 0 {
            with_rebar(ctx, hwnd, |r| r.drag = None);
            release_capture(ctx, memory, hwnd);
            return;
        }
        with_rebar(ctx, hwnd, |r| r.drag.as_mut().unwrap().began = true);
    }
    let rows_changed = with_rebar(ctx, hwnd, |r| {
        let band = r.bands[r.drag.unwrap().band].rect;
        if point.1 < band.top || point.1 > band.bottom {
            drag_between_rows(r, point)
        } else {
            drag_across(r, point.0);
            false
        }
    });
    if rows_changed {
        layout(ctx, memory, hwnd);
    } else {
        move_children(ctx, memory, hwnd);
    }
}

/// The drag ends (Wine's REBAR_LButtonUp): RBN_LAYOUTCHANGED and
/// RBN_ENDDRAG when it began with the mouse and moved; a click that did
/// not move toggles the band (without RBS_DBLCLKTOGGLE).
pub(super) fn end_drag(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, click: bool) {
    let Some(drag) = with_rebar(ctx, hwnd, |r| r.drag.take()) else { return };
    release_capture(ctx, memory, hwnd);
    if drag.mouse && drag.began {
        notify_plain(ctx, memory, hwnd, RBN_LAYOUTCHANGED);
        notify_band(ctx, memory, hwnd, Some(drag.band), RBN_ENDDRAG);
    } else if drag.mouse && click && with_rebar(ctx, hwnd, |r| r.style & RBS_DBLCLKTOGGLE == 0) {
        toggle(ctx, memory, hwnd, drag.band);
    }
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

fn release_capture(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let had = {
        let mut shared = ctx.shared.borrow_mut();
        let had = shared.gui.capture == hwnd;
        if had {
            shared.gui.capture = 0;
        }
        had
    };
    if had {
        user::send(ctx, memory, hwnd, WM_CAPTURECHANGED, 0, 0);
    }
}

/// RBN_CHEVRONPUSHED (Wine's REBAR_PushChevron): the band, its wID and
/// lParam, the chevron's rectangle and `lparam`; the chevron drawn
/// pushed (at once) while the parent handles it, as before after.
pub(super) fn push_chevron(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, lparam: u64) -> bool {
    let rebar = with_rebar(ctx, hwnd, |r| r.clone());
    let Some(band) = rebar.bands.get(index) else { return false };
    let chevron = placed(&rebar).into_iter().find(|p| p.index == index).and_then(|p| parts(&rebar, &p).chevron).unwrap_or_default();
    let size = NMREBARCHEVRON.size(memory.ptr_size() == 8);
    let (id, band_lparam) = (band.id, band.lparam);
    with_rebar(ctx, hwnd, |r| r.chevron_pushed = Some(index));
    redraw(ctx, hwnd);
    user::update_window(ctx, memory, hwnd);
    send_notify(ctx, memory, hwnd, RBN_CHEVRONPUSHED, size, |memory, block| {
        let v = View::new(memory, &NMREBARCHEVRON, block);
        v.set(memory, 4, index as u32);
        v.set(memory, 5, id);
        // (lParam and lParamNM whole, #2082.)
        v.set_wide(memory, 6, band_lparam);
        let _ = crate::win32::gdi::write_rect(memory, v.at(7), chevron);
        v.set_wide(memory, 8, lparam);
    });
    with_rebar(ctx, hwnd, |r| r.chevron_pushed = None);
    redraw(ctx, hwnd);
    true
}

/// The pointer at client point `at` without a drag (Wine's
/// REBAR_MouseMove): a chevron under it is hot (drawn raised) and the bar
/// watches for the pointer leaving (WM_MOUSELEAVE); the one before is
/// not.
pub(super) fn hover(ctx: &ApiContext, hwnd: u32, at: (i32, i32)) {
    let (flags, band) = hit_at(ctx, hwnd, at);
    let new = band.filter(|_| flags == RBHT_CHEVRON);
    let old = with_rebar(ctx, hwnd, |r| core::mem::replace(&mut r.chevron_hot, new));
    if new.is_some() {
        ctx.shared.borrow_mut().gui.mouse_leave = hwnd;
    }
    if old != new {
        redraw(ctx, hwnd);
    }
}
