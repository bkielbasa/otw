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

/// Version 5's check box in images `width` x `height`, other than 16 x
/// 16: the box from 2 to one short of the image's end either way, its
/// frame 2 thick and from images of 32 on an eighth of the width, the
/// mark the 16 x 16 one's stretched over the inside. (tv2354, "check
/// boxes", has where the box and its frame are in images of 24 and 32,
/// "2 |WWxxxxxxxxxxxxxxxxxxxxxxxxxxxxxW" and "6 |WWxxxxWWW...WWWxxxxW";
/// not their colours, the pixels at the frame's corners or the mark.)
fn sized_box(width: i32, height: i32, checked: bool) -> icon::IconImage {
    let frame = if width < 32 { 2 } else { width / 8 };
    let (inside_x, inside_y) = (2 + frame, 2 + frame);
    let (inside_w, inside_h) = ((width - 3 - 2 * frame).max(1), (height - 3 - 2 * frame).max(1));
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let boxed = x >= 2 && x < width - 1 && y >= 2 && y < height - 1;
            let inside = x >= inside_x && x < inside_x + inside_w && y >= inside_y && y < inside_y + inside_h;
            let mark = || BOX_V5_2.1[(4 + (y - inside_y) * 9 / inside_h) as usize].as_bytes()[(4 + (x - inside_x) * 9 / inside_w) as usize] == b'c';
            pixels.push(match (boxed, inside) {
                (false, _) => None,
                (true, false) => Some(0x808080),
                (true, true) => Some(if checked && mark() { 0x000000 } else { 0xFFFFFF }),
            });
        }
    }
    icon::IconImage { width, height, pixels }
}

/// The three state images a TVS_CHECKBOXES tree makes: none, unchecked,
/// checked; version 6's (`themed`, 13 x 13) or 5's, `size` each.
fn check_images(themed: bool, size: (i32, i32)) -> Vec<icon::IconImage> {
    let (unchecked, checked) = if themed {
        (picture(&BOX_V6_1.0, &BOX_V6_1.1), picture(&BOX_V6_2.0, &BOX_V6_2.1))
    } else if size != (CHECK_SLOT, CHECK_SLOT) {
        (sized_box(size.0, size.1, false), sized_box(size.0, size.1, true))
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

/// A TVS_CHECKBOXES tree without a state image list makes its own:
/// version 6's 13 x 13, version 5's as large as its images (16 x 16
/// without any).
pub(super) fn ensure_check_boxes(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if style(ctx, hwnd) & TVS_CHECKBOXES == 0 || with_tree(ctx, hwnd, |tree| tree.state_images != 0) {
        return;
    }
    let normal = with_tree(ctx, hwnd, |tree| tree.normal_images);
    let size = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&normal).map_or((CHECK_SLOT, CHECK_SLOT), |l| (l.width, l.height));
    let images = check_images(version6(ctx), size);
    let (width, height) = (images[0].width, images[0].height);
    let mut list = crate::win32::commctrl::ImageList::new(width, height, 0x1 | 0x18, 3, 1); // ILC_MASK | ILC_COLOR24
    list.push(images);
    let handle = crate::win32::commctrl::add_image_list(ctx, memory, list);
    with_tree(ctx, hwnd, |tree| {
        (tree.state_images, tree.own_states, tree.state_width, tree.root_boxed) = (handle, handle, width, true);
    });
}

/// The item of a tree that is never shown, the parent of its top items:
/// what version 6's notifications of its state name. (Windows names a
/// handle that is no item's and not TVI_ROOT.)
pub(super) const HIDDEN_ROOT: u32 = 0x7FFF_FFF0;

/// TVM_SETIMAGELIST gave a TVS_CHECKBOXES tree its images (`first`:
/// it had none before).
///
/// Windows Server 2025 and 2022, x86 and x64 (#2354;
/// `scripts/windows-oracle/tv2354.c`, "check boxes", runs 51931677757
/// and 51932768481, kept as `testdata/tv2354-windows.txt` and
/// `tv2354v6-windows.txt`):
///
/// * version 5 makes its check boxes anew, as large as the images,
///   whenever a tree without images is given some, in place of a list
///   of its own or of the program's ("boxes steps p,s16,n32": "after
///   images of 32: state images 32 x 32"; "s24,n16": 16 x 16); not for
///   later images ("n16,n32" stays 16 x 16, "n48,n32" 48 x 48) nor when
///   they are taken away ("n32,n0"). Its first paint makes them as
///   large as the images it has then ("n32,s0,p,n16": 32 x 32);
/// * version 6 makes its 13 x 13 ones when it is given images, or none,
///   and has no state images ("s0,n32"); a list it has stays ("p,s16,
///   n32": 16 x 16). The first time it makes them other than in a
///   paint, the parent hears TVN_ITEMCHANGINGW and TVN_ITEMCHANGEDW of
///   an item that is not the program's, "new 1060 old 60 lparam 0"
///   (`HIDDEN_ROOT`): once ("n32,s0,n16": none the second time).
///   Whether a paint that makes them tells it was not measured (the
///   probe keeps no notifications of a paint): here it does not.
pub(super) fn images_given(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, first: bool) {
    if style(ctx, hwnd) & TVS_CHECKBOXES == 0 {
        return;
    }
    if version6(ctx) {
        return check_boxes_made(ctx, memory, hwnd);
    }
    if first {
        with_tree(ctx, hwnd, |tree| tree.state_images = 0);
        ensure_check_boxes(ctx, memory, hwnd);
    }
}

/// Version 6's own check boxes, the parent told of the hidden item's
/// state the first time (`images_given`).
fn check_boxes_made(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let told = with_tree(ctx, hwnd, |tree| tree.root_boxed);
    ensure_check_boxes(ctx, memory, hwnd);
    if version6(ctx) && !told && with_tree(ctx, hwnd, |tree| tree.root_boxed) {
        for changing in [true, false] {
            item_change(ctx, memory, hwnd, HIDDEN_ROOT, (0x60, 0x1060), changing);
        }
    }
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

/// The style was given TVS_CHECKBOXES: the tree's own list (version 6
/// telling of its hidden item first: tv2354, "boxes order 3"), and
/// state image 1 for every item without one.
pub(super) fn check_boxes_added(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    check_boxes_made(ctx, memory, hwnd);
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
