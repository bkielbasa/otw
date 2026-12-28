//! The image dragged (ImageList_BeginDrag to ImageList_EndDrag) as
//! ImageList_GetDragImage tells it, ImageList_GetFlags and the colour table
//! of a list (ordinal 390).
//!
//! As measured (cc2263.c "image"): the drag has a list of its own with one
//! image, where the last ImageList_DragEnter or ImageList_DragMove between
//! it and ImageList_DragLeave put it (kept from one drag to the next). One
//! drag at a time. ImageList_SetDragCursorImage puts another image over the
//! one the drag began with; in version 6 the image and the hot spot grow
//! with what lies outside, version 5 refuses any place but 0,0.
//!
//! Not as Windows: the image is not drawn on the screen.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{api, int, result, version_6};
use crate::win32::{
    commctrl::{add_image_list, ImageList, ImageLists},
    imagelist_stream, ApiContext, GuestMemory,
};

/// The colour depth's bits of a list's flags, and the depth of a list made
/// without one.
const DEPTH: u32 = 0xFE;
const ILC_COLOR4: u32 = 0x4;

/// A process's drag.
#[derive(Default)]
pub(super) struct Drag {
    now: Option<Dragged>,
    /// Where it is, and whether it follows ImageList_DragMove.
    position: (i32, i32),
    entered: bool,
}

struct Dragged {
    /// The image it began with, and the one shown.
    first: u32,
    shown: u32,
    hot_spot: (i32, i32),
    first_hot_spot: (i32, i32),
}

/// A list the program gives. (One above 4 GiB is none of OTW's.)
fn list(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

fn destroy(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: u32) {
    api(ctx, memory, "COMCTL32.dll", "ImageList_Destroy", &[list]);
}

/// The image list `from`'s image `index` in a list of its own; an empty
/// image for one that is not there.
fn single(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: u32, index: i32) -> u32 {
    let one = ctx.shared.borrow().ext.get::<ImageLists>().get(&from).map(|list| {
        let image = usize::try_from(index).ok().and_then(|index| list.images.get(index).cloned()).unwrap_or_else(|| list.blank());
        let mut one = ImageList::new(list.width, list.height, list.flags, 1, 1);
        one.push(vec![image]);
        one
    });
    one.map_or(0, |one| add_image_list(ctx, memory, one))
}

fn has_image(ctx: &ApiContext, list: u32, index: i32) -> bool {
    let shared = ctx.shared.borrow();
    let images = shared.ext.get::<ImageLists>().get(&list).map_or(0, |list| list.images.len());
    usize::try_from(index).is_ok_and(|index| index < images)
}

fn begin(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: u32, index: i32, hot_spot: (i32, i32)) -> bool {
    if ctx.shared.borrow().ext.get::<Drag>().now.is_some() || version_6(ctx) && !has_image(ctx, from, index) {
        return false;
    }
    let first = single(ctx, memory, from, index);
    if first == 0 {
        return false;
    }
    ctx.shared.borrow_mut().ext.get_mut::<Drag>().now = Some(Dragged { first, shown: first, hot_spot, first_hot_spot: hot_spot });
    true
}

fn end(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let dragged = {
        let mut shared = ctx.shared.borrow_mut();
        let drag = shared.ext.get_mut::<Drag>();
        drag.entered = false;
        drag.now.take()
    };
    if let Some(dragged) = dragged {
        destroy(ctx, memory, dragged.first);
        if dragged.shown != dragged.first {
            destroy(ctx, memory, dragged.shown);
        }
    }
}

fn set_cursor(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: u32, index: i32, (dx, dy): (i32, i32)) -> bool {
    let version_6 = version_6(ctx);
    let before = ctx.shared.borrow().ext.get::<Drag>().now.as_ref().map(|dragged| (dragged.first, dragged.shown, dragged.first_hot_spot));
    let Some((first, shown, (x, y))) = before else { return false };
    if !ctx.shared.borrow().ext.get::<ImageLists>().contains_key(&from) {
        return false;
    }
    let merged = if has_image(ctx, from, index) {
        if !version_6 && (dx, dy) != (0, 0) {
            return false;
        }
        api(ctx, memory, "COMCTL32.dll", "ImageList_Merge", &[first, 0, from, index as u32, dx as u32, dy as u32])
    } else if version_6 {
        0
    } else {
        // (Version 5 goes back to the image alone.)
        first
    };
    if merged == 0 {
        return false;
    }
    if let Some(dragged) = &mut ctx.shared.borrow_mut().ext.get_mut::<Drag>().now {
        dragged.shown = merged;
        dragged.hot_spot = (x.saturating_sub(dx.min(0)), y.saturating_sub(dy.min(0)));
    }
    if shown != first {
        destroy(ctx, memory, shown);
    }
    true
}

fn image(ctx: &ApiContext, memory: &mut dyn GuestMemory, position_out: u64, hot_spot_out: u64) -> u32 {
    let found = {
        let shared = ctx.shared.borrow();
        let drag = shared.ext.get::<Drag>();
        drag.now.as_ref().map(|dragged| (dragged.shown, drag.position, dragged.hot_spot))
    };
    let Some((shown, position, hot_spot)) = found else { return 0 };
    for (out, (x, y)) in [(position_out, position), (hot_spot_out, hot_spot)] {
        if out != 0 {
            let _ = memory.write_bytes_at(out, &[x.to_le_bytes(), y.to_le_bytes()].concat());
        }
    }
    shown
}

/// Ordinal 390 (list, first, count, RGBQUADs): how many colours of the
/// list's table were set, 0 for a list of more than 8 bits a pixel, -1 for
/// none. The images added afterwards get the table's colours. (On Windows
/// those already there change with it too.)
fn set_colours(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: u32, first: u32, count: u32, colours: u64) -> i32 {
    let Some(bits) = ctx.shared.borrow().ext.get::<ImageLists>().get(&from).map(|list| imagelist_stream::depth(list.flags)) else { return -1 };
    let size = if bits <= 8 { 1u32 << bits } else { 0 };
    let count = count.min(size.saturating_sub(first)) as usize;
    let Some(bytes) = memory.read_bytes_at(colours, 4 * count).filter(|_| count > 0) else { return 0 };
    let first = first as usize;
    if let Some(list) = ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&from) {
        let table = list.table.get_or_insert_with(|| imagelist_stream::default_table(size as usize));
        for (slot, quad) in table[first..first + count].iter_mut().zip(bytes.chunks_exact(4)) {
            *slot = u32::from_le_bytes([quad[0], quad[1], quad[2], 0]);
        }
    }
    count as i32
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        "ImageList_SetColorTable" => result(set_colours(ctx, memory, list(a[0]), a[1] as u32, a[2] as u32, a[3])),
        "ImageList_GetFlags" => {
            let flags = ctx.shared.borrow().ext.get::<ImageLists>().get(&list(a[0])).map(|list| list.flags);
            flags.map_or(0, |flags| u64::from(if flags & DEPTH == 0 { flags | ILC_COLOR4 } else { flags }))
        }
        "ImageList_BeginDrag" => u64::from(begin(ctx, memory, list(a[0]), int(a[1]), (int(a[2]), int(a[3])))),
        "ImageList_EndDrag" => {
            end(ctx, memory);
            0
        }
        // (window, x, y)
        "ImageList_DragEnter" => {
            let mut shared = ctx.shared.borrow_mut();
            let drag = shared.ext.get_mut::<Drag>();
            if drag.now.is_some() {
                drag.entered = true;
                drag.position = (int(a[1]), int(a[2]));
            }
            u64::from(drag.now.is_some())
        }
        "ImageList_DragMove" => {
            let version_6 = version_6(ctx);
            let mut shared = ctx.shared.borrow_mut();
            let drag = shared.ext.get_mut::<Drag>();
            let moves = drag.now.is_some() && drag.entered;
            if moves {
                drag.position = (int(a[0]), int(a[1]));
            }
            u64::from(moves || drag.now.is_some() && !version_6)
        }
        "ImageList_DragLeave" => {
            ctx.shared.borrow_mut().ext.get_mut::<Drag>().entered = false;
            1
        }
        "ImageList_GetDragImage" => image(ctx, memory, a[0], a[1]).into(),
        "ImageList_SetDragCursorImage" => u64::from(set_cursor(ctx, memory, list(a[0]), int(a[1]), (int(a[2]), int(a[3])))),
        _ => return None,
    })
}
