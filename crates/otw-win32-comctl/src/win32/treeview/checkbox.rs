//! Check boxes (TVS_CHECKBOXES): the tree's own state images, toggling and the item-change notifications.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Check boxes (TVS_CHECKBOXES, #984) ──────────────────────────────────
//
// Windows Server 2025 and 2022, comctl32 version 5 and 6
// (`scripts/windows-oracle/tree984.c`, runs 50505602664, 50506224320
// and 50507401205, kept as `testdata/tree984-windows.txt` and
// `tree984v6-windows.txt`):
//
// * The tree makes a state image list of its own, three images (none,
//   unchecked, checked), 16 x 16 in version 5 and 13 x 13 in version 6,
//   at its first paint or when the style is added with SetWindowLong; not
//   when it is made or filled. A list the program set stays; with none
//   (TVM_SETIMAGELIST 0) the next paint makes another.
// * An item inserted without a state image gets state image 1, and so
//   does every item without one when the style is added.
// * A click on the box (TVHT_ONITEMSTATEICON) tells NM_CLICK and, unless
//   the parent answered it with nonzero, toggles the box without
//   selecting the item; the space bar toggles the selected item's after
//   TVN_KEYDOWN. 1 becomes 2, 2 becomes 1, 3 becomes 2; an item without a
//   state image keeps none. Version 6 first tells
//   NM_TVSTATEIMAGECHANGING (nonzero: no toggle).
// * Version 6 tells TVN_ITEMCHANGING and TVN_ITEMCHANGED round every
//   change of an item's state (TVM_SETITEM, a toggle, the selection's two
//   items, the style's state images; not TVIS_EXPANDED), in any tree;
//   TVN_ITEMCHANGING answered nonzero keeps the old state (but for the
//   selection, which goes on). Version 5 tells neither.
// * Version 5 draws a state image at the bottom of its row, version 6 in
//   the middle; version 6's boxes 3 into their 16 pixels, and a version
//   6 check box tree's hit test runs 3 to the right of the row's own
//   parts (TVHT_ONITEMINDENT 0..3, the button column 3..22).

/// The pixels a row keeps for a check box.
pub(super) const CHECK_SLOT: i32 = 16;

/// The check boxes' pictures: a palette and rows of letters ('a' the
/// palette's first colour, '.' no pixel). Version 5's as Windows' own
/// list holds them; version 6's (the theme's, edged with alpha) as they
/// come out on COLOR_WINDOW.
const BOX_V5_1: ([u32; 2], [&str; 16]) = (
    [0x808080, 0xFFFFFF],
    [
        "................",
        "................",
        "..aaaaaaaaaaaaa.",
        "..aaaaaaaaaaaaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aaaaaaaaaaaaa.",
        "..aaaaaaaaaaaaa.",
        "................",
    ],
);
const BOX_V5_2: ([u32; 3], [&str; 16]) = (
    [0x808080, 0xFFFFFF, 0x000000],
    [
        "................",
        "................",
        "..aaaaaaaaaaaaa.",
        "..aaaaaaaaaaaaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbcbaa.",
        "..aabbbbbbccbaa.",
        "..aabcbbbcccbaa.",
        "..aabccbcccbbaa.",
        "..aabcccccbbbaa.",
        "..aabbcccbbbbaa.",
        "..aabbbcbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aaaaaaaaaaaaa.",
        "..aaaaaaaaaaaaa.",
        "................",
    ],
);
const BOX_V6_1: ([u32; 10], [&str; 13]) = (
    [0x989898, 0x666666, 0x626262, 0x8F8F8F, 0x8E8E8E, 0x999999, 0xEAEAEA, 0xF3F3F3, 0xE1E1E1, 0x656565],
    [
        ".abcccccccbd.",
        "efghhhhhhhiaa",
        "bihhhhhhhhhgb",
        "chhhhhhhhhhhc",
        "chhhhhhhhhhhc",
        "chhhhhhhhhhhc",
        "chhhhhhhhhhhc",
        "chhhhhhhhhhhc",
        "chhhhhhhhhhhc",
        "chhhhhhhhhhhc",
        "bghhhhhhhhhib",
        "aaihhhhhhhgae",
        ".djcccccccja.",
    ],
);
const BOX_V6_2: ([u32; 16], [&str; 13]) = (
    [0x7F97AD, 0x1063B2, 0x005FB8, 0x708EAA, 0x6F8DAA, 0x8098AE, 0x1063B1, 0x5F9BD3, 0xA0C3E5, 0x5F9BD2, 0x5091CE, 0x609BD3, 0x9FC3E4, 0xDFEBF6, 0x1069BC, 0x8097AE],
    [
        ".abcccccccbd.",
        "ecccccccccccf",
        "bcccccccccccg",
        "ccccccccccccc",
        "ccccccccchccc",
        "ccccccccijccc",
        "ccckcccijcccc",
        "ccclmcijccccc",
        "cccclnjcccccc",
        "cccccoccccccc",
        "bcccccccccccg",
        "fcccccccccccd",
        ".dbcccccccbp.",
    ],
);

/// A picture of letters as an image.
fn picture(palette: &[u32], rows: &[&str]) -> icon::IconImage {
    let width = rows.first().map_or(0, |r| r.len()) as i32;
    let pixels = rows.iter().flat_map(|row| row.bytes().map(|b| (b != b'.').then(|| palette[(b - b'a') as usize]))).collect();
    icon::IconImage { width, height: rows.len() as i32, pixels }
}

/// The three state images a TVS_CHECKBOXES tree makes: none, unchecked,
/// checked; version 6's (`themed`) or 5's.
fn check_images(themed: bool) -> Vec<icon::IconImage> {
    let (unchecked, checked) = if themed {
        (picture(&BOX_V6_1.0, &BOX_V6_1.1), picture(&BOX_V6_2.0, &BOX_V6_2.1))
    } else {
        (picture(&BOX_V5_1.0, &BOX_V5_1.1), picture(&BOX_V5_2.0, &BOX_V5_2.1))
    };
    let blank = icon::IconImage { width: unchecked.width, height: unchecked.height, pixels: vec![None; unchecked.pixels.len()] };
    vec![blank, unchecked, checked]
}

/// No horizontal scroll bar.
pub(super) const TVS_NOHSCROLL: u32 = 0x8000;

/// Whether the program is a comctl32 version 6 one.
pub(super) fn version6(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().uxtheme.themed
}

/// A TVS_CHECKBOXES tree without a state image list makes its own.
pub(super) fn ensure_check_boxes(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if style(ctx, hwnd) & TVS_CHECKBOXES == 0 || with_tree(ctx, hwnd, |tree| tree.state_images != 0) {
        return;
    }
    let images = check_images(version6(ctx));
    let side = images[0].width;
    let mut list = crate::win32::commctrl::ImageList::new(side, side, 0x1 | 0x18, 3, 1); // ILC_MASK | ILC_COLOR24
    list.push(images);
    let handle = crate::win32::commctrl::add_image_list(ctx, memory, list);
    with_tree(ctx, hwnd, |tree| {
        (tree.state_images, tree.own_states, tree.state_width) = (handle, handle, side);
    });
}

/// Send the parent WM_NOTIFY `code` in a block of `size` bytes, its
/// NMHDR filled and the rest by `fill`; its answer.
pub(super) fn notify_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, size: u32, fill: impl FnOnce(&mut dyn GuestMemory, u32, u32)) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) => (window.parent, window.id),
        None => return 0,
    };
    if parent == 0 {
        return 0;
    }
    let block = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
    let _ = memory.write_bytes(block, &vec![0; size as usize]);
    let header = View::new(memory, &NMHDR, block);
    for (index, value) in [hwnd, id, code].into_iter().enumerate() {
        header.set(memory, index, value);
    }
    let after = NMHDR.size(memory.ptr_size() == 8);
    fill(memory, block, after);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
    result
}

/// TVN_ITEMCHANGING (`changing`) or TVN_ITEMCHANGED: NMTVITEMCHANGE
/// { NMHDR, uChanged TVIF_STATE, hItem, uStateNew, uStateOld, lParam }.
fn item_change(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32, (old, new): (u32, u32), changing: bool) -> u32 {
    // The W codes whatever the parent: an ANSI one hears them too
    // (#2305; tv2222 version 6, whose parent is made by CreateWindowExA
    // and answers WM_NOTIFYFORMAT NFR_ANSI: "notify tree
    // TVN_ITEMCHANGINGW changed 8 item child2 new 2 old 0 lparam 302"
    // between TVN_SELCHANGINGA and TVN_SELCHANGEDA).
    let code = if changing { TVN_ITEMCHANGINGW } else { TVN_ITEMCHANGEDW };
    let lparam = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).map_or(0, |i| i.lparam));
    let x64 = memory.ptr_size() == 8;
    notify_with(ctx, memory, hwnd, code, if x64 { 56 } else { 32 }, |memory, block, at| {
        let item = if x64 { at + 8 } else { at + 4 };
        let _ = memory.write_u32(block + at, TVIF_STATE);
        let _ = memory.write_ptr(block + item, u64::from(handle));
        let after = item + memory.ptr_size();
        let _ = memory.write_u32(block + after, new);
        let _ = memory.write_u32(block + after + 4, old);
        let _ = memory.write_ptr(block + after + 8, lparam);
    })
}

/// Give an item `new` for its state as Windows does: version 6 asks the
/// parent first (TVN_ITEMCHANGING; nonzero keeps the old one unless
/// `insist`) and tells it after (TVN_ITEMCHANGED). Whether it changed.
pub(super) fn change_state(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32, new: u32, insist: bool) -> bool {
    let Some(old) = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).map(|i| i.state)) else {
        return false;
    };
    if old == new {
        return false;
    }
    let v6 = version6(ctx);
    if v6 && item_change(ctx, memory, hwnd, handle, (old, new), true) != 0 && !insist {
        return false;
    }
    with_tree(ctx, hwnd, |tree| {
        if let Some(item) = tree.items.get_mut(&handle) {
            item.state = new;
        }
    });
    if v6 {
        item_change(ctx, memory, hwnd, handle, (old, new), false);
    }
    // Its row (#1020); all of it when the rows below move.
    if (old ^ new) & TVIS_EXPANDED != 0 {
        invalidate(ctx, hwnd);
    } else {
        invalidate_item(ctx, hwnd, handle);
    }
    true
}

/// The state image a check box toggles to: 1 to 2, 2 to 1, 3 to 2.
pub(super) fn toggled(index: u32) -> u32 {
    index % 2 + 1
}

/// Toggle an item's check box (a click on it, the space bar): version 6
/// asks NM_TVSTATEIMAGECHANGING { NMHDR, hti, iOldStateImageIndex,
/// iNewStateImageIndex } first.
pub(super) fn toggle(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32) {
    if style(ctx, hwnd) & TVS_CHECKBOXES == 0 {
        return;
    }
    let Some(state) = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).map(|i| i.state)) else {
        return;
    };
    let index = (state >> 12) & 0xF;
    if index == 0 {
        return;
    }
    let to = toggled(index);
    if version6(ctx) {
        let x64 = memory.ptr_size() == 8;
        let answer = notify_with(ctx, memory, hwnd, NM_TVSTATEIMAGECHANGING, if x64 { 40 } else { 24 }, |memory, block, at| {
            let _ = memory.write_ptr(block + at, u64::from(handle));
            let after = at + memory.ptr_size();
            let _ = memory.write_u32(block + after, index);
            let _ = memory.write_u32(block + after + 4, to);
        });
        if answer != 0 {
            return;
        }
    }
    change_state(ctx, memory, hwnd, handle, (state & !0xF000) | to << 12, false);
}

/// The style was given TVS_CHECKBOXES: the tree's own list, and state
/// image 1 for every item without one.
pub(super) fn check_boxes_added(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    ensure_check_boxes(ctx, memory, hwnd);
    let items = with_tree(ctx, hwnd, |tree| {
        let mut all: Vec<(u32, u32)> = tree.items.iter().map(|(&h, i)| (h, i.state)).collect();
        all.sort_unstable();
        all
    });
    for (handle, state) in items {
        if state & 0xF000 == 0 {
            change_state(ctx, memory, hwnd, handle, state | 0x1000, true);
        }
    }
}
