//! TB_ADDBITMAP: a toolbar's images from bitmaps.
//!
//! What Windows does with a bitmap of the program's (#2554, measured:
//! `scripts/windows-oracle/npp2554.c`, run 52387855603, Windows Server
//! 2022 and 2025, comctl32 versions 5 and 6 alike):
//!
//! - as many images are added as the bitmap is images wide, at least as
//!   many as the message says; the answer counts only those it says (10
//!   x 5 with a count of 1 for images of 5 x 5 adds two, and the next
//!   bitmap's answer is 1);
//! - what the bitmap does not cover of an image, 4 x 4 of 5 x 5, is see
//!   through, and so is each pixel of the button face's colour. Another
//!   grey is drawn: only a resource's 0xC0C0C0 is made the face's;
//! - version 6 draws a bitmap of 32 bits by its alpha, if it has any
//!   (LoadImage's keeps it: Notepad++'s "open" and "folder" pictures);
//! - no bitmap (NULL, a resource that is not there) adds no image, but
//!   the answers count it. Notepad++ adds one for each separator, whose
//!   buttons' images are numbered without them;
//! - the same bitmap (hInst and nID) again, with no larger a count, adds
//!   nothing and answers its first image, whatever TB_SETBITMAPSIZE came
//!   between.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A bitmap TB_ADDBITMAP was given: its hInst and nID, the count, and
/// what it answered.
#[derive(Clone, Debug)]
pub(super) struct Added {
    instance: u32,
    id: u32,
    count: u32,
    first: u32,
}

/// The first `count` images of a bitmap.
fn images_of(surface: &Surface, (bw, bh): (i32, i32), count: usize, hidden: impl Fn(Rgb) -> bool) -> Vec<ListImage> {
    (0..count as i32)
        .map(|index| {
            let points = (0..bh).flat_map(|y| (0..bw).map(move |x| (index * bw + x, y)));
            let pixels = points.map(|(x, y)| surface.get(x, y).filter(|&colour| !hidden(colour))).collect();
            IconImage { width: bw, height: bh, pixels }.into()
        })
        .collect()
}

/// TB_ADDBITMAP(`count`, the TBADDBITMAP at `info`).
pub(super) fn add_bitmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, count: u32, info: u64) -> u32 {
    // TBADDBITMAP: hInst, nID (both pointer-sized), at its whole address
    // (a 64-bit program's may be above 4 GiB, #2028).
    let size = u64::from(memory.ptr_size());
    let instance = memory.read_ptr_at(info).unwrap_or(0);
    let instance = if instance == u64::MAX { u32::MAX } else { crate::win32::vmem::images::internal_address(ctx, memory, instance) };
    let id = memory.read_ptr_at(info + size).unwrap_or(0) as u32;
    // HINST_COMMCTRL's standard images make the images 16 x 16 (the
    // small ones: IDB_STD_SMALL_COLOR, IDB_VIEW_SMALL_COLOR,
    // IDB_HIST_SMALL_COLOR, 2) or 24 x 24 (the large ones, each a small
    // one's number and 1) as TB_SETBITMAPSIZE does, whatever size it or
    // an image list gave before, and whatever the toolbar's list holds
    // already: the list keeps its size and takes the strip cut at its
    // own width. Windows Server 2022 and 2025, comctl32 versions 5 and
    // 6 (#1040, tb1040.c, run 50547136013; #1086, tb1086.c, run
    // 50801590477): after TB_SETBITMAPSIZE 20 x 10, 8 x 8 or 32 x 32 the
    // small ones make buttons 23 x 22, a TBSTYLE_LIST toolbar's 47, 35
    // and 59 x 22, and the list 16 x 16; the large ones 31 x 30 (51 and
    // 67 x 30 after 16 and 32) and the list 24 x 24. The large standard
    // ones after the small leave a list of 16 x 16 with 37 images (15,
    // and 360 pixels of 16), the small after the large one of 24 x 24
    // with 25.
    let commctrl = instance == u32::MAX;
    let standard = (commctrl && matches!(id, 0..=5 | 8 | 9)).then(|| (if id & 1 == 0 { 16 } else { 24 }, [15, 12, 5][id as usize / 4]));
    if let Some((side, _)) = standard {
        set_bitmap_size(ctx, memory, hwnd, (side, side));
    }
    if !commctrl {
        let known = with_toolbar(ctx, hwnd, |t| t.added_bitmaps.iter().find(|b| (b.instance, b.id) == (instance, id) && b.count >= count).map(|b| b.first));
        if let Some(first) = known {
            return first;
        }
    }
    let (bw, bh) = with_toolbar(ctx, hwnd, |t| t.bitmap_size);
    let list = with_toolbar(ctx, hwnd, |t| if t.image_list != 0 { t.image_list } else { t.own_list });
    let list = if list != 0 {
        list
    } else {
        let list = new_image_list(ctx, memory, bw, bh);
        with_toolbar(ctx, hwnd, |t| t.own_list = list);
        list
    };
    let (held, bw, bh) = ctx.shared.borrow().ext.get::<ImageLists>().get(&list).map(|l| (l.images.len(), l.width, l.height)).unwrap_or((0, bw, bh));
    let count = match standard {
        Some((side, images)) if side != bw && bw > 0 => (images * side / bw) as u32,
        _ => count,
    };
    let bitmap = match instance {
        u32::MAX => 0,
        0 => id,
        _ => crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName("LoadBitmapA".into()), &[instance, id], 0).map_or(0, |o| o.value),
    };
    let surface = gdi::bitmap_pixels(ctx, memory, bitmap);
    let adding = match &surface {
        Some(surface) => (surface.width / bw.max(1)).max(0) as usize,
        None => 0,
    };
    let adding = if surface.is_some() || commctrl { adding.max(count as usize) } else { 0 };
    if list == 0 || !images_fit(bw, bh, held.saturating_add(adding.max(count as usize))) {
        return u32::MAX;
    }
    let face = sys_color(15);
    // The list as one of 32 bits, which the toolbar's own is.
    let deep = ImageList::new(bw, bh, ILC_COLOR32 | ILC_MASK, 0, 4);
    let by_alpha = gdi::bitmap_argb(ctx, memory, bitmap).and_then(|argb| split_by_alpha(&deep, &argb, crate::win32::uxtheme::themed(ctx), None, Some(face)));
    let mut images = match (by_alpha, &surface) {
        (Some(images), _) => images,
        (None, Some(surface)) => images_of(surface, (bw, bh), adding, |colour| colour == face || (instance != 0 && colour == 0xC0C0C0)),
        // HINST_COMMCTRL's standard bitmaps: blank buttons.
        (None, None) => Vec::new(),
    };
    images.resize(adding, deep.blank());
    if !images.is_empty() {
        if let Some(l) = ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&list) {
            l.push(images);
        }
    }
    with_toolbar(ctx, hwnd, |t| {
        let first = t.added_images;
        t.added_images = first.saturating_add(count);
        t.added_bitmaps.push(Added { instance, id, count, first });
        first
    })
}
