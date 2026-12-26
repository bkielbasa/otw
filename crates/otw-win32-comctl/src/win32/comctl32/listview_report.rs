//! The list view's report view: its rows' layout, its columns and the
//! widths LVM_SETCOLUMNWIDTH measures.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What a report view's label reaches past its text's width (`ReportLayout::item`, #1249).
const REPORT_LABEL_PADDING: i32 = 8;

/// What a report view's row is laid out with.
pub(super) struct ReportLayout<'a> {
    pub(super) header: i32,
    /// How far under the header the rows start (`rows_gap`, #1276).
    pub(super) gap: i32,
    pub(super) row_height: i32,
    pub(super) columns: &'a [(Vec<u16>, i32)],
    /// The columns left to right, by index (the header's order, #605).
    pub(super) order: Vec<usize>,
    /// Each column's format (LVCFMT_LEFT, LVCFMT_RIGHT, LVCFMT_CENTER,
    /// #606).
    pub(super) formats: Vec<u32>,
    /// The state list's images' size while the list has one, the
    /// program's or the check boxes' (#1236), the list and whether it is
    /// the check boxes' own.
    pub(super) state: Option<(i32, i32)>,
    pub(super) state_list: u32,
    pub(super) check_boxes: bool,
    /// Version 6 (the list themed).
    pub(super) v6: bool,
    /// Version 6 with the Explorer theme: the label's text reaches the
    /// first column's end (#1249).
    pub(super) explorer: bool,
    /// LVS_EX_FULLROWSELECT (or LVS_OWNERDRAWFIXED): the select bounds
    /// are the row's (#1249).
    pub(super) full_row: bool,
    pub(super) image: Option<(i32, i32)>,
    /// The client's width (its scroll bars are the window's own, outside
    /// it: #881).
    pub(super) list_width: i32,
    /// The pixels scrolled out at the left.
    pub(super) left: i32,
}

/// The columns left to right (indices) and their formats, of `count`
/// columns: the header's (#605, #606), else in order and left-aligned.
fn column_order(ctx: &ApiContext, hwnd: u32, count: usize) -> (Vec<usize>, Vec<u32>) {
    let header = header_of(ctx, hwnd);
    let kept = (header != 0).then(|| crate::win32::header::with_header(ctx, header, |h| (h.order.clone(), h.items.iter().map(|i| i.fmt).collect::<Vec<_>>())));
    match kept {
        Some((order, formats)) if order.len() == count && formats.len() == count => (order, formats),
        _ => ((0..count).collect(), vec![0; count]),
    }
}

impl ReportLayout<'_> {
    /// The layout of `columns` in order and left-aligned.
    #[cfg(test)]
    pub(super) fn in_order(header: i32, row_height: i32, columns: &[(Vec<u16>, i32)], list_width: i32) -> ReportLayout<'_> {
        ReportLayout { header, gap: 0, row_height, columns, order: (0..columns.len()).collect(), formats: vec![0; columns.len()], state: None, state_list: 0, check_boxes: false, v6: false, explorer: false, full_row: false, image: None, list_width, left: 0 }
    }

    /// Where column `sub` starts: the widths of those left of it.
    fn left_of(&self, sub: usize) -> i32 {
        self.order.iter().take_while(|&&index| index != sub).map(|&index| self.columns.get(index).map_or(0, |c| c.1)).sum::<i32>() - self.left
    }

    /// Where the first column ends: the label's room.
    pub(super) fn first_end(&self) -> i32 {
        self.columns.first().map_or(self.list_width, |c| self.left_of(0) + c.1)
    }

    /// Where the first column's cell starts, wherever it is (#605).
    fn first_cell(&self) -> i32 {
        if self.columns.is_empty() {
            -self.left
        } else {
            self.left_of(0)
        }
    }

    /// Where a row's state image and then its image start: 2 into the
    /// first column's cell in version 5, 4 in version 6 (#1236; Windows
    /// Server 2025 and 2022, `scripts/windows-oracle/lv1066.c` round
    /// lv1236, run 50856691219, `testdata/lv1236*-windows.txt`: "Vreport
    /// O" icon 2 19 2 35 and 4 24 4 43 in a column at 0).
    pub(super) fn state_left(&self) -> i32 {
        self.first_cell() + if self.v6 { 4 } else { 2 }
    }

    /// Row `row` (from the top one shown) whose label is `text_width`
    /// wide: the state image, the small image, then the label to the
    /// first column's end, highlighted as wide as its text and 4.
    ///
    /// The state images (#1236; lv1236, run 50856691219, and lv1219 and
    /// lv1237): while the list has a state list, the program's or the
    /// check boxes', whatever the row's state image index, the image is
    /// that list's width further right in version 5 ("Vreport O X16"
    /// icon at 18, "X32" 34, "X48" 50, "C1" 18 with boxes of 16, "L32
    /// C1" 34 with boxes of 32) and the width and 3 in version 6 (23, 39,
    /// 55; "C1" 20 with boxes of 13). LVM_HITTEST finds the state image
    /// over the row's height, in version 5 from 1 into it to 2 short of
    /// its end ("X16" 3..15, "X32" 3..31, nothing at 0..2 nor 16 and 17),
    /// in version 6 across it ("X16" 4..19, "C1" 4..16). Version 6 finds
    /// the label from the cell's left up to its text's end where the
    /// state image and the image are not ("X16" 0..3 and 20..63, "S16
    /// C1" 17..19 between the box and the image); version 5 only from
    /// the label's left.
    ///
    /// The label (#1249; lv1066.c round lv1249, run 50869902850,
    /// `testdata/lv1249*-windows.txt`): it starts at the icon
    /// rectangle's right, the image or not ("Vreport O S16" icon 2 19 18
    /// 36, label 18; version 6 icon 4 24 20 43, label 20), and its text
    /// is drawn 2 into it (the ink of "Item 0" from 4 without an image
    /// and 20 with one, 6 and 22 in version 6). The select bounds, the
    /// highlight of a selected label and where it is hit end the text's
    /// GetTextExtentPoint32 and 8 after its left ("Item 0" in Segoe UI 9
    /// 33 wide: select 2 19 43 35; "W" 11: 21, "iiii" 12: 22, "Mm" 22:
    /// 32, in Arial 20 56: 66, in Tahoma 8 31: 41; the same in version
    /// 6 from 4), at most at the first column's end ("A longer label of
    /// item 0" 100); in version 6 with the Explorer theme at that end
    /// ("Vreport O E" select 4 24 100 43); with LVS_EX_FULLROWSELECT the
    /// select bounds are the row's bounds ("w1" select 0 21 100 37).
    pub(super) fn item(&self, row: i32, text_width: i32) -> ItemRects {
        use crate::win32::gfx::Rect;
        let (y, height) = (self.header + self.gap + row * self.row_height, self.row_height);
        let mut x = self.state_left();
        let state = self.state.map(|(width, _)| {
            let hit = if self.v6 { Rect::new(x, y, x + width, y + height) } else { Rect::new(x + 1, y, x + width - 2, y + height) };
            x += width + if self.v6 { 3 } else { 0 };
            hit
        });
        let icon = match self.image {
            Some((width, _)) => {
                let icon = Rect::new(x, y, x + width, y + height);
                x += width;
                icon
            }
            None => Rect::new(x, y, x, y + height),
        };
        let end = self.first_end();
        let label = Rect::new(x, y, end.max(x), y + height);
        let text_width = if text_width == 0 { EMPTY_LABEL_WIDTH } else { text_width };
        let text_end = if self.explorer { end } else { x + text_width + REPORT_LABEL_PADDING };
        let text = Rect::new(x, y, text_end.min(end).max(x), y + height);
        let right = if self.columns.is_empty() { self.list_width } else { self.columns.iter().map(|c| c.1).sum() };
        let bounds = Rect::new(-self.left, y, right - self.left, y + height);
        let select = if self.full_row { bounds } else { Rect::new(icon.left, y, text.right, y + height) };
        ItemRects { bounds, icon, label, select, state, text }
    }

    /// What of a row laid out as `rects` (x, y) is on (LVHT_*): its
    /// state image, image or label's text; in version 6 the label also
    /// from the first column's cell's left (`item`).
    pub(super) fn hit(&self, rects: &ItemRects, x: i32, y: i32) -> Option<u32> {
        rects.hit(x, y).or_else(|| {
            let left = crate::win32::gfx::Rect::new(self.first_cell(), rects.text.top, rects.text.right, rects.text.bottom);
            (self.v6 && left.contains(x, y)).then_some(LVHT_ONITEMLABEL)
        })
    }

    /// Column `sub`'s cell on row `row` (LVM_GETSUBITEMRECT).
    pub(super) fn cell(&self, row: i32, sub: usize) -> Option<crate::win32::gfx::Rect> {
        let width = self.columns.get(sub)?.1;
        let left = self.left_of(sub);
        let y = self.header + self.gap + row * self.row_height;
        Some(crate::win32::gfx::Rect::new(left, y, left + width, y + self.row_height))
    }

    /// The column at x, if any.
    pub(super) fn column_at(&self, x: i32) -> Option<usize> {
        let mut left = -self.left;
        for &index in &self.order {
            let width = self.columns.get(index)?.1;
            if x >= left && x < left + width {
                return Some(index);
            }
            left += width;
        }
        None
    }

    /// Where subitem `sub`'s text `text` goes in its cell on row `row`
    /// (#606): by its column's format, left (6 in from the cell's left),
    /// right (6 in from its right) or in the middle, cut with an ellipsis
    /// to the room; the text shown, its left and its clip.
    pub(super) fn subitem_text(&self, font: &ListFont, row: i32, sub: usize, text: &[u16]) -> Option<(i32, Vec<u16>, crate::win32::gfx::Rect)> {
        let cell = self.cell(row, sub)?;
        let clip = crate::win32::gfx::Rect::new(cell.left, cell.top, (cell.right - 2).min(self.list_width), cell.bottom);
        let room = cell.width() - 12;
        let format = if sub == 0 { 0 } else { self.formats.get(sub).copied().unwrap_or(0) & LVCFMT_JUSTIFYMASK };
        Some(match format {
            LVCFMT_RIGHT => {
                let shown = font.fit(text, room);
                (cell.right - 6 - font.width(&shown), shown, clip)
            }
            LVCFMT_CENTER => {
                let shown = font.fit(text, room);
                (cell.left + 6 + (room - font.width(&shown)) / 2, shown, clip)
            }
            _ => {
                let at = cell.left + 6;
                (at, font.fit(text, clip.right - at), clip)
            }
        })
    }
}

/// A report view's layout, its columns `columns`.
pub(super) fn report_layout<'a>(ctx: &ApiContext, hwnd: u32, columns: &'a [(Vec<u16>, i32)]) -> ReportLayout<'a> {
    let (left, state_list, box_images) = with_list(ctx, hwnd, |list| (list.left, list.images[2], list.box_images));
    let (list_width, _) = client_size(ctx, hwnd);
    let (order, formats) = column_order(ctx, hwnd, columns.len());
    let v6 = ctx.shared.borrow().uxtheme.themed;
    let state = list_image(ctx, state_list, -1).0;
    ReportLayout {
        header: header_height(ctx, hwnd),
        gap: rows_gap(ctx, hwnd),
        row_height: row_height(ctx, hwnd),
        columns,
        order,
        formats,
        state,
        state_list,
        check_boxes: state_list != 0 && state_list == box_images,
        v6,
        explorer: v6 && explorer_themed(ctx, hwnd),
        full_row: super::listview::full_row(ctx, hwnd),
        // (The small images' room, which a list taken away leaves,
        // #1124.)
        image: small_room(ctx, hwnd),
        list_width,
        left,
    }
}

/// LVS_EX_GRIDLINES' lines in a client area of `size`: the x of each
/// upright one and the y of each level one, a pixel thick, in
/// COLOR_BTNFACE, drawn over the rows (a selected row's highlight and
/// the focus rectangle too), in both versions of comctl32.
///
/// Windows (#2325; `scripts/windows-oracle/lv2325.c` "grid", run
/// 51869346725, `testdata/lv2325-windows.txt` and
/// `lv2325v6-windows.txt`, columns of 100, 60 and 80 in a client area of
/// 316 x 196): an upright line at each column's right edge, the first
/// pixel after it, less what is scrolled out at the left (100, 160 and
/// 240; 170 scrolled across by 30; one at 180 after a column of no
/// width), from the client's top to its bottom, under the header and
/// below the last item too; a level line across the whole client area
/// (past the last column) on the pixel above the first row and then
/// every row's height down to the client's bottom, items there or not
/// (version 5, rows of 17 from 21: 20, 37, 54 ... 190; version 6, rows
/// of 19 from 24: 23, 42 ... 194; with LVS_NOCOLUMNHEADER 1, 18 ... in
/// version 5, whose rows start 2 down, and 18, 37 ... in version 6,
/// whose first line would be above the client). Rows of 33 (images of
/// 32) have theirs 33 apart. The rows scroll by whole rows, so the
/// lines stay where they are. No lines in the other views.
pub(super) fn grid_lines(layout: &ReportLayout, size: (i32, i32)) -> (Vec<i32>, Vec<i32>) {
    let widths = layout.order.iter().filter_map(|&index| Some(layout.columns.get(index)?.1));
    grid_lines_of(widths, layout.left, layout.header + layout.gap, layout.row_height, size)
}

/// [`grid_lines`] of columns of `widths`, left to right, scrolled
/// `left` across, over rows of `row_height` from `rows_top` down.
pub(super) fn grid_lines_of(widths: impl Iterator<Item = i32>, left: i32, rows_top: i32, row_height: i32, (width, height): (i32, i32)) -> (Vec<i32>, Vec<i32>) {
    let mut right = -left;
    let uprights = widths
        .filter_map(|column| {
            right += column;
            (0..width).contains(&right).then_some(right)
        })
        .collect();
    let levels = (0..).map(|row| rows_top - 1 + row * row_height.max(1)).take_while(|&y| y < height).filter(|&y| y >= 0).collect();
    (uprights, levels)
}

/// What LVM_SUBITEMHITTEST finds of a report's subitem `sub` (a column
/// after the first) at x: LVHT_ONITEMICON from its cell's left to as
/// far as the small images are wide, LVHT_ONITEMLABEL after it (#1265;
/// lv1066.c round lv1265, run 50881119493, columns of 100: with no
/// small images "100:-1/1 0,0.1/2 101:-1/1 0,0.1/4", with small images
/// of 16 2 to 116 and 4 from 118, the same with a state list, check
/// boxes and large images only as with none). Version 6 has that room
/// only with LVS_EX_SUBITEMIMAGES ("small images": "101:-1/1 0,0.1/4";
/// "subitem images": "116:-1/1 0,0.1/2 118:-1/1 0,0.1/4").
pub(super) fn subitem_hit(layout: &ReportLayout, sub: usize, ex_style: u32, x: i32) -> u32 {
    const LVS_EX_SUBITEMIMAGES: u32 = 0x2;
    let room = if !layout.v6 || ex_style & LVS_EX_SUBITEMIMAGES != 0 { layout.image.map_or(0, |(width, _)| width) } else { 0 };
    if x <= layout.left_of(sub) + room {
        LVHT_ONITEMICON
    } else {
        LVHT_ONITEMLABEL
    }
}

/// LVM_SETCOLUMNWIDTH's measured widths: LVSCW_AUTOSIZE, the widest
/// text of column `column` in the list's font (the first column's with
/// its checkbox and image) and the padding Windows adds;
/// LVSCW_AUTOSIZE_USEHEADER, that or the header's text and its padding,
/// or the last column the rest of the list. None for no such column.
///
/// Windows (#2306, lv2306.c "autosize", texts of 31, 5 and 93 under
/// headers of 32, 69 and 26): the first column is its widest text and
/// 8, and the width of the small images the list has (55 with images of
/// 16, 71 with 32: nothing between them and the text) and of its state
/// images, the program's or the check boxes' (version 5: 55 with either;
/// version 6 gives them 3 more, 58 with a state list of 16 and 55 with
/// its check boxes of 13); another column its widest text and 12. A
/// list of no items measures 6 and 12 12 (version 6: 25, its least).
pub(super) fn autosize_width(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, column: usize, mode: i32) -> Option<i32> {
    let (columns, total, owner_data, top, small, state) = with_list(ctx, hwnd, |list| (list.columns.clone(), list.items.len(), list.items.is_virtual(), list.top, list.images[1], list.images[2]));
    let title = &columns.get(column)?.0;
    let font = ListFont::of(ctx, hwnd);
    let v6 = ctx.shared.borrow().uxtheme.themed;
    // (The header's text as GetTextExtentPoint32W measures it, in both
    // versions of comctl32: 136 and 12 for "AVATAR To office", #886.)
    let header = font.extent_width(title) + TRAILING_HEADER_PADDING;
    // A virtual list measures the rows shown: the others are its owner's.
    let rows = if owner_data { top..(top + visible_rows(ctx, hwnd)).min(total) } else { 0..total };
    // (The first column of a list that keeps its items: each item's
    // text and image the parent keeps asked together, `display_label_of`.)
    let widest = rows
        .map(|i| {
            let text = if column == 0 && !owner_data { display_label_of(ctx, memory, hwnd, i, 0, MEASURED_TEXT).0 } else { display_text(ctx, memory, hwnd, i, column) };
            font.extent_width(&text)
        })
        .max();
    let mut width = match (column, widest) {
        (0, Some(widest)) => widest + TRAILING_ITEM_PADDING,
        (0, None) => EMPTY_ITEM_COLUMN,
        (_, widest) => widest.unwrap_or(0) + TRAILING_LABEL_PADDING,
    };
    // (A list of no items has no images' room either: 6 with small
    // images of 16.)
    if column == 0 && widest.is_some() {
        if let (Some((images, _)), _) = list_image(ctx, small, -1) {
            width += images;
        }
        if let (Some((images, _)), _) = list_image(ctx, state, -1) {
            width += images + if v6 { STATE_IMAGE_GAP } else { 0 };
        }
    }
    if v6 {
        width = width.max(FITTED_MINIMUM);
    }
    if mode != LVSCW_AUTOSIZE_USEHEADER {
        return Some(width);
    }
    let width = width.max(header);
    // The last column left to right (#605): the rest of the list, if
    // that is more. The rest of its client area, less the vertical bar
    // and the sunken edge but not a WS_BORDER border (#886: 205 in a
    // list 205 wide whose border leaves a client area of 203, 165 after
    // a column of 40; lv2306 after columns of 44 and 81: 195 in a client
    // area of 320 and of 318 with WS_BORDER, 191 in one of 316 with
    // WS_EX_CLIENTEDGE and of 314 with both, 174 in 299 beside a bar and
    // 178 in 301 with WS_BORDER; after 200 and 200, where nothing is
    // left, the 105 its text measures and the 38 of its header).
    let (order, _) = column_order(ctx, hwnd, columns.len());
    if order.last() != Some(&column) {
        return Some(width);
    }
    let left: i32 = order.iter().take_while(|&&i| i != column).map(|&i| columns[i].1).sum();
    let border = ctx.shared.borrow().gui.window(hwnd).is_some_and(|window| window.style & WS_BORDER != 0);
    let rest = client_size(ctx, hwnd).0 + if border { 2 } else { 0 } - left;
    Some(rest.max(width))
}

const WS_BORDER: u32 = 0x0080_0000;

/// What LVSCW_AUTOSIZE gives the first column of a list of no items in
/// version 5 (lv2306 "no items").
const EMPTY_ITEM_COLUMN: i32 = 6;

/// What version 6 leaves between a report row's state image and what
/// follows it, in the width LVSCW_AUTOSIZE measures.
const STATE_IMAGE_GAP: i32 = 3;
