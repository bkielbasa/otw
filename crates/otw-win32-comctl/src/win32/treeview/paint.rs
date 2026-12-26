//! Painting a tree: its lines, labels, insertion mark and NM_CUSTOMDRAW.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Draw a dotted line as a cosmetic PS_ALTERNATE pen does: every other
/// pixel from (x0, y0), the first included, towards (x1, y1), which is
/// not; horizontal or vertical (#734).
pub(super) fn dotted(p: &mut user::Painter<'_>, (x0, y0): (i32, i32), (x1, y1): (i32, i32), color: u32) {
    let (dx, dy) = ((x1 - x0).signum(), (y1 - y0).signum());
    let (mut x, mut y) = (x0, y0);
    while (x, y) != (x1, y1) {
        p.pixel(x, y, color);
        for _ in 0..2 {
            if (x, y) != (x1, y1) {
                (x, y) = (x + dx, y + dy);
            }
        }
    }
}

/// How far down a row `height` high its line and its button's middle
/// are: half the row and one more, on a dot counted from the row's top,
/// in both versions (#2305; tv2305b, "heights", the children's lines:
/// 8 down rows of 15, 16 and 17, 10 down rows of 18 to 21, 12 down rows
/// of 22 to 24, 16 down rows of 30 and 31).
pub(super) fn row_middle(height: i32) -> i32 {
    (height / 2 + 1) & !1
}

/// The lines and the button of the row of `handle` at `depth`, from `top`
/// `row_height` high, as Wine's TREEVIEW_DrawItemLines draws them like
/// Windows (#734): none for a top item but with TVS_LINESATROOT. With
/// TVS_HASLINES, dotted in the line colour: from the label's column left
/// to the middle of the button's, at the row's middle rounded to a dot;
/// up to the row's top unless it is the very first item; down past its
/// bottom while a sibling follows; and down through the row in each
/// ancestor's column whose own sibling follows. The +/- button over
/// them (TVS_HASBUTTONS, an item with children or cChildren), 9 x 9: the
/// theme's glyph in a themed program, else a box in the line colour.
pub(super) fn draw_lines(p: &mut user::Painter<'_>, tree: &TreeView, style: u32, (handle, depth): (u32, i32), top: i32, row_height: i32, themed: bool) {
    let lar = lines_at_root(style);
    if !lar && depth == 0 {
        return;
    }
    let Some(item) = tree.items.get(&handle) else { return };
    let line = tree.line_color.map_or(sys_color(17), crate::win32::gfx::colorref_to_rgb);
    let siblings = |item: &TreeItem, handle: u32| {
        let list = if item.parent == 0 { &tree.roots } else { tree.items.get(&item.parent).map_or(&tree.roots, |p| &p.children) };
        let at = list.iter().position(|&h| h == handle).unwrap_or(0);
        (at > 0, at + 1 < list.len())
    };
    let column = |depth: i32| layout(tree, style, depth).0;
    // The button's and the lines' column: in the middle of the indent,
    // and with an image list half an image in (#2305; tv2305,
    // "pictures": the first button 5..13 across without images, 4..12
    // with images of 16, its child's 23..31; version 6's 3 further
    // right, 7..15 and 26..34).
    let half = if tree.normal_images != 0 && tree.image_width > 0 { tree.image_width / 2 } else { tree.indent / 2 };
    let x = column(depth) + half;
    let bottom = top + row_height;
    // The first of several top items.
    let first = item.parent == 0 && siblings(item, handle) == (false, true);
    // Version 5 draws the first of several top items upside down, its
    // line going down only: the middle as far from the row's bottom as
    // the others' is from the top, with an image list or without
    // (tv2305, "lines and buttons", images of 16: the box of the first
    // row 4..12 down and its child's 24..32, rows of 18; tv2305b,
    // "winforms", no images: 4..12 down too, and "heights": the first
    // row's line 7 down rows of 15, 9 down rows of 17, 14 down rows of
    // 30; a top item alone, "one top item", has 6..14; version 6's first
    // row 6..14 either way).
    let flipped = style & TVS_HASLINES != 0 && !tree.v6 && first;
    let y = top + if flipped { row_height - row_middle(row_height) } else { row_middle(row_height) };
    if style & TVS_HASLINES != 0 {
        // (From the column's middle towards the row's parts: tv2305,
        // "pictures", dots at 14, 16 and 18 right of the button 4..12.)
        dotted(p, (x, y), (column(depth) + tree.indent, y), line);
        let (before, after) = siblings(item, handle);
        // The dots are every other pixel from the row's top, whatever
        // the row's place in the window (tv2305b, "heights", rows of 17:
        // the top items' column has 17 19 .. 33, then 34 36 .. 50, then
        // 51 53; "odd rows", scrolled one row: the same from 0).
        if before || item.parent != 0 {
            dotted(p, (x, top), (x, y), line);
        }
        if after {
            // Version 6's first top item's line is half a row long, so
            // in rows of 17 and 21 it ends two short of the next row's
            // (tv2305b, "heights", version 6: rows of 17 "4 12 14 17 19",
            // of 21 "6 14 16 18 21", of 19 "6 14 16 18 19"); version 5's
            // is counted from the row's bottom (rows of 17: "5 13 15 17").
            let end = if first && !flipped { (y + row_height / 2).min(bottom) } else { bottom };
            dotted(p, (x, y), (x, end), line);
        }
        let (mut up, mut up_depth) = (item.parent, depth - 1);
        while let Some(ancestor) = tree.items.get(&up) {
            if siblings(ancestor, up).1 && (lar || up_depth > 0) {
                let ax = column(up_depth) + half;
                dotted(p, (ax, top), (ax, bottom), line);
            }
            (up, up_depth) = (ancestor.parent, up_depth - 1);
        }
    }
    if style & TVS_HASBUTTONS == 0 || !item.with_children() {
        return;
    }
    let boxed = Rect::sized(x - 4, y - 4, 9, 9);
    let expanded = item.state & TVIS_EXPANDED != 0;
    // TVP_GLYPH: GLPS_CLOSED 1, GLPS_OPENED 2.
    if let Some(look) = themed.then(|| crate::win32::uxtheme::look::look(crate::win32::uxtheme::look::Class::TreeView, 2, if expanded { 2 } else { 1 })).flatten() {
        crate::win32::uxtheme::draw::draw(p, &look, boxed);
        return;
    }
    // Inside, the tree's background; the sign in its text colour (#746).
    p.fill(boxed, tree.back());
    p.hline(boxed.left, boxed.right, boxed.top, line);
    p.hline(boxed.left, boxed.right, boxed.bottom - 1, line);
    p.vline(boxed.left, boxed.top, boxed.bottom, line);
    p.vline(boxed.right - 1, boxed.top, boxed.bottom, line);
    p.hline(x - 2, x + 3, y, tree.fore());
    if !expanded {
        p.vline(x, y - 2, y + 3, tree.fore());
    }
}

/// A label's background (None: the tree's, not filled) and its text's
/// colour, as Wine's TREEVIEW_DrawItem: the drop target
/// (TVIS_DROPHILITED) and the selection of a tree with the focus in
/// COLOR_HIGHLIGHT and COLOR_HIGHLIGHTTEXT; the selection of an
/// unfocused tree on COLOR_BTNFACE in the tree's text colour, but only
/// with TVS_SHOWSELALWAYS: without it, like any other item (#754).
fn label_colors(tree: &TreeView, state: u32, focused: bool, style: u32) -> (Option<u32>, u32) {
    let dropped = state & TVIS_DROPHILITED != 0;
    // (While there is a drop target the selection is drawn like any
    // other item, in both versions: tv2222, "root drop highlighted", the
    // selected "area text-other 38 90 97 108: WTx main W"; #2305.)
    let selected = state & TVIS_SELECTED != 0 && (focused || style & TVS_SHOWSELALWAYS != 0) && tree.drop == 0;
    if dropped || (selected && focused) {
        (Some(sys_color(13)), sys_color(14))
    } else if selected {
        (Some(sys_color(15)), tree.fore())
    } else {
        (None, tree.fore())
    }
}

/// The insertion mark (#755), as Wine's TREEVIEW_DrawItem draws it with a
/// 2-pixel pen: a line at `y` (its row's top + 1 before the item, its
/// bottom - 1 after it) from 2 left of the label to 2 right of its text,
/// and a tick 7 high at each end, like an I-beam on its side.
fn draw_insert_mark(p: &mut user::Painter<'_>, label_left: i32, label_right: i32, y: i32, color: u32) {
    // Wine: left = textOffset - 2, right = textOffset + textWidth + 2,
    // the label being textWidth + 4 wide.
    let (left, right) = (label_left - 2, label_right - 2);
    // A 2-pixel pen covers the row above its line and the line's own.
    p.fill(Rect::new(left - 1, y - 1, right + 1, y + 1), color);
    for x in [left, right] {
        p.fill(Rect::new(x - 1, y - 3, x + 1, y + 4), color);
    }
}

/// The focus rectangle round a selected label, as DrawFocusRect leaves
/// it in a DC whose text colour is white and whose background colour is
/// the label's `back`: every other pixel of its border black, the others
/// the label's colour inverted (#2305; tv2305, "kid2 selected with the
/// focus", the label 57..87 by 36..54: row 36 "TxTxTx...", row 37 "xHH
/// ... HHT", in both versions; T black where x + y is odd).
fn focus_border(p: &mut user::Painter<'_>, label: Rect, back: u32) {
    let inverted = !back & 0x00FF_FFFF;
    let colour = |x: i32, y: i32| if (x + y) & 1 != 0 { 0 } else { inverted };
    for x in label.left..label.right {
        p.pixel(x, label.top, colour(x, label.top));
        p.pixel(x, label.bottom - 1, colour(x, label.bottom - 1));
    }
    for y in label.top..label.bottom {
        p.pixel(label.left, y, colour(label.left, y));
        p.pixel(label.right - 1, y, colour(label.right - 1, y));
    }
}

const WM_CTLCOLOREDIT: u32 = 0x0133;
const TVS_FULLROWSELECT: u32 = 0x1000;

pub(super) fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    // A check box tree's own list comes with its first paint (#984).
    ensure_check_boxes(ctx, memory, hwnd);
    let style = style(ctx, hwnd);
    let (width, height) = client_size(ctx, hwnd);
    let row_height = item_height(ctx, hwnd);
    // The rows shown, a last one cut by the bottom too (#1020: "Third",
    // its row 54..72 in a tree 60 high, is drawn and notified).
    let visible = ((height + row_height - 1) / row_height).max(1) as usize;
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let mut tree = with_tree(ctx, hwnd, |tree| tree.clone());
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let themed = ctx.shared.borrow().uxtheme.themed;
    let rows = rows(&tree);
    let font = ListFont::of(ctx, hwnd);
    let image_top = |list: u32| {
        let height = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&list).map_or(16, |l| l.height);
        (row_height - height) / 2
    };
    // A state image: at the bottom of its row in version 5, in the
    // middle in version 6, and right in its room (version 6's 13 wide
    // check boxes 3 into their 16, #984).
    let state_size = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&tree.state_images).map_or((16, 16), |l| (l.width, l.height));
    let state_top = if themed { (row_height - state_size.1) / 2 } else { row_height - state_size.1 };
    let state_in = (state_slot(&tree, style) - state_size.0).max(0);
    let image_top = image_top(tree.normal_images);
    // The part to paint (rcPaint).
    let update = crate::win32::x64::View::new(memory, &crate::win32::x64::PAINTSTRUCT, ps).at(2);
    // (Nothing invalid, as a WM_PAINT sent: the whole.)
    let update = crate::win32::gdi::read_rect(memory, update).filter(|r| r.right > r.left && r.bottom > r.top).unwrap_or(Rect::new(0, 0, width, height));
    // Version 5 asks the parent WM_CTLCOLOREDIT while it has no colour
    // of its own (TVM_SETBKCOLOR), and what its rows leave free is the
    // brush the parent gives: the rows themselves, to their labels' end,
    // stay the window colour, and the DC's colours the parent set do
    // nothing (#2305; tv2305, "colours": "WM_CTLCOLOREDIT from tree",
    // the parent answering a green brush leaves "W" to the label's end
    // at 58 and "g" right of it and under the rows; none of it after
    // TVM_SETBKCOLOR, nor in version 6).
    let free = if !tree.v6 && tree.bk_color.is_none() {
        match crate::win32::controls::control_colors(ctx, memory, hwnd, WM_CTLCOLOREDIT, hdc).2 {
            gfx::Fill::Solid(colour) => colour,
            _ => tree.back(),
        }
    } else {
        tree.back()
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| p.fill(update, free));
    }
    let full_row = style & TVS_FULLROWSELECT != 0 && style & TVS_HASLINES == 0;
    // NM_CUSTOMDRAW (#1007): the part to paint first; with
    // CDRF_NOTIFYITEMDRAW each row drawn, each that touches the part
    // (#1020), with its label's colours
    // (the parent's answer drawn with, CDRF_SKIPDEFAULT leaving the row
    // out); CDRF_NOTIFYPOSTPAINT after each and after all.
    let draw = TreeDraw::begin(ctx, memory, hwnd, hdc);
    let whole = draw.as_ref().map_or(0, |d| d.ask(ctx, memory, CDDS_PREPAINT, update, None));
    let mut mark = None;
    for (row, &(handle, depth)) in rows.iter().enumerate().skip(tree.top).take(visible) {
        let y = (row - tree.top) as i32 * row_height;
        if whole & CDRF_SKIPDEFAULT != 0 || y >= update.bottom {
            break;
        }
        // (A row ending above the part to paint is left out; one ending
        // at its top is drawn and notified, #1020: "the child's text"
        // repaints 36..54 and notifies the rows 18..36 and 36..54.)
        if y + row_height < update.top {
            continue;
        }
        // What the row leaves to the parent is asked as the row is
        // drawn, all of it at once before the row's NM_CUSTOMDRAW, and a
        // callback text once more after it (#2305; tv2305, "display
        // info": "TVN_GETDISPINFOA item cb mask 1" twice, "item img mask
        // 2", "item sel mask 20", "item kids mask 40", "item all mask
        // 63" then "item all mask 1"; tv2222, "custom draw every item":
        // "item child1 mask 1, stage 10001 item child1, item child1 mask
        // 1, stage 10002 item child1"; answered TVIF_DI_SETITEM, each
        // once and never again).
        dispinfo(ctx, memory, hwnd, handle, CALLBACK_MASK_ALL);
        let Some(mut item) = with_tree(ctx, hwnd, |live| live.items.get(&handle).cloned()) else { continue };
        tree.items.insert(handle, item.clone());
        let (_, state, image, text) = layout(&tree, style, depth);
        let (mut back, mut color) = label_colors(&tree, item.state, focused, style);
        let row_rect = Rect::new(0, y, width, y + row_height);
        let mut item_draw = None;
        if let (Some(d), true) = (&draw, whole & CDRF_NOTIFYITEMDRAW != 0) {
            let shown = item.state & TVIS_SELECTED != 0 && (focused || style & TVS_SHOWSELALWAYS != 0);
            let cd_state = if shown { CDIS_SELECTED } else { 0 } | if shown && focused { CDIS_FOCUS } else { 0 };
            let colours = (gfx::rgb_to_colorref(color), gfx::rgb_to_colorref(back.unwrap_or_else(|| tree.back())));
            let about = TreeDrawItem { handle, state: cd_state, lparam: item.lparam, level: depth };
            let (answer, (text_colour, back_colour)) = d.ask_item(ctx, memory, CDDS_ITEMPREPAINT, row_rect, &about, colours);
            if answer & CDRF_SKIPDEFAULT != 0 {
                continue;
            }
            if text_colour != CLR_DEFAULT {
                color = gfx::colorref_to_rgb(text_colour);
            }
            back = match back_colour {
                CLR_DEFAULT => back,
                CLR_NONE => None,
                c => Some(gfx::colorref_to_rgb(c)),
            };
            item_draw = (answer & CDRF_NOTIFYPOSTPAINT != 0).then_some((about, (text_colour, back_colour)));
        }
        if item.callback & TVIF_TEXT != 0 {
            dispinfo(ctx, memory, hwnd, handle, TVIF_TEXT);
            let Some(fresh) = with_tree(ctx, hwnd, |live| live.items.get(&handle).cloned()) else { continue };
            item = fresh;
            tree.items.insert(handle, item.clone());
        }
        // (The label measured with the painter let go: linking fonts
        // reads the shared state, #717.)
        let label = Rect::new(text, y, text + label_width(ctx, hwnd, handle, &item.text, &font) + 4, y + row_height);
        // The selected label of a tree with the focus has a focus
        // rectangle; a TVS_FULLROWSELECT tree without lines fills the
        // whole row instead and has none (#2305; tv2305, "pictures").
        let focus_rect = focused && !full_row && tree.drop == 0 && item.state & TVIS_SELECTED != 0;
        {
            let mut shared = ctx.shared.borrow_mut();
            user::with_painter(&mut shared, hwnd, true, |p| {
                if free != tree.back() {
                    p.fill(Rect::new(0, y, label.right, y + row_height), tree.back());
                }
                if let (Some(back), true) = (back, full_row) {
                    p.fill(row_rect, back);
                }
                draw_lines(p, &tree, style, (handle, depth), y, row_height, themed);
                if let (Some(back), false) = (back, full_row) {
                    p.fill(label, back);
                }
                if focus_rect {
                    focus_border(p, label, back.unwrap_or_else(|| tree.back()));
                }
            });
        }
        // The label, in the tree's font (a TrueType one with its face,
        // #525), after the rest.
        let clip = Rect::new(text, y, width.max(label.right), y + row_height);
        draw_texts(ctx, memory, hwnd, hdc, &font, &[ListText { x: text + 2, y: font.text_top(y, row_height), text: item.text.clone(), clip, color }]);
        let mut images = Vec::new();
        if let (true, Some(index)) = (tree.state_images != 0, state_image(item.state)) {
            images.push((tree.state_images, index, state + state_in, y + state_top));
        }
        if tree.normal_images != 0 {
            let index = if item.state & TVIS_SELECTED != 0 { item.selected_image } else { item.image };
            images.push((tree.normal_images, index, image, y + image_top));
        }
        for (list, index, x, y) in images {
            let image = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&list).and_then(|l| l.images.get(index.max(0) as usize).cloned());
            if let Some(image) = image {
                crate::win32::commctrl::draw_list_image(ctx, memory, hdc, x, y, &image, false);
            }
        }
        if handle == tree.insert_mark {
            mark = Some((label, y));
        }
        if let (Some(d), Some((about, colours))) = (&draw, item_draw) {
            // (iLevel is -2 after the item is painted, in both versions:
            // tv2222, "custom draw tree stage 10002 item child1 ... level
            // -2" after "stage 10001 item child1 ... level 1"; #2305.)
            let about = TreeDrawItem { level: -2, ..about };
            d.ask_item(ctx, memory, CDDS_ITEMPOSTPAINT, row_rect, &about, colours);
        }
    }
    if let Some((label, y)) = mark {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            draw_insert_mark(p, label.left, label.right, if tree.insert_after { y + row_height - 1 } else { y + 1 }, chosen(tree.insert_mark_color, 18));
        });
    }
    if let Some(d) = draw {
        if whole & CDRF_SKIPDEFAULT == 0 && whole & CDRF_NOTIFYPOSTPAINT != 0 {
            d.ask(ctx, memory, CDDS_POSTPAINT, update, None);
        }
        d.end(ctx);
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
    // The bars for what the paint measured (a bar brought now
    // invalidates the tree again, #1020; version 5 brings none, #1037).
    sync_scroll_kept(ctx, memory, hwnd);
}

/// NMTVCUSTOMDRAW: NMCUSTOMDRAW, clrText, clrTextBk, iLevel.
pub(super) const NMTVCUSTOMDRAW: crate::win32::x64::Layout = {
    use crate::win32::x64::F;
    crate::win32::x64::Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::P, F::A(4), F::P, F::D, F::P, F::D, F::D, F::D])
};
pub(super) const NMTV_TEXT: usize = 10;
pub(super) const NMTV_TEXTBK: usize = 11;
pub(super) const NMTV_LEVEL: usize = 12;
const CDIS_SELECTED: u32 = 0x1;
const CDIS_FOCUS: u32 = 0x10;

/// What NM_CUSTOMDRAW says of a row: its item (dwItemSpec), CDIS_*
/// state, lParam and depth (iLevel).
struct TreeDrawItem {
    handle: u32,
    state: u32,
    /// Its lParam, a 64-bit program's whole (#2082).
    lparam: u64,
    level: i32,
}

/// One paint's NM_CUSTOMDRAW of a tree view (#1007), as comctl32 5 and 6
/// send it (`scripts/windows-oracle/tips1003.c`, run 50510467198): an
/// NMTVCUSTOMDRAW in the tree's DC, to its parent.
struct TreeDraw {
    hwnd: u32,
    parent: u32,
    id: u32,
    hdc: u32,
    block: u32,
}

impl TreeDraw {
    fn begin(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) -> Option<Self> {
        let (parent, id) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.parent, w.id))?;
        if parent == 0 {
            return None;
        }
        let size = NMTVCUSTOMDRAW.size(memory.ptr_size() == 8);
        let block = user::scratch(ctx, size);
        (block != 0).then_some(Self { hwnd, parent, id, hdc, block })
    }

    /// Ask the parent at `stage` of `rect`: the whole tree's (no item), or
    /// a row's with its label's colours (COLORREFs); its answer (CDRF_*)
    /// and the colours as it left them.
    fn ask(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, stage: u32, rect: Rect, item: Option<(&TreeDrawItem, (u32, u32))>) -> u32 {
        self.send(ctx, memory, stage, rect, item).0
    }

    fn ask_item(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, stage: u32, rect: Rect, item: &TreeDrawItem, colours: (u32, u32)) -> (u32, (u32, u32)) {
        self.send(ctx, memory, stage, rect, Some((item, colours)))
    }

    fn send(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, stage: u32, rect: Rect, item: Option<(&TreeDrawItem, (u32, u32))>) -> (u32, (u32, u32)) {
        use crate::win32::header::{NMCD_HDC, NMCD_ITEM, NMCD_LPARAM, NMCD_RECT, NMCD_STAGE, NMCD_STATE, NM_CUSTOMDRAW};
        let size = NMTVCUSTOMDRAW.size(memory.ptr_size() == 8);
        let _ = memory.write_bytes(self.block, &vec![0u8; size as usize]);
        let view = View::new(memory, &NMTVCUSTOMDRAW, self.block);
        for (field, value) in [(0, self.hwnd), (1, self.id), (2, NM_CUSTOMDRAW), (NMCD_STAGE, stage), (NMCD_HDC, self.hdc)] {
            view.set(memory, field, value);
        }
        let _ = crate::win32::gdi::write_rect(memory, view.at(NMCD_RECT), rect);
        if let Some((item, (text, back))) = item {
            for (field, value) in [(NMCD_ITEM, item.handle), (NMCD_STATE, item.state), (NMTV_TEXT, text), (NMTV_TEXTBK, back), (NMTV_LEVEL, item.level as u32)] {
                view.set(memory, field, value);
            }
            // (lItemlParam whole, #2082: at 72 on x64.)
            view.set_wide(memory, NMCD_LPARAM, item.lparam);
        }
        let answer = user::send(ctx, memory, self.parent, WM_NOTIFY, self.id, self.block);
        (answer, (view.get32(memory, NMTV_TEXT), view.get32(memory, NMTV_TEXTBK)))
    }

    fn end(self, ctx: &ApiContext) {
        user::free_scratch(ctx, self.block);
    }
}

/// Version 6 measuring an item's label (#1020), as comctl32 6 does on
/// TVM_SETITEM of its text or of TVIS_BOLD: NM_CUSTOMDRAW in a DC of the
/// tree's own (SYSTEM_FONT, then the tree's font for the item), every
/// rectangle empty. CDDS_PREPAINT with no item; with CDRF_NOTIFYITEMDRAW
/// CDDS_ITEMPREPAINT of the item (state 0, its lParam, clrText
/// CLR_NONE, clrTextBk the tree's background, its depth), its
/// CDDS_ITEMPOSTPAINT when that answers CDRF_NOTIFYPOSTPAINT; with
/// CDRF_NOTIFYPOSTPAINT at the first a CDDS_POSTPAINT carrying the item;
/// CDRF_SKIPDEFAULT at the first ends it. The label is as wide as its
/// text in the font the DC holds after CDDS_ITEMPREPAINT answered
/// CDRF_NEWFONT, else in the tree's. Windows Server 2025 and 2022
/// (`draw1013.c`, run 50516098386, "tree", `draw1013v6-windows.txt`):
/// "items CDRF_NEWFONT with a 30-pixel Arial" makes "Second, longer"'s
/// label 22..226; none of it in version 5, for a hidden item, an image,
/// an lParam, cChildren, TVIS_CUT or an unchanged state.
pub(super) fn measure_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32) {
    let Some(depth) = with_tree(ctx, hwnd, |tree| rows(tree).iter().find(|r| r.0 == handle).map(|r| r.1)) else {
        return;
    };
    let Some((lparam, text, back)) = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).map(|i| (i.lparam, i.text.clone(), tree.back()))) else {
        return;
    };
    let hdc = crate::win32::gdi::mirror::window_dc(&mut ctx.shared.borrow_mut(), crate::win32::gdi::DcTarget::Window { hwnd, client: true, paint: None });
    let Some(draw) = TreeDraw::begin(ctx, memory, hwnd, hdc) else {
        ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
        return;
    };
    let none = Rect::default();
    let colours = (CLR_NONE, gfx::rgb_to_colorref(back));
    let whole = draw.ask(ctx, memory, CDDS_PREPAINT, none, None);
    let tree_font = ListFont::of(ctx, hwnd);
    let mut font = None;
    if whole & CDRF_SKIPDEFAULT == 0 {
        if whole & CDRF_NOTIFYITEMDRAW != 0 {
            if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                dc.attrs.font = tree_font.handle();
            }
            let about = TreeDrawItem { handle, state: 0, lparam, level: depth };
            let (answer, _) = draw.ask_item(ctx, memory, CDDS_ITEMPREPAINT, none, &about, colours);
            if answer & CDRF_NEWFONT != 0 {
                font = ctx.shared.borrow().gdi.dcs.get(&hdc).map(|dc| dc.attrs.font);
            }
            if answer & CDRF_SKIPDEFAULT == 0 && answer & CDRF_NOTIFYPOSTPAINT != 0 {
                draw.ask_item(ctx, memory, CDDS_ITEMPOSTPAINT, none, &about, colours);
            }
        }
        if whole & CDRF_NOTIFYPOSTPAINT != 0 {
            let about = TreeDrawItem { handle, state: 0, lparam, level: 0 };
            draw.ask(ctx, memory, CDDS_POSTPAINT, none, Some((&about, colours)));
        }
    }
    draw.end(ctx);
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    // The width kept for the label: the DC's font's, or measured again
    // in the tree's.
    let width = font.map(|f| ListFont::of_handle(ctx, f).width(&text));
    let font_handle = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font);
    with_tree(ctx, hwnd, |tree| match width {
        Some(width) => {
            tree.widths.insert(handle, (font_handle, text_key(&text), width));
        }
        None => {
            tree.widths.remove(&handle);
        }
    });
}
