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

/// The items a marquee's frame (content coordinates) touches, in order,
/// as Wine's iterator_frameditems_absolute: the report view's rows it
/// spans left of the columns' end; the icon views' items whose cells it
/// overlaps.
fn marquee_items(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, frame: (i32, i32, i32, i32)) -> Vec<usize> {
    use crate::win32::listselect::{overlaps, report_rows_in};
    let view = view_of(ctx, hwnd);
    if view == LVS_REPORT {
        let (columns, count) = with_list(ctx, hwnd, |list| (list.columns.iter().map(|c| c.1).collect::<Vec<i32>>(), list.items.len()));
        let width = if columns.is_empty() { client_size(ctx, hwnd).0 } else { columns.iter().sum() };
        return report_rows_in(frame, row_height(ctx, hwnd), count, width).collect();
    }
    let font = ListFont::of(ctx, hwnd);
    let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    (0..widths.len()).filter(|&i| {
        let cell = layout.cell_of(i);
        overlaps((cell.left, cell.top, cell.right, cell.bottom), frame)
    }).collect()
}

/// A marquee dragged from client point `at` (pressed on no item), as
/// Windows' list follows it until the button is let go (Wine's
/// LISTVIEW_MouseMove, LISTVIEW_MarqueeHighlight, LISTVIEW_ScrollTimer):
/// the items its frame touches are selected (with Ctrl, toggled), those
/// it leaves go back; held past the report view's rows it scrolls. The
/// frame is drawn dotted while it lasts.
pub(super) fn marquee(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: (i32, i32)) {
    use crate::win32::listselect::{frame, marquee_changes, marquee_scroll};
    let origin = to_content(ctx, hwnd, at);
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
        let new = marquee_items(ctx, memory, hwnd, frame);
        let ctrl = ctx.shared.borrow().gui.keys[0x11] & 0x80 != 0;
        let changes = with_list(ctx, hwnd, |list| marquee_changes(inside, &new, ctrl, |i| list.items.state(i).unwrap_or(0) & LVIS_SELECTED != 0));
        let wanted: Vec<_> = changes.into_iter().map(|(i, select)| (i, if select { LVIS_SELECTED } else { 0 }, LVIS_SELECTED)).collect();
        set_states(ctx, memory, hwnd, &wanted);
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

pub(super) fn shell_drag_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, info: u32) -> u32 {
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
    let size = memory.ptr_size();
    for (at, value) in [(0, bounds.width()), (4, bounds.height()), (8, offset.0), (12, offset.1)] {
        let _ = memory.write_u32(info + at, value as u32);
    }
    let _ = memory.write_ptr(info + 16, u64::from(bitmap));
    let _ = memory.write_u32(info + 16 + size, 0xFFFF_FFFF);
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
pub(super) fn create_drag_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, at: u32) -> u32 {
    let parts = drag_parts(ctx, memory, hwnd, index);
    let Some((bounds, pixels)) = drawn_pixels(ctx, memory, hwnd, &parts, 0xFF) else { return 0 };
    let image = crate::win32::icon::IconImage { width: bounds.width(), height: bounds.height(), pixels: pixels.iter().map(|&p| (p >> 24 != 0).then_some(p & 0xFF_FFFF)).collect() };
    let mut list = crate::win32::commctrl::ImageList::new(bounds.width(), bounds.height(), 0x21, 1, 1);
    list.push(vec![image]);
    if at != 0 {
        let _ = memory.write_u32(at, bounds.left as u32);
        let _ = memory.write_u32(at + 4, bounds.top as u32);
    }
    crate::win32::commctrl::add_image_list(ctx, list)
}
