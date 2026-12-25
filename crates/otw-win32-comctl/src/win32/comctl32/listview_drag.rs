//! The list view's marquee (#764) and drag images.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;


/// LVM_CREATEDRAGIMAGE.
pub(super) const LVM_CREATEDRAGIMAGE: u32 = 0x1021;
/// The registered message the source helper sends a window for its drag
/// image (DI_GETDRAGIMAGE).
pub(super) const DI_GETDRAGIMAGE: &str = "ShellGetDragImage";
/// How opaque the image of dragged items is: translucent, as Windows
/// shows a list view's.
pub(super) const DRAG_ALPHA: u32 = 0xC0;

/// What of item `index` a drag image shows, in the list's client
/// coordinates: its image and its label's text, as the list shows them.
fn drag_parts(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> Vec<crate::win32::gfx::Rect> {
    let Some(rects) = item_rects(ctx, memory, hwnd, index) else { return Vec::new() };
    let (width, height) = client_size(ctx, hwnd);
    let client = crate::win32::gfx::Rect::new(0, 0, width, height);
    [rects.icon, rects.text].into_iter().map(|r| r.intersect(&client)).filter(|r| !r.is_empty()).collect()
}

/// The pixels of `parts` (client coordinates) as the list shows them,
/// each `alpha` opaque and the rest see-through: the box they are in,
/// and its pixels (0xAARRGGBB, straight alpha), read by `at`.
fn drag_pixels(parts: &[crate::win32::gfx::Rect], alpha: u32, at: impl Fn(i32, i32) -> Option<u32>) -> Option<(crate::win32::gfx::Rect, Vec<u32>)> {
    let first = *parts.first()?;
    let bounds = parts.iter().fold(first, |b, r| b.union(r));
    let (w, h) = (bounds.width(), bounds.height());
    if w <= 0 || h <= 0 {
        return None;
    }
    let mut pixels = vec![0u32; (w * h) as usize];
    for part in parts {
        for y in part.top..part.bottom {
            for x in part.left..part.right {
                if let Some(colour) = at(x, y) {
                    pixels[((y - bounds.top) * w + x - bounds.left) as usize] = alpha << 24 | colour & 0xFF_FFFF;
                }
            }
        }
    }
    Some((bounds, pixels))
}

/// The list's pixels at (x, y) of its client area, as it last drew
/// them (its pending paint done first).
fn drawn_pixels(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, parts: &[crate::win32::gfx::Rect], alpha: u32) -> Option<(crate::win32::gfx::Rect, Vec<u32>)> {
    user::update_window(ctx, memory, hwnd);
    let shared = ctx.shared.borrow();
    let (top, ox, oy, _) = user::dc_geometry(&shared.gui, hwnd, true)?;
    let surface = shared.gdi.surfaces.get(&top)?;
    drag_pixels(parts, alpha, |x, y| surface.get(x + ox, y + oy))
}

/// DI_GETDRAGIMAGE: the SHDRAGIMAGE at `info` (size, offset of the
/// pointer in it, a 32-bit bitmap with alpha, colour key) filled with the
/// image of the selected items, the pointer where it is over them.
/// Nonzero when it was.
// ── The marquee (#764) ──────────────────────────────────────────────

/// How often a marquee held past the list's edge scrolls.
const MARQUEE_TICK_US: u64 = 50_000;

/// The message filter codes of comctl32's own loops, which hand out the
/// thread's other messages while they run (posted ones, timers, paints,
/// what other threads send), each past the thread's WH_MSGFILTER hooks
/// with the code first (#1696, ncmouse1600.c round r1696, run
/// 51351884421): a list view's drag detection, of an item or of empty
/// space, by either button; its marquee.
pub(super) const MSGF_COMMCTRL_BEGINDRAG: u32 = 0x4200;
pub(super) const MSGF_COMMCTRL_DRAGSELECT: u32 = 0x4202;

/// A client point in the list's content: the report view's counted from
/// its first row's top (its rows scroll), the icon views' as they are.
fn to_content(ctx: &ApiContext, hwnd: u32, (x, y): (i32, i32)) -> (i32, i32) {
    if view_of(ctx, hwnd) != LVS_REPORT {
        return (x, y);
    }
    let top = with_list(ctx, hwnd, |list| list.top) as i32;
    (x, y - rows_top(ctx, hwnd) + top * row_height(ctx, hwnd))
}

/// A content rectangle on the client (where the marquee is drawn).
fn to_client(ctx: &ApiContext, hwnd: u32, (left, top, right, bottom): (i32, i32, i32, i32)) -> crate::win32::gfx::Rect {
    let (_, y) = to_content(ctx, hwnd, (0, 0));
    crate::win32::gfx::Rect::new(left, top - y, right, bottom - y)
}

/// The items a marquee's frame (content coordinates) takes, in order,
/// each with the rectangle it reached: the report view's rows it spans
/// left of the columns' end (with full rows the whole row, else the
/// middle of the row's image and text); the icon views' items whose
/// cells it overlaps.
fn marquee_items(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, frame: (i32, i32, i32, i32)) -> Vec<(usize, (i32, i32, i32, i32))> {
    use crate::win32::listselect::{overlaps, report_rows_in};
    let view = view_of(ctx, hwnd);
    if view == LVS_REPORT {
        let (columns, count) = with_list(ctx, hwnd, |list| (list.columns.iter().map(|c| c.1).collect::<Vec<i32>>(), list.items.len()));
        let width = if columns.is_empty() { client_size(ctx, hwnd).0 } else { columns.iter().sum() };
        let row = row_height(ctx, hwnd);
        // (A frame of no width or height touches nothing: lv1526 "rF Lg",
        // dragged straight down.)
        if frame.0 >= frame.2 || frame.1 >= frame.3 {
            return Vec::new();
        }
        let rows = report_rows_in(frame, row, count, width).map(|i| (i, (0, i as i32 * row, width, (i as i32 + 1) * row)));
        if full_row(ctx, hwnd) {
            return rows.collect();
        }
        // Without full rows, the middle half of a row's image and label's
        // text (LVIR_SELECTBOUNDS: a quarter of its width off each side)
        // is what the frame must reach, as Windows' (#1541; lv1066.c
        // round lv1541c, run 51447678539, both versions: "Item 4", 33
        // wide, from x 2 its bounds 2..43, taken by frames past 12 and
        // before 33; with an image of 16, 2..59, past 16 and before 45;
        // a text longer than its column, 2..100, past 26 and before 76).
        return rows
            .filter_map(|(i, (_, top, _, bottom))| {
                let select = item_rects(ctx, memory, hwnd, i)?.select;
                let (left, right) = crate::win32::listselect::marquee_middle(select.left, select.right);
                let middle = (left, top, right, bottom);
                overlaps(middle, frame).then_some((i, middle))
            })
            .collect();
    }
    let font = ListFont::of(ctx, hwnd);
    let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    (0..widths.len())
        .map(|i| {
            let cell = layout.cell_of(i);
            (i, (cell.left, cell.top, cell.right, cell.bottom))
        })
        .filter(|&(_, cell)| overlaps(cell, frame))
        .collect()
}

/// Whether the left button pressed at client point `at` is dragged past
/// the drag rectangle before it is let go (the press's edit wait undone
/// then).
pub(super) fn drag_detected(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, (x, y): (i32, i32)) -> bool {
    let screen = {
        let shared = ctx.shared.borrow();
        let (cx, cy) = user::client_screen_origin(&shared.gui, hwnd);
        (cx + x, cy + y)
    };
    if !user::drag_detect_handing(ctx, memory, screen, 0, MSGF_COMMCTRL_BEGINDRAG) {
        return false;
    }
    with_list(ctx, hwnd, |list| list.slow_click = None);
    edit_timer(ctx, memory, hwnd, false);
    true
}

/// A drag of the left button pressed at `at` on no item (`told`: the
/// item NM_CLICK names there), with the keys of `keys` (MK_CONTROL,
/// MK_SHIFT), as Windows' list (#1541; lv1066.c rounds lv1541 and lv1526,
/// both versions, every view): LVN_MARQUEEBEGIN, then the selection taken
/// (but with Ctrl or Shift), then the marquee until the button is let go,
/// NM_RELEASEDCAPTURE and NM_CLICK. The parent answering LVN_MARQUEEBEGIN
/// with nonzero: the selection taken all the same and NM_CLICK at once.
/// An LVS_SINGLESEL list has no marquee: its selection goes, with Ctrl
/// or Shift too, and NM_CLICK. (`quiet`: the press gave the list the
/// focus.)
pub(super) fn drag_from_nothing(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: (i32, i32), told: i32, keys: u32, quiet: bool) {
    let (ctrl, shift) = (keys & MK_CONTROL != 0, keys & MK_SHIFT != 0);
    if single_selection(ctx, hwnd) {
        deselect_for_press(ctx, memory, hwnd);
        if is_window(ctx, hwnd) {
            notify_at(ctx, memory, hwnd, NM_CLICK, told, at);
        }
        return;
    }
    let refused = notify_hdr(ctx, memory, hwnd, LVN_MARQUEEBEGIN) != 0;
    if !is_window(ctx, hwnd) {
        return;
    }
    if quiet {
        deselect_all(ctx, memory, hwnd);
    } else if !(ctrl || shift) {
        deselect_for_press(ctx, memory, hwnd);
    }
    if !refused && is_window(ctx, hwnd) {
        let mark = with_list(ctx, hwnd, |list| list.mark);
        marquee(ctx, memory, hwnd, at, keys, mark);
        if !is_window(ctx, hwnd) {
            return;
        }
        notify_hdr(ctx, memory, hwnd, crate::win32::header::NM_RELEASEDCAPTURE);
    }
    if is_window(ctx, hwnd) {
        notify_at(ctx, memory, hwnd, NM_CLICK, told, at);
    }
}

/// Whether a drag from client point `at` on an item (LVM_HITTEST's
/// `flags` there) is a marquee: in version 5's report view with
/// LVS_EX_FULLROWSELECT, pressed in the first column off the item's
/// state image, image and label's text (LVHT_ONITEM alone), as Windows'
/// (#1541; lv1526 "rF" and "rICF" Lg and Pg, lv1541 "rF" L; on the text,
/// the image or in another column, and in version 6 everywhere,
/// LVN_BEGINDRAG).
pub(super) fn marquee_from_row(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, (x, y): (i32, i32), flags: u32) -> bool {
    let version_6 = ctx.shared.borrow().uxtheme.themed;
    if version_6 || view_of(ctx, hwnd) != LVS_REPORT || single_selection(ctx, hwnd) || flags != LVHT_ONITEM {
        return false;
    }
    with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_FULLROWSELECT != 0) && hit_test(ctx, memory, hwnd, x, y, true).1 == 0
}

/// A drag of the left button pressed at `at` on item `index`, with the
/// keys of `keys`, as Windows' list (#1541; lv1066.c rounds lv1526 and
/// lv1541, both versions). Without keys, the item selected as a click
/// selects it (before the drag) is asked once more to be selected and
/// focused ("1 3/3"), then LVN_BEGINDRAG; with Ctrl alone the focus is
/// moved to it, selected ("3 0/1", "1 3/0"), then LVN_BEGINDRAG.
/// `marquee_mark`: a marquee instead (`marquee_from_row`), with the
/// selection mark from before the press: LVN_MARQUEEBEGIN (after the
/// click's selection: without keys the item is selected first), the
/// marquee, NM_RELEASEDCAPTURE and NM_CLICK of the item.
pub(super) fn drag_from_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, at: (i32, i32), keys: u32, marquee_mark: Option<Option<usize>>) {
    let (ctrl, shift) = (keys & MK_CONTROL != 0, keys & MK_SHIFT != 0);
    if let Some(mark) = marquee_mark {
        if notify_hdr(ctx, memory, hwnd, LVN_MARQUEEBEGIN) == 0 && is_window(ctx, hwnd) {
            marquee(ctx, memory, hwnd, at, keys, mark);
            if !is_window(ctx, hwnd) {
                return;
            }
            notify_hdr(ctx, memory, hwnd, crate::win32::header::NM_RELEASEDCAPTURE);
        }
        user::set_focus(ctx, memory, hwnd);
        if is_window(ctx, hwnd) {
            notify_at(ctx, memory, hwnd, NM_CLICK, index as i32, at);
        }
        return;
    }
    let single = single_selection(ctx, hwnd);
    if ctrl && !shift && !single {
        move_focus(ctx, memory, hwnd, index, LVIS_SELECTED | LVIS_FOCUSED);
        if is_window(ctx, hwnd) {
            with_list(ctx, hwnd, |list| list.mark = Some(index));
            user::set_focus(ctx, memory, hwnd);
        }
    } else if !(ctrl || shift) || single {
        change_item(ctx, memory, hwnd, index, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    }
    if is_window(ctx, hwnd) {
        notify_at(ctx, memory, hwnd, LVN_BEGINDRAG, index as i32, at);
    }
}

/// Of the items in a marquee's frame, the one nearest its corner
/// `origin` (content coordinates; the first of those as near): each item
/// with its rectangle (left, top, right, bottom).
pub(super) fn nearest(items: &[(usize, (i32, i32, i32, i32))], origin: (i32, i32)) -> Option<usize> {
    let distance = |(left, top, right, bottom): (i32, i32, i32, i32)| {
        let dx = (left - origin.0).max(origin.0 - right).max(0) as i64;
        let dy = (top - origin.1).max(origin.1 - bottom).max(0) as i64;
        dx * dx + dy * dy
    };
    items.iter().min_by_key(|&&(_, rect)| distance(rect)).map(|&(i, _)| i)
}

/// A marquee dragged from client point `at`, with the keys of the press
/// (`keys`: MK_CONTROL, MK_SHIFT), as Windows' list follows it until the
/// button is let go (#764, #1541; lv1066.c round lv1541, both versions):
/// as its frame moves, the items it came to are selected, each asked even
/// when it is ("2 2/2"), with Ctrl toggled, and then those it left go
/// back (deselected; with Ctrl toggled back), each from the first. The
/// selection mark is `mark` (the one before the press) and, without
/// keys, the item of the frame nearest its corner while it holds any.
/// Held past the report view's rows it scrolls. The frame is drawn dotted
/// while it lasts.
pub(super) fn marquee(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: (i32, i32), keys: u32, mark: Option<usize>) {
    use crate::win32::listselect::{frame, marquee_changes, marquee_scroll};
    let origin = to_content(ctx, hwnd, at);
    let (ctrl, plain) = (keys & MK_CONTROL != 0, keys & (MK_CONTROL | MK_SHIFT) == 0);
    if plain {
        with_list(ctx, hwnd, |list| list.mark = mark);
    }
    let mut inside: Vec<usize> = Vec::new();
    let client_point = |ctx: &ApiContext, (x, y): (i32, i32)| {
        let shared = ctx.shared.borrow();
        let (cx, cy) = user::client_screen_origin(&shared.gui, hwnd);
        (x - cx, y - cy)
    };
    let mut point = client_point(ctx, ctx.shared.borrow().gui.cursor);
    let update = |ctx: &ApiContext, memory: &mut dyn GuestMemory, point: (i32, i32), inside: &mut Vec<usize>| {
        let (width, height) = client_size(ctx, hwnd);
        let clamped = (point.0.clamp(0, width), point.1.clamp(rows_top(ctx, hwnd), height));
        let frame = frame(origin, to_content(ctx, hwnd, clamped));
        let framed = marquee_items(ctx, memory, hwnd, frame);
        let new: Vec<usize> = framed.iter().map(|&(i, _)| i).collect();
        let changes = with_list(ctx, hwnd, |list| marquee_changes(inside, &new, ctrl, |i| list.items.state(i).unwrap_or(0) & LVIS_SELECTED != 0));
        let wanted: Vec<_> = changes.into_iter().map(|(i, select)| (i, if select { LVIS_SELECTED } else { 0 }, LVIS_SELECTED)).collect();
        set_states(ctx, memory, hwnd, &wanted);
        if plain {
            if let Some(near) = nearest(&framed, origin) {
                with_list(ctx, hwnd, |list| list.mark = Some(near));
            }
        }
        *inside = new;
        let drawn = to_client(ctx, hwnd, frame);
        with_list(ctx, hwnd, |list| list.marquee = Some(drawn));
        invalidate_control(ctx, hwnd);
    };
    update(ctx, memory, point, &mut inside);
    loop {
        match user::next_held(ctx, memory, MARQUEE_TICK_US, MSGF_COMMCTRL_DRAGSELECT) {
            user::Held::Move(x, y) => {
                point = client_point(ctx, (x, y));
                update(ctx, memory, point, &mut inside);
            }
            user::Held::Tick if view_of(ctx, hwnd) == LVS_REPORT => {
                let (shown, (_, height), header, row) = (visible_rows(ctx, hwnd), client_size(ctx, hwnd), rows_top(ctx, hwnd), row_height(ctx, hwnd));
                let scrolled = with_list(ctx, hwnd, |list| {
                    let top = marquee_scroll(list.top, shown, list.items.len(), point.1, (header, height), row);
                    core::mem::replace(&mut list.top, top) != top
                });
                if scrolled {
                    update(ctx, memory, point, &mut inside);
                }
            }
            user::Held::Tick => {}
            user::Held::Released => break,
        }
        if !is_window(ctx, hwnd) {
            return;
        }
    }
    with_list(ctx, hwnd, |list| list.marquee = None);
    invalidate_control(ctx, hwnd);
}

/// Draw the marquee's frame, dotted, over the items.
pub(super) fn paint_marquee(ctx: &ApiContext, hwnd: u32) {
    let Some(rect) = with_list(ctx, hwnd, |list| list.marquee) else { return };
    let mut shared = ctx.shared.borrow_mut();
    user::with_painter(&mut shared, hwnd, true, |p| {
        let colour = 0x000000;
        for x in rect.left..=rect.right {
            if (x + rect.top) % 2 == 0 {
                p.pixel(x, rect.top, colour);
                p.pixel(x, rect.bottom, colour);
            }
        }
        for y in rect.top..=rect.bottom {
            if (rect.left + y) % 2 == 0 {
                p.pixel(rect.left, y, colour);
                p.pixel(rect.right, y, colour);
            }
        }
    });
}

/// The most items a drag image shows.
const DRAG_IMAGE_ITEMS: usize = 64;

/// The SHDRAGIMAGE at `info`, whole (the drag source helper's, a 64-bit
/// program's may be above 4 GiB, Round 20 of #2028).
pub(super) fn shell_drag_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, info: u64) -> u32 {
    if info == 0 {
        return 0;
    }
    // (A virtual list's first rows of all those selected.)
    let selected: Vec<usize> = with_list(ctx, hwnd, |list| list.items.selected(DRAG_IMAGE_ITEMS));
    let parts: Vec<_> = selected.into_iter().flat_map(|index| drag_parts(ctx, memory, hwnd, index)).collect();
    let Some((bounds, pixels)) = drawn_pixels(ctx, memory, hwnd, &parts, DRAG_ALPHA) else { return 0 };
    // Where the pointer is in the image.
    let (cx, cy) = ctx.shared.borrow().gui.cursor;
    let (sx, sy) = user::client_screen_origin(&ctx.shared.borrow().gui, hwnd);
    let offset = ((cx - sx - bounds.left).clamp(0, bounds.width() - 1), (cy - sy - bounds.top).clamp(0, bounds.height() - 1));
    let premultiplied = pixels.iter().map(|&p| premultiply(p)).collect();
    let surface = crate::win32::gfx::Surface { width: bounds.width(), height: bounds.height(), bits_per_pixel: 32, pixels: premultiplied, alpha: true, drawn: None };
    let bitmap = crate::win32::gdi::insert_bitmap(ctx, surface);
    let size = u64::from(memory.ptr_size());
    for (at, value) in [(0, bounds.width()), (4, bounds.height()), (8, offset.0), (12, offset.1)] {
        let _ = memory.write_u32_at(info + at, value as u32);
    }
    let _ = memory.write_ptr_at(info + 16, u64::from(bitmap));
    let _ = memory.write_u32_at(info + 16 + size, 0xFFFF_FFFF);
    1
}

/// 0xAARRGGBB with straight alpha, premultiplied (a DIB's for AlphaBlend).
pub(super) fn premultiply(p: u32) -> u32 {
    let a = p >> 24;
    let ch = |shift: u32| ((p >> shift & 0xFF) * a / 255) << shift;
    a << 24 | ch(16) | ch(8) | ch(0)
}

/// LVM_CREATEDRAGIMAGE: an image list with item `index`'s image and
/// label as the list draws them (see-through around them), and its upper
/// left, in the list's client coordinates, at `at` (a POINT).
/// `at` whole: a 64-bit program's may be above 4 GiB (Round 20 of #2028).
pub(super) fn create_drag_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, at: u64) -> u32 {
    let parts = drag_parts(ctx, memory, hwnd, index);
    let Some((bounds, pixels)) = drawn_pixels(ctx, memory, hwnd, &parts, 0xFF) else { return 0 };
    let image = crate::win32::icon::IconImage { width: bounds.width(), height: bounds.height(), pixels: pixels.iter().map(|&p| (p >> 24 != 0).then_some(p & 0xFF_FFFF)).collect() };
    let mut list = crate::win32::commctrl::ImageList::new(bounds.width(), bounds.height(), 0x21, 1, 1);
    list.push(vec![image]);
    if at != 0 {
        let _ = memory.write_u32_at(at, bounds.left as u32);
        let _ = memory.write_u32_at(at + 4, bounds.top as u32);
    }
    crate::win32::commctrl::add_image_list(ctx, memory, list)
}
