//! Where a tree's rows lie: the visible rows, their heights and widths, hit testing and the scroll bars.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The rows on screen: (item, depth), expanded children included.
pub(super) fn rows(tree: &TreeView) -> Vec<(u32, i32)> {
    fn walk(tree: &TreeView, items: &[u32], depth: i32, out: &mut Vec<(u32, i32)>) {
        for &handle in items {
            out.push((handle, depth));
            if let Some(item) = tree.items.get(&handle) {
                if item.state & TVIS_EXPANDED != 0 {
                    walk(tree, &item.children, depth + 1, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(tree, &tree.roots, 0, &mut out);
    out
}

/// Whether the top items have lines and buttons too: TVS_LINESATROOT
/// with TVS_HASLINES or TVS_HASBUTTONS (Wine's "lar").
pub(super) fn lines_at_root(style: u32) -> bool {
    style & TVS_LINESATROOT != 0 && style & (TVS_HASLINES | TVS_HASBUTTONS) != 0
}

/// Where a row's parts start: (button, state image, image, text). The
/// button's column (its lines, its button) is `indent` wide and ends
/// where the row's own parts start: the state image as wide as its
/// list's images, the image 3 more than its list's, then the label.
///
/// Windows Server 2022 and 2025, comctl32 version 5
/// (`scripts/windows-oracle/tabs917.c`, run 50482346371, kept as
/// `testdata/tabs917-windows.txt`): the first row's label rectangle
/// (TVM_GETITEMRECT) starts at 0 with no style and at 19 with
/// TVS_HASLINES | TVS_LINESATROOT; with an image list of 16 x 16 at 19
/// and 38, with a state image list of 16 at 16 and 35, of 13 and images
/// of 16 at 32 and 51, with images of 32 (the indent 35) at 35 and 70.
/// A TVS_CHECKBOXES tree keeps 16 for its check box whether or not the
/// program set a state image list (#970: "TVS_HASLINES | TVS_LINESATROOT
/// | TVS_HASBUTTONS | TVS_CHECKBOXES", the label at 35, the check box's
/// TVHT_ONITEMSTATEICON from 19).
///
/// Version 6 starts every row 3 further right (#2305; tv2222 and
/// tv2305, run 51851142525 and the "layout" section's: the first label
/// at 22 where version 5 has it at 19, with images at 41 for 38, a child's
/// at 60 for 57; TVM_HITTEST along the row "0:8 3:10 22:2 41:4" for
/// version 5's "0:10 19:2 38:4"), and its own check boxes are 13 wide.
pub(super) fn layout(tree: &TreeView, style: u32, depth: i32) -> (i32, i32, i32, i32) {
    let root_offset = i32::from(lines_at_root(style));
    // (Scrolled sideways, the rows start left of the client area, #899.)
    // (Version 6 with an indent narrower than its images: every row as
    // much further right, #2354; tv2354, "indents", images of 16 and an
    // indent of 5: "root text 33", 3 + 11 + 16 + 3, the child's at 38.)
    let narrow = if tree.v6 && tree.normal_images != 0 { (tree.image_width - tree.indent).max(0) } else { 0 };
    let base = (depth + root_offset) * tree.indent - tree.left + if tree.v6 { V6_MARGIN + narrow } else { 0 };
    let button = base - tree.indent;
    let width = |known: i32| if known > 0 { known } else { 16 };
    let mut x = base;
    let state = x;
    if tree.state_images != 0 || style & TVS_CHECKBOXES != 0 {
        x += state_slot(tree, style);
    }
    let image = x;
    if tree.normal_images != 0 {
        x += width(tree.image_width) + 3;
    }
    (button, state, image, x)
}

/// What version 6 leaves free left of every row.
pub(super) const V6_MARGIN: i32 = 3;

/// The width a row keeps for its state image: its list's images', also
/// a TVS_CHECKBOXES tree's own check boxes' (version 6's are 13 wide
/// after its margin of 3, #984; version 5's 16 or as wide as its
/// images, #2354: tv2354, "boxes style 0 images 32 x 32", "root text 67
/// 0 96 32"), and 16 while it has none yet.
pub(super) fn state_slot(tree: &TreeView, style: u32) -> i32 {
    let own = tree.state_images == 0 || tree.state_images == tree.own_states;
    if style & TVS_CHECKBOXES != 0 && own {
        if tree.v6 {
            CHECK_SLOT - V6_MARGIN
        } else if tree.state_images != 0 && tree.state_width > 0 {
            tree.state_width
        } else {
            CHECK_SLOT
        }
    } else if tree.state_width > 0 {
        tree.state_width
    } else {
        CHECK_SLOT
    }
}

/// The height of every row (#533): what TVM_SETITEMHEIGHT gave, else
/// the font's and the images' as Windows makes it. The state images'
/// height is not in it (#2354; tv2354, "boxes steps", version 5 with
/// check boxes of 48 and images of 32 "height 32", of 32 and images of
/// 16 "height 18"; version 6 with a state list of 24 and images of 16
/// "height 18". A tree with state images and no others was not
/// measured: there their height still counts, as before).
pub(super) fn item_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    let (set, lists) = with_tree(ctx, hwnd, |tree| (tree.item_height, if tree.normal_images != 0 { [tree.normal_images, 0] } else { [0, tree.state_images] }));
    if set > 0 {
        return set;
    }
    let image = {
        let shared = ctx.shared.borrow();
        let known = shared.ext.get::<crate::win32::commctrl::ImageLists>();
        lists.iter().filter(|&&list| list != 0).filter_map(|list| known.get(list).map(|l| l.height)).max().unwrap_or(0)
    };
    ListFont::of(ctx, hwnd).tree_item_height(image, style(ctx, hwnd) & TVS_NONEVENHEIGHT == 0)
}

/// The rows that fit in the window, at least one.
pub(super) fn rows_that_fit(ctx: &ApiContext, hwnd: u32) -> usize {
    (client_size(ctx, hwnd).1 / item_height(ctx, hwnd)).max(1) as usize
}

pub(super) fn invalidate(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

/// Invalidate an item's row alone: its whole width, cut at the client
/// area (#1020). Nothing for an item in a collapsed branch. Windows
/// Server 2025 and 2022, comctl32 5 and 6 (`draw1013.c`, run
/// 50516098386, "tree": GetUpdateRgn right after TVM_SETITEM): a shown
/// row's text, image, lParam or state "0,18..133,36" in a 150 wide
/// tree with its vertical bar, the row partly below the window
/// "0,54..133,60", a hidden item's nothing.
pub(super) fn invalidate_item(ctx: &ApiContext, hwnd: u32, handle: u32) {
    let row_height = item_height(ctx, hwnd);
    let Some(row) = with_tree(ctx, hwnd, |tree| rows(tree).iter().position(|r| r.0 == handle).map(|row| row as i32 - tree.top as i32)) else {
        return;
    };
    let (width, _) = client_size(ctx, hwnd);
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, Some(Rect::new(0, row * row_height, width, (row + 1) * row_height)), true, false);
    shared.gui.mark_dirty();
}

/// A label's width as measured last: the width kept for its text in the
/// tree's font (version 6's NM_CUSTOMDRAW may have measured it in
/// another, #1020), else measured in `font`.
pub(super) fn label_width(ctx: &ApiContext, hwnd: u32, handle: u32, text: &[u16], font: &ListFont) -> i32 {
    let font_handle = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font);
    let kept = with_tree(ctx, hwnd, |tree| tree.widths.get(&handle).filter(|kept| (kept.0, kept.1) == (font_handle, text_key(text))).map(|kept| kept.2));
    kept.unwrap_or_else(|| font.width(text))
}

pub(super) fn client_size(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    ctx.shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|window| {
            let (l, t, r, b) = user::nc_insets(window);
            (window.width - l - r, window.height - t - b)
        })
        .unwrap_or((0, 0))
}

/// Hit-test a client point: (item, TVHT_* flags).
pub(super) fn hit_test(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, x: i32, y: i32) -> (u32, u32) {
    let style = style(ctx, hwnd);
    let (width, height) = client_size(ctx, hwnd);
    if x < 0 || y < 0 || x >= width || y >= height {
        return (0, 0x1); // TVHT_NOWHERE
    }
    let font = ListFont::of(ctx, hwnd);
    let row_height = item_height(ctx, hwnd);
    // The parent is asked whether the row's item has children, each
    // time, and nothing else: the label is as wide as its text last
    // asked for (#2305; tv2305, "display info": "hits y 59: TVN_GETDISPINFOA
    // item kids mask 40" for every point, none for the callback text of
    // "cb").
    if let Some(handle) = with_tree(ctx, hwnd, |tree| rows(tree).get((y / row_height) as usize + tree.top).map(|r| r.0)) {
        dispinfo(ctx, memory, hwnd, handle, TVIF_CHILDREN);
    }
    // (The label measured with the tree let go: linking fonts reads the
    // shared state.)
    let found = with_tree(ctx, hwnd, |tree| {
        let rows = rows(tree);
        let row = (y / row_height) as usize + tree.top;
        let &(handle, depth) = rows.get(row)?;
        let item = &tree.items[&handle];
        // A button: TVS_HASBUTTONS, an item with children, not a top
        // item without lines at the root.
        let button = style & TVS_HASBUTTONS != 0 && item.with_children() && (depth > 0 || lines_at_root(style));
        let mut parts = layout(tree, style, depth);
        // Version 6 with an image list: the button answers only as far
        // left of the row's parts as an image is wide (#2305; tv2305,
        // "layout": "0:8 3:10 22:4" without images, "0:8 6:10 22:2" with
        // images of 16, "0:8 17:10 33:2" with an indent of 30; also with
        // an indent narrower than the images, #2354: tv2354, "indents",
        // images of 16 and an indent of 5 "0:8 3:10 19:2", the child's
        // "0:8 8:10 24:2").
        if tree.v6 && tree.normal_images != 0 && tree.image_width > 0 {
            parts.0 = parts.1 - tree.image_width;
        }
        Some((handle, parts, item.text.clone(), button))
    });
    let Some((handle, (button, state, image, text), label, has_button)) = found else {
        return (0, 0x1);
    };
    // The parts follow each other without gaps: left of the row's own
    // parts its button's column (TVHT_ONITEMBUTTON for an item with a
    // button, else TVHT_ONITEMINDENT, as all further left is); the
    // state image; the image; the label, to one past its rectangle;
    // then TVHT_ONITEMRIGHT. Windows (tabs917, "Root" 25 wide, TVS_HASLINES |
    // TVS_LINESATROOT | TVS_HASBUTTONS): the root "0:10 19:4 49:20", its
    // leaf "0:8 38:4 65:20"; with images of 16 and state images of 16
    // "0:10 19:40 35:2 54:4 84:20".
    let label_end = text + label_width(ctx, hwnd, handle, &label, &font) + 4;
    // (Version 6's rows are 3 further right, `layout`: tree984's check
    // box tree "0:8 3:10 22:40 35:4" where version 5 has "0:10 19:40
    // 35:4", #984.)
    let flags = if x < state {
        if has_button && x >= button {
            0x10 // TVHT_ONITEMBUTTON
        } else {
            0x8 // TVHT_ONITEMINDENT
        }
    } else if x < image {
        0x40 // TVHT_ONITEMSTATEICON
    } else if x < text {
        0x2 // TVHT_ONITEMICON
    } else if x <= label_end {
        0x4 // TVHT_ONITEMLABEL
    } else {
        0x20 // TVHT_ONITEMRIGHT
    };
    (handle, flags)
}

/// The tree's scroll bars are its window's own, kept in step with its
/// rows at once when the rows or the window change (an insert, a delete,
/// an expand or collapse, an item's state, the row height, the font, the
/// image lists, WM_SIZE), not at the next paint: GetClientRect right
/// after filling a tree already leaves the bars out (#759, as Wine's
/// TREEVIEW_UpdateScrollBars).
///
/// As on Windows (#881, #899: Server 2022 and 2025, runs 50393678413 and
/// 50468784227): WS_VSCROLL while the rows do not fit, counting rows;
/// WS_HSCROLL while a row of those expanded into view, in sight or not,
/// ends right of the client area, counting pixels from 0 to the widest
/// row's end less one, a page the client's width. Each takes 17 pixels
/// of the other's room, so one may bring the other. Neither bit is kept
/// while it has no use, whatever the tree was made with. TVS_NOSCROLL:
/// no bar; TVS_NOHSCROLL: no horizontal one, and the tree does not
/// scroll sideways. Without the horizontal bar the tree is back at its
/// left.
pub(super) fn sync_scroll(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    sync_bars(ctx, memory, hwnd, true);
}

/// `sync_scroll` for what moves the view or paints it (a paint,
/// TVM_SELECTITEM, TVM_ENSUREVISIBLE, the scroll messages): version 5
/// measures the rows but shows or hides the horizontal bar only by the
/// widest row it had at the last change that sizes the tree (#1037:
/// Windows Server 2022 and 2025, `scripts/windows-oracle/tree1037.c`,
/// run 50547136013: a label made wider than the tree brings no bar, and
/// WM_SIZE afterwards brings one for it).
pub(super) fn sync_scroll_kept(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    sync_bars(ctx, memory, hwnd, version6(ctx));
}

/// Where a row's label ends, in the rows' coordinates (unscrolled), by
/// its width last measured.
fn row_end(tree: &TreeView, style: u32, handle: u32, depth: i32) -> Option<i32> {
    tree.widths.get(&handle).map(|kept| layout(tree, style, depth).3 + tree.left + kept.2 + 4)
}

/// The tree takes the widest row again from the rows it shows (#1037)
/// when one of `going` (rows deleted or collapsed away) is the widest.
pub(super) fn rescan_if_widest(tree: &mut TreeView, style: u32, going: &[(u32, i32)]) {
    if going.iter().any(|&(handle, depth)| row_end(tree, style, handle, depth) == Some(tree.widest)) {
        tree.rescan = true;
    }
}

/// The rows under `handle` (itself too when `with_self`) shown now.
pub(super) fn rows_under(tree: &TreeView, handle: u32, with_self: bool) -> Vec<(u32, i32)> {
    let rows = rows(tree);
    let Some(at) = rows.iter().position(|r| r.0 == handle) else { return Vec::new() };
    let depth = rows[at].1;
    let below = rows[at + 1..].iter().take_while(|r| r.1 > depth).copied();
    if with_self { std::iter::once(rows[at]).chain(below).collect() } else { below.collect() }
}

/// The scroll bars kept in step (`sync_scroll`); `full` false: the
/// horizontal one as the widest row last shown it (`sync_scroll_kept`).
///
/// The horizontal bar's range is the widest row the tree has measured,
/// not the widest it shows (#1037, the same run, comctl32 5 and 6): a
/// label made wider than the tree and then short again, or deleted, or
/// collapsed away, leaves the bar and its range as they were; the widest
/// row is taken again from the rows shown after WM_SETFONT,
/// TVM_SETINDENT (the same indent too), TVM_SETIMAGELIST, TVS_NOHSCROLL
/// taken off, and when the row deleted or collapsed away is the widest.
fn sync_bars(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, full: bool) {
    const TVS_NOSCROLL: u32 = 0x2000;
    let Some((style, font_handle, width, height)) = ctx.shared.borrow().gui.window(hwnd).map(|w| {
        // The room without either bar.
        let (l, t, r, b) = w.metrics.nc_insets_for(w.style & !(user::WS_VSCROLL | user::WS_HSCROLL), w.ex_style, false);
        (w.style, w.font, w.width - l - r, w.height - t - b)
    }) else {
        return;
    };
    // The labels not yet measured in this font (with the tree let go:
    // linking fonts reads the shared state).
    let unmeasured: Vec<(u32, Vec<u16>)> = with_tree(ctx, hwnd, |tree| {
        let known = |handle: u32, text: &[u16]| tree.widths.get(&handle).is_some_and(|kept| (kept.0, kept.1) == (font_handle, text_key(text)));
        rows(tree).iter().map(|row| (row.0, &tree.items[&row.0].text)).filter(|(handle, text)| !known(*handle, text)).map(|(handle, text)| (handle, text.clone())).collect()
    });
    let font = ListFont::of(ctx, hwnd);
    let measured: Vec<(u32, u64, i32)> = unmeasured.iter().map(|(handle, text)| (*handle, text_key(text), font.width(text))).collect();
    let (total, widest) = with_tree(ctx, hwnd, |tree| {
        for (handle, key, width) in measured {
            tree.widths.insert(handle, (font_handle, key, width));
        }
        if tree.widths.len() > 2 * tree.items.len() + 16 {
            let items = &tree.items;
            tree.widths.retain(|handle, _| items.contains_key(handle));
        }
        let rows = rows(tree);
        let shown = rows.iter().map(|&(handle, depth)| layout(tree, style, depth).3 + tree.left + tree.widths[&handle].2 + 4).max().unwrap_or(0);
        tree.widest = if std::mem::take(&mut tree.rescan) { shown } else { tree.widest.max(shown) };
        if full {
            tree.shown_widest = tree.widest;
        }
        (rows.len() as i32, tree.shown_widest)
    });
    let row = item_height(ctx, hwnd).max(1);
    let fit = |height: i32| (height / row).max(1);
    let bar = user::bar_width(ctx, hwnd);
    let late = with_tree(ctx, hwnd, |tree| tree.late_no_hscroll);
    let (down, across) = (style & TVS_NOSCROLL == 0, style & TVS_NOSCROLL == 0 && (style & TVS_NOHSCROLL == 0 || late));
    let mut horizontal = across && widest > width;
    let mut vertical = down && total > fit(height - if horizontal { bar } else { 0 });
    if vertical && !horizontal {
        horizontal = across && widest > width - bar;
        vertical = down && total > fit(height - if horizontal { bar } else { 0 });
    }
    user::show_scroll_bar(ctx, memory, hwnd, 0, horizontal);
    user::show_scroll_bar(ctx, memory, hwnd, 1, vertical);
    let visible = fit(height - if horizontal { bar } else { 0 });
    let client = width - if vertical { bar } else { 0 };
    let (top, left) = with_tree(ctx, hwnd, |tree| {
        tree.top = tree.top.min((total - visible).max(0) as usize);
        tree.left = if horizontal { tree.left.clamp(0, (widest - client).max(0)) } else { 0 };
        (tree.top as i32, tree.left)
    });
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.ensure_scroll_info();
        w.scroll[1] = (0, (total - 1).max(0), top, visible as u32);
        if horizontal {
            w.scroll[0] = (0, widest - 1, left, client.max(0) as u32);
        } else {
            w.scroll[0].2 = 0;
        }
    }
}

/// A label's text as a number, to tell whether its measured width is
/// still its width (FNV-1a).
pub(super) fn text_key(text: &[u16]) -> u64 {
    text.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &unit| (hash ^ u64::from(unit)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// Scroll so that `top` is the first visible row.
pub(super) fn scroll_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, top: i64) {
    with_tree(ctx, hwnd, |tree| tree.top = top.max(0) as usize);
    sync_scroll_kept(ctx, memory, hwnd);
    invalidate(ctx, hwnd);
}

/// The state image an item shows: state image n is image n of the state
/// list, and 0 is none (so state lists keep a blank image 0, as NSIS's
/// component check boxes do; list views count from 1 instead).
pub(super) fn state_image(state: u32) -> Option<i32> {
    let index = (state >> 12) & 0xF;
    (index > 0).then_some(index as i32)
}
