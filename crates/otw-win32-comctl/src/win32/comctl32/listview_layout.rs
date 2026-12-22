//! The list view's fonts, texts and the layout of its views.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// LVM_GETITEMRECT's parts.
pub(super) const LVIR_BOUNDS: u32 = 0;
pub(super) const LVIR_ICON: u32 = 1;
pub(super) const LVIR_LABEL: u32 = 2;
pub(super) const LVIR_SELECTBOUNDS: u32 = 3;
/// LVHITTESTINFO's flags.
pub(super) const LVHT_NOWHERE: u32 = 0x1;
pub(super) const LVHT_ONITEMICON: u32 = 0x2;
pub(super) const LVHT_ONITEMLABEL: u32 = 0x4;
pub(super) const LVHT_ONITEMSTATEICON: u32 = 0x8;
/// LVHT_ONITEMICON | LVHT_ONITEMLABEL | LVHT_ONITEMSTATEICON.
const LVHT_ONITEM: u32 = 0xE;
const LVHT_ABOVE: u32 = 0x8;
const LVHT_BELOW: u32 = 0x10;
const LVHT_TORIGHT: u32 = 0x20;
pub(super) const LVHT_TOLEFT: u32 = 0x40;
pub(super) const LVS_EX_FULLROWSELECT: u32 = 0x20;
/// LVFINDINFO's flags: by lParam, by text (whole or its start), around
/// to the first item.
pub(super) const LVFI_PARAM: u32 = 0x1;
pub(super) const LVFI_STRING: u32 = 0x2;
pub(super) const LVFI_PARTIAL: u32 = 0x8;
pub(super) const LVFI_WRAP: u32 = 0x20;
/// LVM_SETCOLUMNWIDTH's widths that measure: the widest text, or the
/// header's (the last column: the rest of the list).
pub(super) const LVSCW_AUTOSIZE: i32 = -1;
pub(super) const LVSCW_AUTOSIZE_USEHEADER: i32 = -2;
/// What Windows adds to the widest text of an autosized column, and to
/// its header's text.
/// What LVSCW_AUTOSIZE adds to a subitem column's widest text, to the
/// first column's (`TRAILING_ITEM_PADDING`), and LVSCW_AUTOSIZE_USEHEADER
/// to the header's text; a list-mode item's label is its text and
/// `LIST_LABEL_PADDING` wide; a fitted column of comctl32 version 6 is no
/// narrower than `FITTED_MINIMUM`. Windows' (#886; LABELS guests, runs
/// 50394543470 and the one after it: in DejaVu Sans 16 a column fitted to
/// "nnnnn mm nnnnnn", 150 wide, is 158, to an empty subitem 12, to its
/// header 162; fitted to "x", 10 wide, 18 in version 5 and 25 in 6).
pub(super) const TRAILING_LABEL_PADDING: i32 = 12;
pub(super) const TRAILING_ITEM_PADDING: i32 = 8;
pub(super) const TRAILING_HEADER_PADDING: i32 = 12;
const LIST_LABEL_PADDING: i32 = 12;
const FITTED_MINIMUM: i32 = 25;

/// The font a list view measures and draws its text in (#525): a
/// TrueType WM_SETFONT font (WinForms' Segoe UI 9) with its own face, as
/// GetTextExtentPoint32 measures it and ExtTextOut draws it; else OTW's
/// bitmap face, as before. The tree view's too.
pub(crate) struct ListFont {
    /// (To lay out text past the fonts', with the fonts linked to them.)
    pub(super) ctx: ApiContext,
    pub(super) handle: u32,
    pub(super) truetype: Option<crate::win32::ttfont::Font>,
    /// Its text is DrawText's line (kerned, with the font's ligatures),
    /// drawn and measured so (`drawn`), not TextOut's.
    pub(super) lines: bool,
}

impl ListFont {
    /// A window's font. A list view's and a header's text is DrawText's
    /// line in comctl32 version 6 (a program with the manifest for it)
    /// and TextOut's in version 5; a tree view's is TextOut's in both.
    ///
    /// Measured on Windows (#866, LABELS and LABELS6 guests, run
    /// 50367668728; "AVATAR To office" in DejaVu Sans 16: DrawTextW inks
    /// 127 pixels and DT_CALCRECT gives 128, TextOutW inks 135 and
    /// GetTextExtentPoint32W gives 136): a header item, a list view's
    /// column header, item and subitem ink 135 in version 5 and 127 in
    /// version 6; a tree item 135 in both, its text rectangle 136 and 4.
    pub(crate) fn of(ctx: &ApiContext, hwnd: u32) -> Self {
        let (handle, lines) = {
            let shared = ctx.shared.borrow();
            let window = shared.gui.window(hwnd);
            let class = window.map_or("", |w| w.class.as_str());
            let lines = shared.uxtheme.themed && (class.eq_ignore_ascii_case("SysListView32") || class.eq_ignore_ascii_case("SysHeader32"));
            (window.map_or(0, |w| w.font), lines)
        };
        Self { lines, ..Self::of_handle(ctx, handle) }
    }

    /// The font `handle` names (a DC's, after custom drawing changed it).
    pub(crate) fn of_handle(ctx: &ApiContext, handle: u32) -> Self {
        let shared = ctx.shared.borrow();
        // (A handle that names no font, as the list's own once deleted,
        // is the system font: #1123.)
        let named = matches!(shared.gdi.objects.get(&handle), Some(crate::win32::gdi::GdiObject::Font(_)));
        let truetype = if named { crate::win32::ttfont::handle_font(&shared, handle) } else { None };
        Self { ctx: ctx.clone(), handle, truetype, lines: false }
    }

    /// The font with its text as DrawText draws and measures it: an icon,
    /// small icon or list view's labels in both versions of comctl32
    /// (#866, the same run: a small-icon item inks 127, and LVIR_LABEL is
    /// DT_CALCRECT's 128 and 4, a list-mode item's 128 and 12).
    pub(crate) fn drawn(self) -> Self {
        Self { lines: true, ..self }
    }

    /// The font with its text as TextOut draws it (`list_mode_label`).
    pub(crate) fn text_out(self) -> Self {
        Self { lines: false, ..self }
    }

    /// A list-mode item's label as comctl32 version 5 draws it in its
    /// label rectangle `label` wide: TextOut's line, cut with "..." when
    /// it is wider than DrawText's line of it, which the rectangle was
    /// made for, or than the rectangle less its margins. So a text the
    /// font kerns is always cut there, in a column however wide, to as
    /// many characters as fit with the dots, one at least.
    ///
    /// Windows, #890 (runs 50468562487 and 50469340782, DejaVu Sans 16):
    /// "AVATAR To office" (DT_CALCRECT 128, GetTextExtentPoint32W 136) is
    /// drawn as "AVATAR To of..." (124; "AVATAR To off..." is 130), in a
    /// column of 140 and of 300 alike, and as "AVATAR T..." (93) in one
    /// of 100; "AV" (21 and 22) as "A..." (26); "nnnnn mm nnnnnn", which
    /// no pair of kerns, whole. Version 6 draws DrawText's line whole.
    /// (A rectangle's margins are 4, `LIST_LABEL_MARGINS`.)
    pub(crate) fn list_mode_label(&self, text: &[u16], label: i32) -> Vec<u16> {
        list_mode_cut(text, self.line_width(text), label, |t| self.extent_width(t))
    }

    /// The font drawing as `other` does (a custom draw's font in the list
    /// `other` is of).
    pub(crate) fn like(self, other: &Self) -> Self {
        Self { lines: other.lines, ..self }
    }

    pub(crate) fn handle(&self) -> u32 {
        self.handle
    }

    /// Text's width as the font's text is drawn: DT_CALCRECT's for
    /// DrawText's lines (`lines`), else `extent_width`.
    pub(crate) fn width(&self, text: &[u16]) -> i32 {
        if self.lines {
            return self.line_width(text);
        }
        self.extent_width(text)
    }

    /// Text's width as DrawText's line (DT_CALCRECT's); a bitmap face's
    /// is `extent_width`.
    pub(crate) fn line_width(&self, text: &[u16]) -> i32 {
        match &self.truetype {
            Some(font) => crate::win32::gdi::draw_text_width_in(&self.ctx, self.handle, font, text),
            None => self.extent_width(text),
        }
    }

    /// Text's width, as GetTextExtentPoint32W measures it in the font:
    /// what it lacks in the fonts linked to it (#717). LVM_GETSTRINGWIDTH
    /// and LVSCW_AUTOSIZE's item widths are these in both versions of
    /// comctl32, whatever the items are drawn with (#866, the same run:
    /// 136, and a fitted column 144).
    pub(crate) fn extent_width(&self, text: &[u16]) -> i32 {
        match &self.truetype {
            Some(font) => crate::win32::ttfont::truetype_text_width(&self.ctx, self.handle, font, text),
            None => match self.face_line(text) {
                crate::win32::ttfont::FaceLine::Bytes(bytes) => user::text_width(&bytes),
                line => line.width(Self::face()),
            },
        }
    }

    /// The bitmap face text is drawn in without a TrueType font.
    pub(crate) fn face() -> &'static crate::win32::gfx::FontFace {
        crate::win32::gfx::pick_face(13, false)
    }

    /// Text laid out in the bitmap face (`face`).
    pub(crate) fn face_line(&self, text: &[u16]) -> crate::win32::ttfont::FaceLine {
        crate::win32::ttfont::FaceLine::new(&self.ctx, Self::face(), text)
    }

    /// The font's cell height (tmHeight).
    pub(crate) fn text_height(&self) -> i32 {
        self.truetype.as_ref().map_or(ROW_HEIGHT - 2, |font| font.text_metrics().height)
    }

    /// Sixteen of the font's characters, as the small icons' and a list
    /// view's width counts them (#1205; `count_column`): of its average
    /// character (tmAveCharWidth) in comctl32 version 6, of a "0" in
    /// version 5. None for the bitmap face, whose lists keep
    /// `LIST_COLUMN`. Windows Server 2025 and 2022
    /// (`scripts/windows-oracle/lv1066.c` round lv1205, run 50827234073,
    /// `testdata/lv1205*-windows.txt`; small images of 16 given to a
    /// small icon list in each font, "Vsmall Fr S16" and the like):
    /// Times New Roman -24 (average 10, "0" 12) 176 x 31 in version 6
    /// and 208 x 28 in version 5; Arial -20 (9, 11) 160 and 192; MS Sans
    /// Serif -11 (5, 6) 96 and 112; Verdana -13 (7, 8) 128 and 144;
    /// Segoe UI -12 (6, 6) 112 in both.
    pub(super) fn column_base(&self, v6: bool) -> Option<i32> {
        let font = self.truetype.as_ref()?;
        Some(16 * if v6 { font.text_metrics().average_width } else { self.extent_width(&[u16::from(b'0')]) })
    }

    /// A row of the report, list and small icon views: the font's height
    /// or the small images' when that is more, and a pixel, as Windows
    /// makes it: in Segoe UI 9 (a cell of 15) 16 without an image list
    /// and 17 with images of 16 (lv977-windows.txt, "LVS_REPORT, images
    /// 0 ... bounds 0 0 80 16"; lv1066-windows.txt, round 2: "Segoe UI
    /// -12, images 0: tmHeight 15, C 16", "Arial -9, images 0: tmHeight
    /// 12, C 13"). The bitmap face keeps OTW's 16, or the small
    /// images' height and a pixel when that is more (Windows' system
    /// font: rows of 17 with images of 16, 33 with images of 32;
    /// lv977.c, run 50496805347).
    pub(super) fn row_height(&self, image: Option<(i32, i32)>) -> i32 {
        match &self.truetype {
            Some(_) => self.text_height().max(image.map_or(0, |i| i.1)) + 1,
            None => ROW_HEIGHT.max(image.map_or(0, |i| i.1 + 1)),
        }
    }

    /// A tree view's item height as Windows makes it from its font
    /// (#533): the cell height, its external leading and 3 pixels, or
    /// the images' height (`image`) when taller, rounded down to an even
    /// height unless the tree is TVS_NONEVENHEIGHT (`even` false): 18 for
    /// Segoe UI 9, 16 for Tahoma 8. The bitmap face keeps OTW's 16.
    pub(crate) fn tree_item_height(&self, image: i32, even: bool) -> i32 {
        let text = match &self.truetype {
            Some(font) => {
                let tm = font.text_metrics();
                tm.height + tm.external_leading + 3
            }
            None => ROW_HEIGHT,
        };
        let height = text.max(image);
        if even { height & !1 } else { height }
    }

    /// The column header's height: the font's and a border.
    pub(crate) fn header_height(&self) -> i32 {
        match &self.truetype {
            Some(_) => self.text_height() + 4,
            None => HEADER_HEIGHT,
        }
    }

    /// Where text goes down in a cell `top`..`top + height`: in its
    /// middle (the bitmap face a pixel under a row's top, as before).
    pub(crate) fn text_top(&self, top: i32, height: i32) -> i32 {
        match &self.truetype {
            Some(_) => top + (height - self.text_height()) / 2,
            None => top + (height - ROW_HEIGHT) / 2 + 1,
        }
    }

    /// Text cut to `room` pixels with an ellipsis at its end when it is
    /// wider, as a column's text is (DrawText's DT_END_ELLIPSIS).
    pub(crate) fn fit(&self, text: &[u16], room: i32) -> Vec<u16> {
        ellipsize(text, room, |t| self.width(t))
    }
}

/// What a list-mode label's rectangle is wider than the room its text
/// has (#921; Windows, labels890.c, run 50481418143, columns set to 84
/// to 112 pixels: version 5 draws the longest cut whose
/// GetTextExtentPoint32W width is the column's less 4 at most, "AVATAR
/// T..." (93) from 97 and "AVATAR To..." (103) from 107; version 6 what
/// DT_END_ELLIPSIS makes of the text in the column less 4).
pub(super) const LIST_LABEL_MARGINS: i32 = 4;

/// `ListFont::list_mode_label`'s rule: `text`, whose DrawText line is
/// `line` wide and whose pieces TextOut draws `extent` wide, in a label
/// rectangle `label` wide.
pub(super) fn list_mode_cut(text: &[u16], line: i32, label: i32, extent: impl Fn(&[u16]) -> i32) -> Vec<u16> {
    let room = line.min(label - LIST_LABEL_MARGINS);
    if extent(text) <= room {
        return text.to_vec();
    }
    let dots = units("...");
    let dots_width = extent(&dots);
    let fits = |n: &usize| !(0xDC00..0xE000).contains(&text[*n]) && extent(&text[..*n]) + dots_width <= room;
    let first = (1..text.len()).find(|&n| !(0xDC00..0xE000).contains(&text[n])).unwrap_or(text.len());
    let kept = (1..text.len()).rev().find(fits).unwrap_or(first);
    [&text[..kept], &dots[..]].concat()
}

/// `text` as it fits in `room` pixels, measured by `width`: all of it,
/// or as much as fits before "...", or "..." alone (clipped where it is
/// drawn) when nothing does (DT_END_ELLIPSIS).
/// (Cut between characters: never inside a surrogate pair.)
pub(super) fn ellipsize(text: &[u16], room: i32, width: impl Fn(&[u16]) -> i32) -> Vec<u16> {
    if width(text) <= room {
        return text.to_vec();
    }
    let dots = units("...");
    let dots_width = width(&dots);
    let kept = (0..text.len()).rev().filter(|&n| !(0xDC00..0xE000).contains(&text[n])).find(|&n| width(&text[..n]) + dots_width <= room).unwrap_or(0);
    [&text[..kept], &dots[..]].concat()
}

/// A text a list draws in its TrueType font after painting the rest:
/// where, clipped to what, in which colour.
pub(crate) struct ListText {
    pub(crate) x: i32,
    pub(crate) y: i32,
    /// UTF-16, drawn with the fonts linked to the list's (#717).
    pub(crate) text: Vec<u16>,
    pub(crate) clip: crate::win32::gfx::Rect,
    pub(crate) color: u32,
}

/// Draw the texts in the list's TrueType font with its face.
pub(super) fn draw_list_texts(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, font: &ListFont, texts: &[ListText]) {
    if texts.is_empty() {
        return;
    }
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.font = font.handle;
    }
    for text in texts {
        let colour = crate::win32::gfx::rgb_to_colorref(text.color);
        if font.lines {
            crate::win32::gdi::draw_text_line(ctx, memory, hdc, text.x, text.y, &text.text, colour, Some(text.clip));
        } else {
            crate::win32::ttfont::draw_text_in(ctx, memory, hdc, text.x, text.y, &text.text, colour, Some(text.clip));
        }
    }
}

/// An item's parts, in the list's client coordinates (LVM_GETITEMRECT):
/// all of it, its image, its label, what is highlighted when it is
/// selected, and its checkbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ItemRects {
    pub(super) bounds: crate::win32::gfx::Rect,
    pub(super) icon: crate::win32::gfx::Rect,
    pub(super) label: crate::win32::gfx::Rect,
    pub(super) select: crate::win32::gfx::Rect,
    pub(super) state: Option<crate::win32::gfx::Rect>,
    /// Where the label's text is (and its margins): what a hit test
    /// finds the label at.
    pub(super) text: crate::win32::gfx::Rect,
}

impl ItemRects {
    pub(super) fn part(&self, code: u32) -> Option<crate::win32::gfx::Rect> {
        Some(match code {
            LVIR_BOUNDS => self.bounds,
            LVIR_ICON => self.icon,
            LVIR_LABEL => self.label,
            LVIR_SELECTBOUNDS => self.select,
            _ => return None,
        })
    }

    /// What of the item (x, y) is on (LVHT_*), if any: its checkbox,
    /// its image or its label's text.
    fn hit(&self, x: i32, y: i32) -> Option<u32> {
        if self.state.is_some_and(|s| s.contains(x, y)) {
            Some(LVHT_ONITEMSTATEICON)
        } else if self.icon.contains(x, y) {
            Some(LVHT_ONITEMICON)
        } else if self.text.contains(x, y) {
            Some(LVHT_ONITEMLABEL)
        } else {
            None
        }
    }
}

/// What a report view's label reaches past its text's width (`ReportLayout::item`, #1249).
const REPORT_LABEL_PADDING: i32 = 8;

/// The width a report view takes an empty label's text as, in every font
/// (#1249; lv1249 runs 50869902850 and 50870483110, "t0": select 2 19 49
/// 35 in Segoe UI 9, and the same 47 from the label in Arial 20, Tahoma
/// 8, Segoe UI 15 and after a small image; version 6 4 24 51 43).
pub(super) const EMPTY_LABEL_WIDTH: i32 = 39;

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
    v6: bool,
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

/// Where LVM_HITTEST and LVM_SUBITEMHITTEST find a list view's
/// (LVS_LIST) label, its text `text_width` wide starting at `text`'s
/// left in a cell ending at `cell_right`: the text and 4 (an empty
/// text taken as `EMPTY_LABEL_WIDTH`, as in the report view), to the
/// cell's end at most; version 6 with the Explorer theme (`explorer`)
/// to the cell's end. Windows (#1277; lv1066.c round lv1277, run
/// 50896363663, Server 2025 and 2022 the same, both versions, every
/// pixel across six items in Segoe UI 9 with and without small and
/// state images, columns of 60 and as made): "Item 12", 39 wide, from
/// 0 to 42 and LVHT_NOWHERE from 43; "" 0..42; "i", 3 wide, 0..6; after
/// images of 16 16..58 of "Item 12"; a text wider than its column of
/// 60 to 59; Explorer 0..204 of a column of 205 for every text.
fn list_label_hit(text: crate::win32::gfx::Rect, cell_right: i32, text_width: i32, explorer: bool) -> crate::win32::gfx::Rect {
    let width = if text_width == 0 { EMPTY_LABEL_WIDTH } else { text_width } + 4;
    let right = if explorer { cell_right } else { (text.left + width).min(cell_right) };
    crate::win32::gfx::Rect::new(text.left, text.top, right.max(text.left), text.bottom)
}

/// An item's parts in an icon view: in its cell `at` (a list view's), at
/// its point `point` (Windows' place of the item in large and small
/// icons: a large icon's image's top left, a small icon's cell's), with
/// its image (of an image list of `image` size, if there is one) and its
/// label: `label` is a large icon's label's box (its width and lines),
/// else its text's width; under the image in large icons, beside it
/// otherwise, `row` a line high.
///
/// Windows' (#918, #927, #976, #977; lvicon927.c, run 50481418143, the
/// system font, whose rows are 16):
/// * Large icons: the icon rectangle is the image and 8 either side (as
///   much as half the spacing `spacing` leaves beside the image, when
///   less: 16 26 of the image at 21 and a spacing of 10), 4 higher than
///   the image; the label's box is in the middle of the image 2 under
///   the icon, a line and a pixel high (lines of 16 when it breaks into
///   more); the item is both (13 0 29 4, 3 6 40 23 of a spacing of 43
///   with no image list; 13 0 61 36, 19 38 56 55 of 75 with images of
///   32).
/// * Small icons: the image at the point, as high as the cell, nothing
///   without an image list; the label its text and 4 right of it (0 0 16
///   17, 16 0 53 17 with images of 16; 0 0 0 16, 0 0 37 16 without).
/// * A list view: the item is its whole cell, the image at its left (as
///   wide as the image list's, nothing without one), the label the rest
///   (bounds 0 0 96 16, icon 0 0 0 16, label 0 0 96 16).
fn icon_item_rects(view: u32, at: crate::win32::gfx::Rect, point: (i32, i32), image: Option<(i32, i32)>, spacing: i32, label: (i32, i32), row: i32) -> ItemRects {
    use crate::win32::gfx::Rect;
    let (iw, ih) = image.unwrap_or((0, 0));
    if view == LVS_ICON {
        let margin = ((spacing - iw) / 2).min(8);
        let icon = Rect::new(point.0 - margin, point.1 - 2, point.0 + iw + margin, point.1 + ih + 2);
        // (Lines of 15 with the system font's rows of 16, and 2; one line
        // that does not wrap, LVS_NOLABELWRAP's, 15: Windows, lv977.c,
        // run 50496805347.)
        let (width, lines) = label;
        let height = if lines == 0 { row - 1 } else { lines * (row - 1) + 2 };
        let label = Rect::sized(point.0 + iw / 2 - width / 2, icon.bottom + 2, width, height);
        let bounds = icon.union(&label);
        return ItemRects { bounds, icon, label, select: bounds, state: None, text: label };
    }
    let text_width = label.0;
    if view == LVS_LIST {
        let icon = Rect::new(at.left, at.top, at.left + iw, at.bottom);
        let label = Rect::new(icon.right, at.top, at.right.max(icon.right), at.bottom);
        // (What is painted behind the text; a hit test finds the label
        // as `list_label_hit` says, #1277. #886's LABELS guests, run
        // 50394543470, measured LVIR_LABEL text and 12 wide in a column
        // fitted to the text: the cell's rest.)
        let text = Rect::new(label.left, label.top, (label.left + text_width + LIST_LABEL_PADDING).min(label.right), label.bottom);
        return ItemRects { bounds: at, icon, label, select: at, state: None, text };
    }
    // (#886, the same run: LVIR_LABEL is its text and 4 wide in small
    // icons.)
    let icon = Rect::new(point.0, point.1, point.0 + iw, point.1 + at.height());
    let label = Rect::new(icon.right, point.1, icon.right + text_width + 4, point.1 + at.height());
    let select = icon.union(&label);
    ItemRects { bounds: select, icon, label, select, state: None, text: label }
}

/// Whether the list shows its header: in report view, or in every view
/// with LVS_EX_HEADERINALLVIEWS (#627); never with LVS_NOCOLUMNHEADER.
pub(super) fn header_shown(ctx: &ApiContext, hwnd: u32) -> bool {
    let style = ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0);
    let all_views = with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_HEADERINALLVIEWS != 0);
    style & LVS_NOCOLUMNHEADER == 0 && (view_of(ctx, hwnd) == LVS_REPORT || all_views)
}

pub(super) fn header_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    if !header_shown(ctx, hwnd) {
        return 0;
    }
    // Its header's: taller with a filter row (HDS_FILTERBAR, #608), and
    // version 6's themed (#1278; a list's header stays themed when the
    // list's theme is taken off, lv1278v6-windows.txt).
    match header_of(ctx, hwnd) {
        0 => {
            let themed = ctx.shared.borrow().uxtheme.themed;
            crate::win32::header::height_of(ListFont::of(ctx, hwnd).header_height(), themed, false)
        }
        header => crate::win32::header::layout_height(ctx, header),
    }
}

/// How far under its header a report view's rows start: 2 in comctl32
/// version 5 once LVM_SETEXTENDEDLISTVIEWSTYLE was sent, whatever it set
/// (a mask that changes nothing, a style set and cleared again), when
/// (before the font, the columns or the items, in another view) and in
/// every font, with LVS_NOCOLUMNHEADER from the client's top; the header
/// and HDM_LAYOUT keep their height, and a resize, LVM_UPDATE,
/// LVM_ARRANGE or WM_SETFONT later do not take it back. Version 6's
/// start right under it (#1276; `scripts/windows-oracle/lv1066.c` round
/// lv1276, run 50889992281, `testdata/lv1276-windows.txt`: "Segoe UI
/// -12, no call, after items" header 19 and item 0 0 19 200 35,
/// "FULLROWSELECT mask only, after made" item 0 0 21 200 37).
pub(super) fn rows_gap(ctx: &ApiContext, hwnd: u32) -> i32 {
    let v5 = !ctx.shared.borrow().uxtheme.themed;
    if v5 && view_of(ctx, hwnd) == LVS_REPORT && with_list(ctx, hwnd, |list| list.ex_style_sent) {
        2
    } else {
        0
    }
}

/// Where a report view's first row starts in its client: under its
/// header (`header_height`) and `rows_gap`.
pub(super) fn rows_top(ctx: &ApiContext, hwnd: u32) -> i32 {
    header_height(ctx, hwnd) + rows_gap(ctx, hwnd)
}

/// A row's height in report view: the font's, or the small or state
/// images' (`row_images`). Version 6's rows in a TrueType font are the
/// text and 4, or the images and 1 (#1236; lv1066.c round lv1236, run
/// 50856691219: "Vreport O" in Segoe UI 9, cells of 15, rows of 19 at
/// 24, 43; "X32" 33; version 5 16 and 33), as LVM_GETITEMSPACING answers
/// them there (`small_answer`).
pub(super) fn row_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    let font = ListFont::of(ctx, hwnd);
    let images = row_images(ctx, hwnd);
    if ctx.shared.borrow().uxtheme.themed && font.truetype.is_some() {
        return small_icon_rows_v6(font.text_height(), images.map_or(0, |i| i.1), false).1;
    }
    font.row_height(images)
}

/// The list's view: LVM_SETVIEW's, else its style's (LVS_TYPEMASK).
pub(super) fn view_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    let style = ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0);
    let set = ctx.shared.borrow().gui.ext.find::<Controls>().and_then(|c| c.list_views.get(&hwnd)).and_then(|l| l.view);
    set.unwrap_or(style & 3)
}

/// An image list's size and image `index` (None when there is no such
/// list or image).
pub(crate) fn list_image(ctx: &ApiContext, list: u32, index: i32) -> (Option<(i32, i32)>, Option<crate::win32::icon::IconImage>) {
    let shared = ctx.shared.borrow();
    let Some(lists) = shared.ext.find::<crate::win32::commctrl::ImageLists>() else { return (None, None) };
    let Some(images) = lists.get(&list) else { return (None, None) };
    let image = usize::try_from(index).ok().and_then(|i| images.images.get(i).cloned());
    (Some((images.width, images.height)), image)
}

/// Where item `index` is in an icon view (LVS_ICON, LVS_SMALLICON,
/// LVS_LIST) whose cells are `cell` in size, `per_line` to a line: large
/// and small icons go left to right, then down (`down` false; with
/// LVS_ALIGNLEFT down, then right); a list goes down, then right.
pub(super) fn icon_cell(index: usize, per_line: i32, down: bool, cell: (i32, i32)) -> crate::win32::gfx::Rect {
    let (index, per_line) = (index as i32, per_line.max(1));
    let (column, row) = if down { (index / per_line, index % per_line) } else { (index % per_line, index / per_line) };
    crate::win32::gfx::Rect::sized(column * cell.0, row * cell.1, cell.0, cell.1)
}

/// A spacing LVM_SETICONSPACING set (#918), if it is one: a half of -1
/// is kept and LVM_GETITEMSPACING answers 65535 for it.
///
/// Not followed: Windows then lays the large icons out in cells of 65535
/// that way (lv1066.c round lv1187: "Vicon K" puts items at 32767,2,
/// 32767,65537, ...); OTW's cells stay the images'.
fn set_spacing(kept: Option<i32>) -> Option<i32> {
    kept.filter(|&v| v > 0)
}

/// LVM_GETITEMSPACING's and LVM_SETICONSPACING's answer for `view`'s
/// cells `cell`: MAKELONG(cx, cy), 65535 for a half of the large icons'
/// spacing set to -1, with images or not (Windows, lvicon927.c, run
/// 50481418143: "65535 x 65535" after MAKELPARAM(-1, -1) in a 64-bit
/// version 5 program, "60 x 65535" after 60 x -1; lv1066.c round
/// lv1187, run 50840327198: "Vicon L32 P K" 60 x 65535). A whole -1
/// keeps no half (`LVM_SETICONSPACING`, #1187).
pub(super) fn icon_spacing_answer(ctx: &ApiContext, hwnd: u32, view: u32, cell: (i32, i32)) -> u32 {
    let kept = with_list(ctx, hwnd, |list| list.icon_spacing);
    let way = |kept: Option<i32>, cell: i32| if view == LVS_ICON && kept == Some(-1) { 0xFFFF } else { cell as u32 & 0xFFFF };
    way(kept.0, cell.0) | way(kept.1, cell.1) << 16
}

/// Take the large icons' spacing from the images again (#1084; Windows
/// Server 2022 and 2025, `scripts/windows-oracle/lv1066.c` rounds lv1084
/// and lv1084b, runs 50804595342 and 50804930302). LVM_GETITEMSPACING's
/// large spacing is a number the list keeps, the images and 43, 43 x 43
/// as made, and a line of either icon view's bars is half of it.
/// Version 5 takes it from the large images when LVM_SETIMAGELIST gives
/// some, in any view, and keeps it when they are taken away or the view
/// changes ("L32: small large 75 x 75 ... line 37", "L0: icon large 59
/// x 59"). Version 6 takes it from the large images given only in the
/// large icon view ("L32: small large 43 x 43 ... line 21"), and again
/// at each change of view from the images of the view it comes to, 43
/// with none (`entering`): the large ones in the large icon view, the
/// small ones in the others ("Vicon: icon large 75 x 75", "Vsmall: small
/// large 43 x 43", and "Vlist: list large 75 x 75" with small images of
/// 32). So a version 6 small icon list with images of 16 scrolls a line
/// of 21 where version 5's scrolls 29. Fonts, themes, small images and
/// LVM_ARRANGE change nothing. LVM_SETICONSPACING's -1 after a spacing
/// was set takes the images' again ("LVM_SETICONSPACING -1: ... large 75
/// x 75" in both versions with both lists of 32; not measured: which
/// list version 6 then looks at outside the large icon view, taken here
/// as the view's, as at a change of view).
///
/// Version 6 does not look at the lists then but at sizes it keeps of
/// them (#1125; lv1066.c rounds lv1125 and lv1125b, run 50810622124,
/// `testdata/lv1125v6-windows.txt`): a list's from when it is given,
/// left when it is taken away ("Vsmall S16 S0 T" ends 59 x 59), check
/// boxes' 13 from when they are turned on, and all three the lists' as
/// they are at a change of view ("Vsmall X16 X0 Vlist" 43 x 43). The
/// spacing is the view's images and 43 wide, and the higher of them and
/// the state images and 43 high (`state`: "Vsmall S16 X32 T" 59 x 75,
/// "Vsmall C1 T" 43 x 56, "Vicon L16 X32 T" 59 x 75), taken at a change
/// of view, at LVM_SETICONSPACING's -1 after a set spacing ("Vsmall S16
/// L32 P R" 59 x 59, "Vicon L32 L0 P R" 75 x 75) and at WM_SETTINGCHANGE
/// (`settings_measure_spacing`); large images given in the large icon
/// view set it without the state images ("Vicon X32 L16" 59 x 59).
/// Version 5's changes at none of these but the large images.
///
/// The 43 is SM_CXICONSPACING less SM_CXICON as the system has them at
/// that moment (`take_icon_gap`, #1201): version 6 asks the system each
/// time it takes the spacing, version 5 only at WM_SETTINGCHANGE.
pub(super) fn measure_icon_spacing(ctx: &ApiContext, hwnd: u32, entering: bool, state: bool) {
    let v6 = ctx.shared.borrow().uxtheme.themed;
    let view = view_of(ctx, hwnd);
    if v6 {
        take_icon_gap(ctx, hwnd);
    }
    if !v6 {
        let images = with_list(ctx, hwnd, |list| list.images[0]);
        let size = list_image(ctx, images, -1).0;
        if size.is_some() || entering {
            with_list(ctx, hwnd, |list| list.spaced_by = size);
        }
        return;
    }
    if entering {
        for which in 0..3 {
            note_images(ctx, hwnd, which, true);
        }
    }
    with_list(ctx, hwnd, |list| {
        let (width, height) = list.image_rooms[if view == LVS_ICON { 0 } else { 1 }];
        let height = if state { height.max(list.image_rooms[2].1) } else { height };
        list.spaced_by = Some((width, height)).filter(|&size| size != (0, 0));
    });
}

/// Take what a large icon's cell is wider and higher than its images
/// from the system as it is now (#1201): SM_CXICONSPACING less
/// SM_CXICON, SM_CYICONSPACING less SM_CYICON. Windows Server 2025 and
/// 2022 (`scripts/windows-oracle/lv1066.c` rounds lv1125, lv1201 and
/// lv1201b, runs 50810622124, 50833985995 and 50836355499, the runs
/// with G, which sets the system's icon metrics and tells no window;
/// `testdata/lv1201*-windows.txt`): after SPI_SETICONMETRICS
/// of 90 x 100 a list answers 58 x 68 with no images and 90 x 100 with
/// images of 32, and after 10 x 20, which the system keeps as 32 x 32,
/// 0 x 0 and 32 x 32.
///
/// A list takes it as it is made ("G1 Vicon" 58 x 68, the G before the
/// list), and both versions at WM_SETTINGCHANGE
/// of the fonts and metrics (`settings_measure_spacing`: "Vsmall G1 T"
/// 58 x 68, and the same after Ti, Tn and Tx; not after Tw, Th, Ts or
/// Tc, WM_THEMECHANGED or WM_SYSCOLORCHANGE). Version 6 takes it each
/// time it takes the spacing (`measure_icon_spacing`): at a change of
/// view ("Vicon G1 Vsmall" 58 x 68, "Vsmall G1 Mlist"), large images
/// given in the large icon view ("Vicon L32 G1 L16" 74 x 84) and
/// LVM_SETICONSPACING's -1 after a set spacing ("Vsmall G1 P R" 58 x
/// 68). Version 5 keeps what it took at the last WM_SETTINGCHANGE over
/// all of those ("Vicon G1 Vsmall Vicon" stays 43 x 43, "Vicon L32 G1
/// L16" 59 x 59, and "Vicon G1 T L16 G0 L32" ends 90 x 100 where
/// version 6's ends 75 x 75; "G1 Vicon G0 L32" 90 x 100 and 75 x 75).
/// Small and state images, check boxes, fonts and themes take nothing
/// in either.
///
/// Not followed: a list of large icons with no images while the
/// system's spacing is the icons' size has cells of 0 x 0, and Windows'
/// program ends there with an exception (lv1066.c, `runs1201b`); OTW
/// lays such a list out in cells of a pixel.
pub(super) fn take_icon_gap(ctx: &ApiContext, hwnd: u32) {
    let spacing = user::icon_metrics(&ctx.shared.borrow().gui).spacing;
    with_list(ctx, hwnd, |list| list.icon_gap = Some((spacing.0 - user::ICON_SIZE, spacing.1 - user::ICON_SIZE)));
}

/// A large icon's cell: LVM_SETICONSPACING's spacing each way, else the
/// images the spacing was last taken from (`image`) and what the system
/// said then (`gap`).
pub(super) fn large_cell(image: Option<(i32, i32)>, gap: Option<(i32, i32)>, spacing: (Option<i32>, Option<i32>)) -> (i32, i32) {
    let (iw, ih) = image.unwrap_or((0, 0));
    let gap = gap.unwrap_or((ICON_SPACING, ICON_SPACING));
    (set_spacing(spacing.0).unwrap_or(iw + gap.0), set_spacing(spacing.1).unwrap_or(ih + gap.1))
}

/// The list's large icons' cell as it keeps it (`large_cell`).
pub(super) fn large_cell_of(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    with_list(ctx, hwnd, |list| large_cell(list.spaced_by, list.icon_gap, list.icon_spacing))
}

/// The side of version 6's check boxes' state images (Windows: a large
/// spacing 43 x 56 once LVS_EX_CHECKBOXES was turned on, lv1125).
const CHECK_BOX_ROOM: i32 = 13;

/// Keep image list `which`'s (LVSIL_NORMAL, LVSIL_SMALL, LVSIL_STATE)
/// size for version 6's large spacing (`measure_icon_spacing`), when it
/// is given; with none, 0 at a change of view (`anew`) and else what it
/// was. While LVS_EX_CHECKBOXES is on the list has a state list, the
/// check boxes' (`note_check_boxes`) or one given since ("Vsmall C1 X16
/// T" 43 x 59), unless the program took it away ("Vsmall C1 X0 Vlist
/// Vsmall" ends 96 x 19 in version 6, and version 5's rows go back to
/// 16 at the X0; lv1201).
///
/// The rows are as high as these (`row_images`, #1205), so: a state
/// list given after a higher one leaves version 6's height ("Vsmall
/// X32 X16" stays 96 x 33, and after WM_SETFONT and WM_SETTINGCHANGE;
/// "Vsmall X32 X48 X16" 49), until small images of another height look
/// at the state list as it is (`state_as_it_is`: "Vsmall X32 X16 S32
/// S16" ends 131 x 19, "Vsmall X32 X0 S16" 112 x 19), check boxes or a
/// change of view ("Vsmall X32 X16 Vlist Vsmall" 115 x 19). Version 5
/// looks at its state list as it is every time ("Vsmall X32 X16" 96 x
/// 17, "Vsmall X32 X0" 96 x 16): its `anew` is always.
pub(super) fn note_images(ctx: &ApiContext, hwnd: u32, which: usize, anew: bool) {
    let images = with_list(ctx, hwnd, |list| list.images[which]);
    let size = list_image(ctx, images, -1).0;
    let v6 = ctx.shared.borrow().uxtheme.themed;
    if size.is_some() || anew {
        with_list(ctx, hwnd, |list| {
            let was = list.image_rooms[which];
            list.image_rooms[which] = size.unwrap_or((0, 0));
            if which == 2 && v6 && !anew {
                list.image_rooms[2].1 = list.image_rooms[2].1.max(was.1);
            }
        });
    }
}

/// Version 6, small images of another height given: the rows are
/// measured with the state list as it is then, whatever higher one the
/// list had before (`note_images`).
pub(super) fn state_as_it_is(ctx: &ApiContext, hwnd: u32) {
    if ctx.shared.borrow().uxtheme.themed {
        note_images(ctx, hwnd, 2, true);
    }
}

/// LVS_EX_CHECKBOXES was turned on: its state images are the ones kept
/// for version 6's large spacing, and the ones the rows are as high as
/// (#1205). Version 6's are 13; version 5's are the size of the small
/// images the list was given, else of its large images, else 16
/// (Windows, lv1066.c rounds lv1125b and lv1205: version 5's "Vsmall
/// C1" 96 x 17, "Vsmall L32 C1" 96 x 33, "Vsmall S16 L32 C1" 112 x 17,
/// "Vicon L48 C1" 96 x 49, "Vicon C1 L32" stays 96 x 17; and the column
/// it then measures, "Vicon L32 C1 Vsmall" 83 x 33). Version 6 turning
/// them on measures the rows with the small list as it is: one taken
/// away no longer makes them high, though it keeps its room across
/// ("Vsmall S32 S0 C1" 128 x 19 with the icon rectangle 48 wide, and 19
/// still after WM_SETFONT).
///
/// The check boxes are a state image list of the list's own, of two
/// images, in the place of any the program gave (#1201; Windows Server
/// 2025 and 2022, lv1066.c round lv1201, run 50833985995: after "X16
/// C1" LVM_GETIMAGELIST(LVSIL_STATE) answers another list than the
/// program's, "13 x 13 of 2" in version 6 and "16 x 16 of 2" in version
/// 5, 32 x 32 with large images of 32). Version 6 destroys the
/// program's list as it does ("given no list"), LVS_SHAREIMAGELISTS or
/// not; version 5 leaves it a list ("given 16 x 16 of 3"). So a change
/// of view after the check boxes are turned off finds no state list
/// ("Vsmall X32 C1 C0 Vlist" 43 x 43 and 51 x 16 in version 6).
pub(super) fn note_check_boxes(ctx: &ApiContext, hwnd: u32) {
    let v6 = ctx.shared.borrow().uxtheme.themed;
    if v6 {
        with_list(ctx, hwnd, |list| {
            list.image_rooms[2] = (CHECK_BOX_ROOM, CHECK_BOX_ROOM);
            if list.images[1] == 0 {
                list.image_rooms[1].1 = 0;
            }
        });
    } else {
        let large = with_list(ctx, hwnd, |list| list.images[0]);
        let large = list_image(ctx, large, -1).0;
        with_list(ctx, hwnd, |list| {
            let small = Some(list.image_rooms[1]).filter(|&size| size != (0, 0));
            list.image_rooms[2] = small.or(large).unwrap_or((16, 16));
        });
    }
    let (given, size) = with_list(ctx, hwnd, |list| (list.images[2], list.image_rooms[2]));
    if v6 && given != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().remove(&given);
    }
    let mut boxes = crate::win32::commctrl::ImageList::new(size.0, size.1, 0, 2, 1);
    boxes.images = vec![boxes.blank(); 2];
    let boxes = crate::win32::commctrl::add_image_list(ctx, boxes);
    with_list(ctx, hwnd, |list| (list.images[2], list.box_images) = (boxes, boxes));
}

/// LVS_EX_CHECKBOXES was turned off: version 5's rows are no longer as
/// high as the check boxes ("Vsmall C1 C0" 96 x 16, "Vicon L32 C1 C0"
/// 96 x 16); version 6 keeps what it measured ("Vicon L32 C1 C0" 96 x
/// 33).
///
/// The list destroys the state list it has then, the check boxes' or
/// one the program gave over them, and has none (#1201, lv1201: after
/// "C1 C0" and after "C1 X16 C0" LVM_GETIMAGELIST(LVSIL_STATE) answers
/// none, and the list given is "no list", in both versions; the items
/// keep their state image, 1). A state list given to a list that never
/// had check boxes stays ("X16 C0").
pub(super) fn note_no_check_boxes(ctx: &ApiContext, hwnd: u32) {
    if !ctx.shared.borrow().uxtheme.themed {
        with_list(ctx, hwnd, |list| list.image_rooms[2] = (0, 0));
    }
    let state = with_list(ctx, hwnd, |list| {
        list.box_images = 0;
        core::mem::take(&mut list.images[2])
    });
    if state != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().remove(&state);
        retake_small_left(ctx, hwnd, Retake::Back);
    }
}

/// The list is destroyed: the check boxes' state list goes with it, if
/// the list still has it.
pub(super) fn drop_check_boxes(ctx: &ApiContext, hwnd: u32) {
    let boxes = with_list(ctx, hwnd, |list| Some(list.box_images).filter(|&boxes| boxes != 0 && boxes == list.images[2]));
    if let Some(boxes) = boxes {
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().remove(&boxes);
    }
}

/// The small images' room (#1124): the size of the small images the list
/// was last given, None for none. Not the small image list's as it is
/// now: one taken away (LVM_SETIMAGELIST of 0) leaves its room in the
/// small icon, list and report views, in both versions of comctl32, and
/// the rows as high as they were. Windows Server 2025 and 2022
/// (`scripts/windows-oracle/lv1066.c` round lv1124, run 50814177245,
/// `testdata/lv1124-windows.txt` and `lv1124v6-windows.txt`): "Vsmall
/// S16 S0" keeps a small spacing of 112 x 19, bounds 2 2 55 21 and an
/// icon rectangle 2 2 18 21 (version 5: 112 x 17, 0 0 53 17, 0 0 16
/// 17), "Vsmall S32 S0" 128 x 33, "Vlist S16 S0" 112 x 17 with the icon
/// 0 0 16 17, "Vreport S32 S0 F" rows of 33 and the icon 4 24 36 57.
/// Version 6 looks at the lists again at a change of view, by the style
/// or by LVM_SETVIEW ("Vsmall S16 S0 Vlist Vsmall" ends 96 x 19 with
/// the icon 2 2 2 21, `note_images`); version 5 never does (112 x 17
/// and 0 0 16 17 after the same steps).
pub(super) fn small_room(ctx: &ApiContext, hwnd: u32) -> Option<(i32, i32)> {
    with_list(ctx, hwnd, |list| Some(list.image_rooms[1]).filter(|&size| size != (0, 0)))
}

/// The images a row of the small icon, list and report views is as high
/// as (#1205): the small images' room, as high as the state images'
/// when that is more; None with neither. Windows Server 2025 and 2022
/// (`scripts/windows-oracle/lv1066.c` rounds lv1125b and lv1205, runs
/// 50810622124 and 50827234073): a state list of 32 makes version 6's
/// small icons 96 x 33 at once ("Vsmall X32"; 96 x 19 with one of 16,
/// whose 17 is under the text's 19), its list view's rows 33 ("Vlist
/// X32") and a report's ("Vreport S16 X32", items at 24 and 57);
/// version 5's rows are 17 with a state list of 16 and 33 with one of
/// 32 in each view ("Vsmall X16", "Vlist X16", "Vreport X16", "Vsmall
/// X32"). Version 6 keeps the state images' height when their list is
/// taken away ("Vsmall X16 X32 X0" stays 33, `note_images`); version
/// 5's rows go back ("Vsmall X32 X0" 96 x 16).
pub(super) fn row_images(ctx: &ApiContext, hwnd: u32) -> Option<(i32, i32)> {
    let (small, state) = with_list(ctx, hwnd, |list| (list.image_rooms[1], list.image_rooms[2]));
    Some((small.0, small.1.max(state.1))).filter(|&size| size.1 != 0)
}

/// Count what version 6's small icons and list view are wide by
/// (#1205): sixteen of the font's average characters (`column_base`)
/// and the state images' width and 3 while the list has a state list or
/// check boxes (`state_counted`). Windows counts at a change of view
/// into small icons or list view and when small images are given, not
/// when a state list is given or taken away, check boxes are turned on
/// or off, the font changes or the small images are taken away (rounds
/// lv1125b and lv1205): "Vsmall X16" stays 96 x 19 and is 115 x 19
/// after "Vlist Vsmall", "Vsmall X16 S16" 131 x 19 (and still after
/// S0), "Vsmall C1 Vlist Vsmall" 112 x 19 (check boxes of 13), "Vicon
/// X32 Vsmall" 131 x 33, "Vsmall X16 X0 S16" 112 x 19, "Vsmall X16
/// Vlist Vsmall X0" stays 115 and S16 then makes 112. The font: "Vsmall
/// Fa Vlist Vsmall" (Arial -20, average 9) 144 x 27, "Vsmall Fa S16"
/// 160 x 27, staying after WM_SETFONT of Segoe UI 9 until S32 makes 128
/// x 33; that was #1124's "Vsmall S16 Vicon Fa Vsmall" 160 x 27.
pub(super) fn count_column(ctx: &ApiContext, hwnd: u32) {
    let v6 = ctx.shared.borrow().uxtheme.themed;
    let base = ListFont::of(ctx, hwnd).column_base(v6);
    with_list(ctx, hwnd, |list| {
        list.column_base = base;
        let live = list.images[2] != 0 || list.ex_style & LVS_EX_CHECKBOXES != 0;
        list.state_counted = if v6 && live && list.image_rooms[2].0 > 0 { list.image_rooms[2].0 + 3 } else { 0 };
    });
}

/// A list view's (LVS_LIST) column as it is now, without the labels
/// shown since it was measured: LVM_SETCOLUMNWIDTH's (`set`), else the
/// one measured last, else the small images' room, sixteen of the font's
/// characters and the state images counted (#1285).
pub(super) fn list_column_now(ctx: &ApiContext, hwnd: u32, set: bool) -> i32 {
    let kept = with_list(ctx, hwnd, |list| if set { list.list_column } else { list.list_column.take() });
    let font = ListFont::of(ctx, hwnd);
    let column = IconLayout::of(ctx, hwnd, LVS_LIST, &font, &[]).cell.0;
    with_list(ctx, hwnd, |list| list.list_column = kept);
    column
}

/// The room a list view's (LVS_LIST) label `text` wide needs in its
/// column: the state images (version 5 their width, version 6 theirs
/// and 3, while the list has a state list or check boxes), the small
/// images' room, the text and 12 (#1285; Windows, lv1066.c round lv1299
/// b, run 50994033655: "Vlist S16 i1" 221 and "Vlist S32 i1" 237 for a
/// text of 193, "Vlist X16 i1" 221 and 224, "Vlist C1 i1" 221 in both).
pub(super) fn list_label_room(ctx: &ApiContext, hwnd: u32, text: i32) -> i32 {
    let v6 = ctx.shared.borrow().uxtheme.themed;
    let small = small_room(ctx, hwnd).map_or(0, |size| size.0);
    with_list(ctx, hwnd, |list| {
        let live = list.images[2] != 0 || list.ex_style & LVS_EX_CHECKBOXES != 0;
        let state = match (live, v6) {
            (false, _) => 0,
            (true, false) => list.image_rooms[2].0,
            (true, true) => list.image_rooms[2].0 + 3,
        };
        state + small + text + LIST_LABEL_PADDING
    })
}

/// A list view (LVS_LIST) widens its column to an item's label as it is
/// inserted (`text` wide, its label room `list_label_room`), and to
/// none set by LVM_SETITEMTEXT or LVM_SETITEM; WM_SETFONT, the theme,
/// settings, redraws and resizes measure nothing again; LVM_DELETEITEM
/// leaves it, LVM_DELETEALLITEMS undoes it (`forget_list_labels`);
/// LVM_SETCOLUMNWIDTH's column stays over it (#1285; Windows Server
/// 2025, lv1066.c round lv1299, run 50993638563, both versions: a list of
/// "Item N" in a column of 96, "Vlist t4" a label of 123 set and still
/// 96, then "i0" a short one inserted 96, "i1" one of 193 205; "Vlist
/// i1 i7" 205 after that label is set short, "i1 i4" after it is
/// deleted, "i1 i7 F" after WM_SETFONT; "Vlist Fa i1" 319 in Arial;
/// "Vlist i1 i5 i0" 96; "Vlist i11 i1" stays 60).
pub(super) fn grow_list_column(ctx: &ApiContext, hwnd: u32, text: i32) {
    if view_of(ctx, hwnd) != LVS_LIST {
        return;
    }
    let need = list_label_room(ctx, hwnd, text);
    if need > list_column_now(ctx, hwnd, false) {
        with_list(ctx, hwnd, |list| list.measured_column = Some(need));
    }
}

/// LVM_DELETEALLITEMS: a list view's (LVS_LIST) column is as made again,
/// the small images' room, sixteen of the font's characters and the
/// state images counted, after labels inserted or a change of view had
/// measured it; LVM_SETCOLUMNWIDTH's stays (#1285; lv1299: "Vlist i1 i5
/// i0" and "Vlist t4 Vsmall Vlist i5 i0" 96 in both versions, "Vlist
/// i11 i5 i0" 60).
pub(super) fn forget_list_labels(ctx: &ApiContext, hwnd: u32) {
    if view_of(ctx, hwnd) == LVS_LIST {
        with_list(ctx, hwnd, |list| list.measured_column = None);
    }
}

/// Whether WM_SETTINGCHANGE(wparam, lparam) takes version 6's large
/// icons' spacing again (#1125): of nothing named, the icon title font,
/// the non-client metrics or the icon metrics, whatever the list's font
/// ("Vsmall F G1 Ti" 58 x 68); not of the wallpaper, the icon spacings
/// by themselves or a named setting ("ImmersiveColorSet"), nor
/// WM_THEMECHANGED or WM_SYSCOLORCHANGE.
pub(super) fn settings_measure_spacing(wparam: u32, lparam: u32) -> bool {
    const SPI_SETNONCLIENTMETRICS: u32 = 0x002A;
    const SPI_SETICONMETRICS: u32 = 0x002E;
    matches!(wparam, SPI_SETICONTITLELOGFONT | SPI_SETNONCLIENTMETRICS | SPI_SETICONMETRICS) || (wparam == 0 && lparam == 0)
}

/// The cell size of an icon view: a large icon's spacing
/// (`large_cell`, with `ICON_SPACING` for what the system says: a
/// list's own is `large_cell_of`); a list view's column (LVM_SETCOLUMNWIDTH's or the
/// measured `column`, else its image, the widest label and 12,
/// `LIST_COLUMN` and the image at least); a small icon's the same
/// column, else `LIST_COLUMN` and the image (#976: Windows' small icons
/// are 96 apart with no image list, 112 with images of 16, 128 with 32,
/// whatever their labels); the last two a `row` of text high, or the
/// image and a pixel (17 with images of 16).
pub(super) fn icon_cell_size(view: u32, image: Option<(i32, i32)>, widest: i32, row: i32, spacing: (Option<i32>, Option<i32>), column: Option<i32>) -> (i32, i32) {
    let (iw, ih) = image.unwrap_or((0, 0));
    if view == LVS_ICON {
        return large_cell(image, None, spacing);
    }
    let height = if image.is_some() { row.max(ih + 1) } else { row };
    if view == LVS_LIST {
        return (column.unwrap_or(iw + (widest + LIST_LABEL_PADDING).max(LIST_COLUMN)), height);
    }
    debug_assert!(view == LVS_SMALLICON);
    (column.unwrap_or(iw + LIST_COLUMN), height)
}

/// What a small icon's or a list view's cell is wider than
/// `icon_cell_size` has it (#1205), while no column is set or measured:
/// by sixteen of the font's characters as last counted where they are
/// not `LIST_COLUMN` (`base`), and by the state images' room as version
/// 6 last counted it (`state`). A list view's labels make up for the
/// first where they are the wider (`widest`).
pub(super) fn counted_room(view: u32, widest: i32, base: Option<i32>, state: i32) -> i32 {
    let base = base.unwrap_or(LIST_COLUMN);
    let labels = if view == LVS_LIST { widest + LIST_LABEL_PADDING } else { 0 };
    labels.max(base) - labels.max(LIST_COLUMN) + state
}

/// An icon view's items: their labels (asked of the parent when it keeps
/// them), images and states.
pub(super) fn icon_items(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> Vec<(Vec<u16>, i32, u32)> {
    let count = with_list(ctx, hwnd, |list| list.items.len());
    let mut items = Vec::new();
    for index in 0..count {
        let Some(item) = with_list(ctx, hwnd, |list| list.items.get(index)) else { break };
        let label = if item.is_callback(0) { display_text(ctx, memory, hwnd, index, 0) } else { item.texts.first().cloned().unwrap_or_default() };
        items.push((label, item.image, item.state));
    }
    items
}

/// How an icon view lays its items out: the cells, the images' size,
/// a label's height, the client's size and the image list it shows.
pub(super) struct IconLayout {
    view: u32,
    pub(super) cell: (i32, i32),
    /// Its image list's images (None without one).
    image: Option<(i32, i32)>,
    row: i32,
    size: (i32, i32),
    pub(super) list: u32,
    /// Where the items start down: under the header when it is shown
    /// in this view (LVS_EX_HEADERINALLVIEWS, #627).
    pub(super) top: i32,
    /// How far the view is scrolled (#898): the pixels of its items left
    /// of and above its client area.
    origin: (i32, i32),
    /// The items of a line, and whether the lines go down (a list view's
    /// columns, LVS_ALIGNLEFT's) or across (the rows of icons): where the
    /// items of a list view go, and large and small icons that have no
    /// place of their own (a virtual list's).
    pub(super) per_line: i32,
    down: bool,
    /// Each large or small icon's place (#977), Windows' point of it
    /// (`ListItem::place`); None: its cell by its index.
    places: Vec<Option<(i32, i32)>>,
    /// Large icons' labels (#975), and the focused item, whose label
    /// shows all its lines while the list has the focus.
    boxes: Vec<LabelBox>,
    unfolded: Option<usize>,
    /// Version 6's small icons (#1066): whether the list has the Explorer
    /// theme, and its items' bounds' height (`small_icon_rows_v6`).
    v6: Option<(bool, i32)>,
    /// The state images outside large icons (#1219): the size of the
    /// state list's images while the list has one, `state_room`.
    state: Option<(i32, i32)>,
    /// Large icons' state images (#1237, #1245): the size of the state
    /// list's images while the list has one.
    large_state: Option<(i32, i32)>,
    /// The state list, and whether it is the check boxes' own.
    pub(super) state_list: u32,
    check_boxes: bool,
    themed: bool,
    /// A list view (LVS_LIST) of version 6 with the Explorer theme,
    /// whose labels are hit to their cells' ends (`list_label_hit`).
    explorer: bool,
    /// The items that show a state image (an index other than 0):
    /// version 5's small icons have one left of them.
    stated: Vec<bool>,
    /// Version 6's small icons start at their points across, not 2
    /// right of them (`retake_small_left`, #1213).
    pub(super) flush: bool,
    /// Version 6's large icons: the state images' height the list keeps
    /// (`note_images`), which its icon rectangles are as high as with
    /// none (#1208); 0 otherwise.
    kept_state: i32,
}

/// Version 6's small icons (#1066): an item's bounds' height and the
/// rows' pitch for a font whose cells are `text` high (tmHeight) and
/// small images `image` high (0 without a list). A row is the text and
/// 4, or the image and 1; with the Explorer theme (SetWindowTheme
/// "Explorer") the bounds are the image alone when the image and 1 are
/// at least the text and 4, else the text and 4, and the rows a pixel
/// more. Windows Server 2022 and 2025 (`scripts/windows-oracle/
/// lv1066.c`, runs 50547136013 and 50548981909, fonts with cells of 12
/// to 32, images of 0 to 48): Segoe UI 9 (15) with images of 16 rows of
/// 19, bounds 19 high (Explorer: 20 and 19), with images of 32 33 and 33
/// (Explorer 33 and 32), with images of 18 19 and 19 (Explorer 19 and
/// 18); Tahoma 8 (13) with images of 16 17 and 17 (Explorer 17 and 16).
pub(super) fn small_icon_rows_v6(text: i32, image: i32, explorer: bool) -> (i32, i32) {
    let text_room = text + 4;
    match explorer {
        true if image + 1 >= text_room => (image, image + 1),
        true => (text_room, text_room + 1),
        false => (text_room.max(image + 1), text_room.max(image + 1)),
    }
}

/// Version 6's small icons (#1087): the bounds' height and the rows'
/// pitch where the rows were measured with the Explorer theme or without
/// it (`measured`) and the list has it now or not (`explorer`). Windows
/// measures the rows when the list is made, at WM_SETFONT and at the
/// changes `measure_small_rows` names, not when the theme changes; the
/// bounds follow the theme at once, a pixel less than the rows with it.
/// Windows Server 2022 and 2025 (`scripts/windows-oracle/lv1066.c`
/// rounds lv1087, lv1087b and lv1087c, runs 50595958751, 50596318848
/// and 50596489553): a list in its own font (the icon title font,
/// Segoe UI 9, cell 15) made and then given the Explorer theme has rows
/// of 19 and bounds 18 high; WM_SETFONT of that font or of none measures
/// 20 and 19; given the theme after WM_SETFONT and losing it again, rows
/// of 20 and bounds 20.
pub(super) fn small_icon_rows_now(text: i32, image: i32, measured: bool, explorer: bool) -> (i32, i32) {
    let pitch = small_icon_rows_v6(text, image, measured).1;
    (pitch - i32::from(explorer), pitch)
}

/// Measure version 6's small icons' rows again (#1087): with the theme
/// the list has now (`small_icon_rows_now`). Windows does at WM_SETFONT
/// (of any font, or none); LVM_SETIMAGELIST of small images of another
/// height than the last (not of another list of the same height, nor of
/// none) or of another state list (none too); LVS_EX_CHECKBOXES turned
/// on, and WM_THEMECHANGED while they are on; a change of view (the
/// style's or LVM_SETVIEW's); WM_SETTINGCHANGE of the icon title font,
/// the non-client metrics, the icon metrics or nothing named
/// (`settings_measure_spacing`; #1205, round lv1205). Not at
/// WM_THEMECHANGED itself, SetWindowTheme, the normal list, other
/// extended styles, WM_SIZE, items added or arranged,
/// LVM_SETICONSPACING, WM_SYSCOLORCHANGE or WM_SETTINGCHANGE of other
/// settings (runs 50596318848 and 50596489553, lv1087b and lv1087c).
pub(super) fn measure_small_rows(ctx: &ApiContext, hwnd: u32) {
    measure_small_rows_alone(ctx, hwnd);
    measure_small_in_icons(ctx, hwnd);
}

/// `measure_small_rows` without the large icons' answer: small images
/// given do not measure that ("Vicon L32 S16" stays 96 x 16).
pub(super) fn measure_small_rows_alone(ctx: &ApiContext, hwnd: u32) {
    let explorer = explorer_themed(ctx, hwnd);
    with_list(ctx, hwnd, |list| list.small_rows = explorer);
}

/// Measure what LVM_GETITEMSPACING(TRUE) answers while a version 6 list
/// is in large icons (#1187's first point; Windows Server 2025 and
/// 2022, lv1066.c rounds lv1125 and lv1124, runs 50810622124 and
/// 50814177245, `testdata/lv1125v6-windows.txt` and
/// `lv1124v6-windows.txt`). It is not the small icons' cell: as made 96
/// x 16 in the list's own font (cells of 15) whatever small images it
/// is given ("Vicon S32 T", "Vicon S32 F" stay 96 x 16). The height is
/// the font's cell and 1, or the large or state images' height the list
/// keeps and 1 when that is more, measured at a change of view to large
/// icons ("Vsmall S16 L32 Vicon" 112 x 33), WM_SETFONT of any font or
/// none ("Vicon L32 F" 96 x 33, "Vicon L32 L0 F" too: the kept size), a
/// state list given or taken away ("Vicon L32 X16" 33, "Vicon X32 X0"
/// stays 33), LVS_EX_CHECKBOXES turned on ("Vicon L32 C1" 33) and
/// WM_SETTINGCHANGE of the four kinds `settings_measure_spacing` names
/// while the list has its own font ("Vicon L32 Tn" 33, "Vicon F L32 T"
/// 16); not when large or small images are given, at WM_THEMECHANGED,
/// WM_SYSCOLORCHANGE, SetWindowTheme, LVM_SETICONSPACING or check boxes
/// turned off. The width is what the list answered in the view it came
/// from (`note_view`: "Vsmall S16 Vicon" 112 x 16, and still after S0,
/// S32, T and F there), 96 as made. Version 5 answers the small icons'
/// cell in every view ("Vicon S16" 112 x 17 at once).
pub(super) fn measure_small_in_icons(ctx: &ApiContext, hwnd: u32) {
    if !ctx.shared.borrow().uxtheme.themed || view_of(ctx, hwnd) != LVS_ICON {
        return;
    }
    let cell = ListFont::of(ctx, hwnd).text_height();
    with_list(ctx, hwnd, |list| {
        let width = list.small_in_icons.map_or(LIST_COLUMN, |kept| kept.0);
        let height = cell.max(list.image_rooms[0].1).max(list.image_rooms[2].1) + 1;
        list.small_in_icons = Some((width, height));
    });
}

/// LVM_GETITEMSPACING(TRUE)'s answer of a list in `view`. Version 5
/// answers the small icons' cell in every view. Version 6 answers it in
/// small icons; in large icons a spacing of its own
/// (`measure_small_in_icons`); in list view that view's column and row
/// (#1205: "Vsmall Vlist" 51 x 16, "Vlist S16" 112 x 17, "Vlist X32" 96
/// x 33, and LVM_GETCOLUMNWIDTH the same there); in report view a row
/// of the text and 4 or the images and 1, with no pixel more for the
/// Explorer theme ("Vsmall E T" 96 x 20 and then "Mreport" 96 x 19,
/// "Vreport E S32" 128 x 33), and the width the list answered before it
/// came there (`note_view`). Windows Server 2025 and 2022, lv1066.c
/// rounds lv1124, lv1125b and lv1205.
pub(super) fn small_answer(ctx: &ApiContext, hwnd: u32, view: u32) -> (i32, i32) {
    let font = ListFont::of(ctx, hwnd);
    let small = |font: &ListFont| IconLayout::of(ctx, hwnd, LVS_SMALLICON, font, &[icon_widest(ctx, hwnd, LVS_SMALLICON, font)]).cell;
    if !ctx.shared.borrow().uxtheme.themed {
        return small(&font);
    }
    match view {
        LVS_ICON => with_list(ctx, hwnd, |list| list.small_in_icons).unwrap_or_else(|| (LIST_COLUMN, font.text_height() + 1)),
        LVS_LIST => IconLayout::of(ctx, hwnd, LVS_LIST, &font, &[icon_widest(ctx, hwnd, LVS_LIST, &font)]).cell,
        LVS_REPORT => {
            let width = with_list(ctx, hwnd, |list| list.report_width).unwrap_or_else(|| small(&font).0);
            (width, small_icon_rows_v6(font.text_height(), row_images(ctx, hwnd).map_or(0, |i| i.1), false).1)
        }
        _ => small(&font),
    }
}

/// Make the list's own font, the icon title font as the system has it
/// now (Segoe UI 9 until a program sets another, `user::IconMetrics`),
/// and set it as the window's: what a list with no font set measures
/// and draws in, and what WM_GETFONT answers.
///
/// Windows (#1123; `scripts/windows-oracle/lv1066.c` round lv1087,
/// `testdata/lv1087v6-windows.txt`): a list as made answers WM_GETFONT
/// with a font of 'Segoe UI' -12, SPI_GETICONTITLELOGFONT's, and
/// measures in it (string 91, rows of 19); so again after WM_SETFONT of
/// 0. After WM_SETFONT of the handle WM_GETFONT gave, GetObject of
/// WM_GETFONT's handle fails and the list measures in the system font
/// (string 115, rows of 20): the list deleted its own font as it took
/// another (`drop_own_font`).
///
/// The system's font is taken when the list is made, at WM_SETFONT of 0
/// and at WM_SETTINGCHANGE (`own_font_follows`), not at a change of
/// view (#1201; lv1066.c rounds lv1125, lv1201 and lv1201b, where G2
/// makes the system's icon title font Arial -20 and tells no window:
/// "G2 Vsmall", "Vsmall G2 F0" and "Vsmall G2 F F0" then measure a font
/// 23 high, "Vsmall G2 Vlist Vsmall" stays 15).
pub(super) fn own_font(ctx: &ApiContext, hwnd: u32) -> u32 {
    let lf = user::icon_title_font(&ctx.shared.borrow().gui);
    let font = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        window.font = font;
    }
    with_list(ctx, hwnd, |list| list.own_font = font);
    font
}

/// Delete the list's own font, if it has one still: as it takes another
/// font and as it is destroyed.
pub(super) fn drop_own_font(ctx: &ApiContext, hwnd: u32) {
    let font = with_list(ctx, hwnd, |list| core::mem::take(&mut list.own_font));
    if font != 0 {
        ctx.shared.borrow_mut().gdi.objects.remove(&font);
    }
}

/// Whether the list's own font is no longer the system's icon title
/// font: WM_SETTINGCHANGE of the fonts and metrics
/// (`settings_measure_spacing`) then makes it again, in both versions
/// (#1201: "Vsmall G2 T" a font 23 high, and after Ti, Tn and Tx; 15
/// still after Tw, Th, Tc, WM_THEMECHANGED and WM_SYSCOLORCHANGE, and
/// a list with a font set keeps it, "Vsmall F G2 T").
pub(super) fn own_font_follows(ctx: &ApiContext, hwnd: u32) -> bool {
    let own = with_list(ctx, hwnd, |list| list.own_font);
    let shared = ctx.shared.borrow();
    match shared.gdi.objects.get(&own) {
        Some(crate::win32::gdi::GdiObject::Font(font)) => *font != user::icon_title_font(&shared.gui),
        _ => false,
    }
}

/// SystemParametersInfo's action for the icon title font, as
/// WM_SETTINGCHANGE names it.
pub(super) const SPI_SETICONTITLELOGFONT: u32 = 0x0022;

/// Whether the list has the Explorer theme (SetWindowTheme(hwnd,
/// L"Explorer", ...)).
pub(super) fn explorer_themed(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().uxtheme.window_names.get(&hwnd).and_then(|(app, _)| app.as_deref()).is_some_and(|app| app.eq_ignore_ascii_case("Explorer"))
}

/// When version 6's small icons take where they start across again
/// (`retake_small_left`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Retake {
    /// An item is added: the Explorer theme holds them at their points
    /// as the list has it.
    Added,
    /// A change of view, WM_SETTINGCHANGE, LVM_SETICONSPACING,
    /// LVM_ARRANGE: the Explorer theme only where the rows were measured
    /// with it.
    Again,
    /// The state list is taken away: 2 right again where nothing else
    /// holds them, never back to their points.
    Back,
}

/// Version 6's small icons take where they start across again (#1213):
/// at their points (LVM_GETORIGIN's x 0) while the list has the small
/// images' room, a state list or the Explorer theme (`Retake`), else 2
/// right of them (-2). Windows does as items are added, at a change of
/// view, WM_SETTINGCHANGE of any setting, LVM_SETICONSPACING and
/// LVM_ARRANGE; not as small or state images are given, nor at
/// WM_SETFONT, WM_THEMECHANGED, SetWindowTheme or WM_SYSCOLORCHANGE.
/// Windows Server 2025 (`scripts/windows-oracle/lv1066.c` rounds lv1066,
/// lv1124, lv1125, lv1186, lv1201, lv1205 and lv1219: "Vsmall S16" -2
/// until "T", "P", "A" or "Vlist Vsmall" make it 0; "Vsmall E T" 0, "Vsmall
/// F E T" and "Vsmall E Tw" -2; "Vsmall X16 Vlist Vsmall X0" 0, then -2;
/// a list given the theme and then its items 0).
pub(super) fn retake_small_left(ctx: &ApiContext, hwnd: u32, how: Retake) {
    let explorer = explorer_themed(ctx, hwnd);
    with_list(ctx, hwnd, |list| {
        let themed = explorer && (how == Retake::Added || list.small_rows);
        let flush = list.image_rooms[1] != (0, 0) || list.images[2] != 0 || themed;
        list.small_flush = flush && (list.small_flush || how != Retake::Back);
    });
}

impl IconLayout {
    /// The layout of a view whose labels are `widths` wide in its font.
    ///
    /// A list view's items go down its columns, as many as fit above
    /// its horizontal bar; with LVS_NOSCROLL one item in each column
    /// (bounds 96 0 192 16 for the second of 30). Large and small icons
    /// are each at a place of their own (`place_icons`).
    pub(super) fn of(ctx: &ApiContext, hwnd: u32, view: u32, font: &ListFont, widths: &[i32]) -> Self {
        let (lists, scrolled, scrolled_across, spacing, column, places, stated, box_images, flush) = with_list(ctx, hwnd, |list| {
            let places = if matches!(view, LVS_ICON | LVS_SMALLICON) { list.items.kept.iter().map(|item| item.place).collect() } else { Vec::new() };
            let stated = list.items.kept.iter().map(|item| item.state & LVIS_STATEIMAGEMASK != 0).collect();
            (list.images, list.scrolled, list.scrolled_across, list.icon_spacing, list.list_column.or(list.measured_column), places, stated, list.box_images, list.small_flush)
        });
        let themed = ctx.shared.borrow().uxtheme.themed;
        let state = if view == LVS_ICON { None } else { list_image(ctx, lists[2], -1).0 };
        let large_state = if view == LVS_ICON { list_image(ctx, lists[2], -1).0 } else { None };
        let (state_list, check_boxes) = (lists[2], lists[2] != 0 && lists[2] == box_images);
        let list = lists[if view == LVS_ICON { 0 } else { 1 }];
        // (Version 6's small icons are the images and `LIST_COLUMN`
        // apart after large icons too, where version 5's take the
        // column measured on leaving them: "Vicon S16 Vsmall" 112 x 19
        // and 67 x 17, lv1124.)
        let column = if view == LVS_SMALLICON && ctx.shared.borrow().uxtheme.themed { with_list(ctx, hwnd, |list| list.list_column) } else { column };
        // (The small images' room stays when their list is taken away,
        // #1124.)
        // (Version 6's large icons keep the large and state images'
        // rooms too, #1208: lv1124 "Vicon L32 L0" at 21,2, bounds 0 0 74
        // 54 with no large images; "Vicon X32 X0" icon 0 0 42 36 with no
        // state list, "Vicon X32 X16" 36 high; lv1201 "Vicon X32 C1 C0"
        // 17.)
        let rooms = with_list(ctx, hwnd, |list| list.image_rooms);
        let image = match view {
            LVS_ICON if themed => list_image(ctx, list, -1).0.or(Some(rooms[0]).filter(|&size| size != (0, 0))),
            LVS_ICON => list_image(ctx, list, -1).0,
            _ => small_room(ctx, hwnd),
        };
        let kept_state = if view == LVS_ICON && themed { rooms[2].1 } else { 0 };
        // (The rows are as high as the state images too, #1205.)
        let tall = if view == LVS_ICON { None } else { row_images(ctx, hwnd) };
        let v6 = (view == LVS_SMALLICON && ctx.shared.borrow().uxtheme.themed).then(|| {
            let explorer = explorer_themed(ctx, hwnd);
            let measured = with_list(ctx, hwnd, |list| list.small_rows);
            (explorer, small_icon_rows_now(font.text_height(), tall.map_or(0, |i| i.1), measured, explorer))
        });
        let row = match v6 {
            Some((_, (_, pitch))) => pitch,
            None => font.row_height(tall),
        };
        let v6 = v6.map(|(explorer, (bounds, _))| (explorer, bounds));
        // (Large icons are as far apart as the images their spacing was
        // last taken from say, #1084.)
        // (A list view's labels count where its column is measured, as
        // they are inserted or at a change of view, not as they are now:
        // `grow_list_column`, #1285.)
        let widest = if view == LVS_LIST { 0 } else { widths.iter().copied().max().unwrap_or(0) };
        let mut cell = if view == LVS_ICON { large_cell_of(ctx, hwnd) } else { icon_cell_size(view, image, widest, row, spacing, column) };
        if view != LVS_ICON && column.is_none() {
            let (base, state) = with_list(ctx, hwnd, |list| (list.column_base, list.state_counted));
            cell.0 += counted_room(view, widest, base, state);
        }
        // (Version 6's large icons with a state list are as much further
        // apart across as their state images and 3, #1245: `state_room`.)
        if let (LVS_ICON, true, Some((state_width, _))) = (view, themed, large_state) {
            cell.0 += state_width + 3;
        }
        let top = header_height(ctx, hwnd);
        let (width, height) = client_size(ctx, hwnd);
        let style = list_style(ctx, hwnd);
        if view == LVS_LIST {
            // A list view's columns are as high as fit above its horizontal
            // bar, whether the bar is there or not (#898: 4 rows of 16 in a
            // client area 96 high, the fifth item in a second column; run
            // 50468784227).
            let reserved = if style & (user::WS_HSCROLL | LVS_NOSCROLL) == 0 { user::SCROLL_SIZE } else { 0 };
            let size = (width, height - top - reserved);
            let per_line = if style & LVS_NOSCROLL != 0 { 1 } else { (size.1 / cell.1.max(1)).max(1) };
            return Self { view, cell, image, row, size, list, top, origin: (scrolled * cell.0, 0), per_line, down: true, places, boxes: Vec::new(), unfolded: None, v6, state, large_state: None, state_list, check_boxes, themed, explorer: themed && explorer_themed(ctx, hwnd), stated, flush, kept_state };
        }
        let down = style & LVS_ALIGNLEFT != 0;
        let room = columns_room(ctx, hwnd, room_without_bars(ctx, hwnd));
        let per_line = slots_per_line(room, cell, down);
        let (boxes, unfolded) = if view == LVS_ICON {
            let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
            (label_boxes(ctx, hwnd, font), with_list(ctx, hwnd, |list| list.items.next(0, LVIS_FOCUSED)).filter(|_| focused))
        } else {
            (Vec::new(), None)
        };
        Self { view, cell, image, row, size: (width, height - top), list, top, origin: (scrolled_across, scrolled), per_line, down, places, boxes, unfolded, v6, state, large_state, state_list, check_boxes, themed, explorer: false, stated, flush, kept_state }
    }

    /// A large icon's point in its cell `at`: its image's corner, in the
    /// middle of the cell 2 under its top (Windows' LVM_GETITEMPOSITION:
    /// 21,2 for a cell of 43 at 0,0); a small icon's is the cell's
    /// corner.
    fn point_in(&self, at: crate::win32::gfx::Rect) -> (i32, i32) {
        match self.view {
            LVS_ICON => (at.left + (self.spacing().0 - self.image.map_or(0, |i| i.0)) / 2, at.top + 2),
            _ => (at.left, at.top),
        }
    }

    /// Where item `index` goes when arranged into cell `at`: its
    /// `point_in`, but version 5's large icons with a state image with
    /// their bounds (`with_state`) in the middle of the cell, from its left
    /// where they are wider (#1253; lv1066.c rounds lv1125 and lv1245,
    /// runs 50810622124 and 50863640659: "Vicon L16 C1 Vsmall Vicon" at
    /// 29,2 with bounds 3 0 56 39 in cells of 59; "Vicon L32 C1 T" 40,2,
    /// bounds 0 0 80 55 in cells of 75; "Vicon L32 C1 P" 40,2 100,2 in
    /// cells of 60).
    ///
    /// Version 5's small icons with a state image go as far right of the
    /// cell's left as the state images are wide, their bounds from it
    /// (#1333; lv1066.c rounds lv1125, lv1201 and lv1205, runs
    /// 50810622124, 50833985995 and 50827234073: "Vsmall C1 T" at 16,0
    /// 16,17 16,34 with bounds 0 0 53 17, "Vicon L32 C1 Vsmall" 32,0 with
    /// check boxes of 32; "Vsmall X16 T", whose items show none, at 0,0).
    fn arranged_point(&self, index: usize, at: crate::win32::gfx::Rect, text_width: i32) -> (i32, i32) {
        let point = self.point_in(at);
        let stated = self.stated.get(index).copied().unwrap_or(false);
        if let (LVS_SMALLICON, false, Some((width, _)), true) = (self.view, self.themed, self.state, stated) {
            return (point.0 + width, point.1);
        }
        if self.view != LVS_ICON || self.themed || self.large_state.is_none() || !stated {
            return point;
        }
        let bounds = self.item_at(index, point, text_width).bounds;
        let left = at.left + (self.cell.0 - bounds.width()).max(0) / 2;
        (point.0 + left - bounds.left, point.1)
    }

    /// Item `index`'s point in the items' coordinates (before the view
    /// is scrolled): its place, else its cell's by its index.
    pub(super) fn point(&self, index: usize) -> (i32, i32) {
        match self.places.get(index) {
            Some(Some(place)) => *place,
            _ => self.point_in(icon_cell(index, self.per_line, self.down, self.cell)),
        }
    }

    /// Item `index`'s cell in the items' coordinates.
    fn content_cell(&self, index: usize) -> crate::win32::gfx::Rect {
        if self.view == LVS_LIST {
            return icon_cell(index, self.per_line, self.down, self.cell);
        }
        let (x, y) = self.point(index);
        if self.view == LVS_ICON {
            return crate::win32::gfx::Rect::sized(x - (self.spacing().0 - self.image.map_or(0, |i| i.0)) / 2, y - 2, self.cell.0, self.cell.1);
        }
        crate::win32::gfx::Rect::sized(x, y, self.cell.0, self.cell.1)
    }

    /// Item `index`'s cell where the view is scrolled to.
    pub(super) fn cell_of(&self, index: usize) -> crate::win32::gfx::Rect {
        self.content_cell(index).offset(-self.origin.0, self.top - self.origin.1)
    }

    /// The columns `count` items of a list view take.
    pub(super) fn columns(&self, count: usize) -> i32 {
        (count as i32 + self.per_line - 1) / self.per_line
    }

    /// Item `index`'s label `text_width` wide: a large icon's box, its
    /// width and lines (`label_box`; 0 lines: one that stays on one
    /// line), else its text's width.
    fn label(&self, index: usize, text_width: i32) -> (i32, i32) {
        if self.view != LVS_ICON {
            return (text_width, 1);
        }
        match self.boxes.get(index) {
            Some(label) => (label.width, if self.unfolded == Some(index) { label.lines } else { label.folded }),
            None => ((text_width + 4).min(self.spacing().0.max(1)), 1),
        }
    }

    /// The lines item `index`'s label `text` is drawn on: a large icon's
    /// as it breaks (`label_box`; when not focused 2 at most, the last
    /// cut with "...", or the one line of words that do not break).
    pub(super) fn label_lines(&self, index: usize, text: &[u16], font: &ListFont) -> Vec<Vec<u16>> {
        let Some(label) = self.boxes.get(index).filter(|label| self.view == LVS_ICON && label.lines > 1) else { return vec![text.to_vec()] };
        let room = label.width - 4;
        let width = |piece: &[u16]| if piece.is_empty() { 0 } else { font.line_width(piece) };
        if self.unfolded == Some(index) {
            return piece_lines(&width, text, room);
        }
        let mut lines = word_lines(&width, text, room);
        if lines.len() > label.folded as usize {
            let rest = lines.split_off(label.folded.max(1) as usize - 1).join(&u16::from(b' '));
            lines.push(font.fit(&rest, room));
        }
        lines
    }

    /// Item `index`'s parts, its label `text_width` wide, with its point
    /// at `point` (the items' coordinates).
    fn item_at(&self, index: usize, point: (i32, i32), text_width: i32) -> ItemRects {
        let at = if self.view == LVS_LIST { icon_cell(index, self.per_line, self.down, self.cell) } else { crate::win32::gfx::Rect::sized(point.0, point.1, self.cell.0, self.cell.1) };
        let rects = icon_item_rects(self.view, at, point, self.image, self.spacing().0, self.label(index, text_width), self.row);
        let rects = self.with_state(index, at, rects);
        let Some((explorer, height)) = self.v6 else { return rects };
        // Version 6's small icons (#1066; lv1066.c, run 50547136013): the
        // bounds 2 under the point, `small_icon_rows_v6` high; with the
        // Explorer theme the image's rectangle is 4 wider (20 for images
        // of 16, 4 with none), the label after it; all 2 right of the
        // point where the list last took its place across with nothing
        // that holds it there (`retake_small_left`, #1213). "One" in
        // Segoe UI 9 with images of 16: bounds 0 2 42 21 (Explorer 0 2
        // 46 21), icon 0 2 16 21 (0 2 20 21); without images 2 2 28 21
        // (0 2 30 21, the theme given before the items).
        use crate::win32::gfx::Rect;
        let top = point.1 + 2;
        let iw = self.image.map_or(0, |i| i.0);
        let x = point.0 + if self.flush { 0 } else { 2 };
        // (#1219: the state images and 3 at the icon rectangle's left,
        // after the Explorer theme's 4, `state_room`.)
        let room = self.state_room();
        let icon = Rect::new(x, top, x + room + iw + if explorer { 4 } else { 0 }, top + height);
        let label = Rect::new(icon.right, top, icon.right + rects.label.width(), top + height);
        let bounds = icon.union(&label);
        // (Hit only as high as the state images, in the middle: above and
        // under them the image is, from the rectangle's left; #1237,
        // lv1237b: "Vsmall C1" the state image 5..18 down of 2..21, the
        // image above and under it.)
        let state = self.state.map(|(_, high)| {
            let from = top + (height - high).max(0) / 2;
            Rect::new(x, from, x + room, from + high.min(height))
        });
        ItemRects { bounds, icon, label, select: bounds, state, text: label }
    }

    /// What the state images take before an item's image (#1219): their
    /// width while the list has a state list (the program's or the check
    /// boxes'), and 3 in version 6; 0 without one.
    ///
    /// Windows Server 2025 and 2022 (`scripts/windows-oracle/lv1066.c`
    /// rounds lv1205 and lv1219, runs 50827234073 and 50844082241,
    /// `testdata/lv1205*-windows.txt` and `lv1219*-windows.txt`): version
    /// 6's small icons' icon rectangle is the state images, 3 and the
    /// small images' room ("Vsmall X16" 2 2 21 21, "Vsmall S16 X16" 2 2
    /// 37 21, "Vsmall S16 C1" 2 2 34 21 with check boxes of 13, "Vsmall
    /// E S16 X16" 2 2 41 21 with the Explorer theme's 4), the label after
    /// it, whatever the items' state image index ("I0" the same); a list
    /// view's items are as far right in their cells ("Vlist S16 X16"
    /// icon 19 0 35 17 in a cell 0 0 112 17 and LVM_GETITEMPOSITION
    /// 19,0; version 5 16 0 32 17 and 16,0). No state list, none ("Vsmall
    /// C1 X0" 2 2 2 21).
    ///
    /// Version 6's large icons take it before their image too (#1245;
    /// `lv1066.c` round lv1245, run 50863640659): the state images and 3
    /// ("Vicon L32 C1" 16 with check boxes of 13, "Vicon L32 X48 I1" 51),
    /// whatever the item's index; version 5's none (`with_state`).
    fn state_room(&self) -> i32 {
        match (self.view, self.large_state) {
            (LVS_ICON, Some((width, _))) if self.themed => width + 3,
            (LVS_ICON, _) => 0,
            _ => self.state.map_or(0, |(width, _)| width + if self.themed { 3 } else { 0 }),
        }
    }

    /// The spacing of the items' cells, LVM_GETITEMSPACING's: their
    /// cells without version 6's large icons' `state_room` (#1245:
    /// "Vicon C1" 43 x 43 where the items are 59 apart across).
    pub(super) fn spacing(&self) -> (i32, i32) {
        (self.cell.0 - if self.view == LVS_ICON { self.state_room() } else { 0 }, self.cell.1)
    }

    /// Item `index`'s state image in a list view or version 5's small
    /// icons (#1219; lv1219, run 50844082241). A list view's items take
    /// the state images' room at their cells' left (`state_room`), where
    /// the image is drawn and hit (LVHT_ONITEMSTATEICON from the cell's
    /// left, whatever the item's index: "Vlist X16" 0..16), and their
    /// selection starts at their image ("Vlist S16 X16" select 16 0 112
    /// 17 in version 5, 19 0 112 17 in version 6). Version 5's small
    /// icons stay where they are with the state image left of their
    /// point, in their bounds but not their selection, and only while
    /// the item has a state image ("Vsmall X16 I1" bounds -16 0 37 17,
    /// select 0 0 37 17; "I0" 0 0 37 17; "Vsmall C1" -16 with check boxes
    /// of 16, "Vsmall L32 C1" -32 with check boxes of 32).
    ///
    /// Version 5's large icons (#1237; lv1066.c round lv1237b, run
    /// 50851880483, LVM_HITTEST row by row) hit the state image left of
    /// the image, their bottoms level, whatever the item's index: "Vicon
    /// L32 X16 I1" 5..21 across and 18..34 down of an image at 21,2 of 32,
    /// "Vicon C1" 5..21 and -14..2 with no images (the image's point 21,2),
    /// "Vicon L32 X48" -27..21 and -14..34. While the item has a state
    /// image its bounds reach as far left of the icon's or the label's
    /// left as the state images are wide, their top where it was (#1253;
    /// lv1245, run 50863640659, `testdata/lv1245-windows.txt`: "Vicon L32
    /// C1" -19 0 61 55 of an icon 13 0 61 36, "Vicon L32 X48 I1" -35,
    /// "Vicon C1" -13 of a label 3 6 40 23, "Vicon L32 C1 n" -30 of a
    /// label 2 38 72 70; "I0" and "C0" 13).
    ///
    /// Version 6's large icons with a state list (#1245; `lv1066.c`
    /// round lv1245, run 50863640659, Server 2025 and 2022 the same but
    /// for the theme's boxes' ink; `testdata/lv1245v6-windows.txt`) are
    /// laid out otherwise, whatever the item's index: the state image at
    /// the item's point (LVM_GETITEMPOSITION, where the image would be
    /// without it), in the middle of the image's height or from its top
    /// when taller, the image after it and 3 (`state_room`); the icon
    /// rectangle from the cell's left to the image's right and as much
    /// again, as high as the image or the state image and 4; the label 1
    /// under it, in its middle ("Vicon L32 C1": the state image 21 11 34
    /// 24, the image at 37,2, icon 0 0 90 36, label 26 37 63 54; "Vicon
    /// L32 X48 I1" 21 2 69 50, 72,2, 0 0 125 52, 44 53 81 70; "Vicon L32
    /// C1 P" of a spacing of 60 x 40 14 11 27 24, 30,2, 0 0 76 36).
    ///
    /// Version 6's large icons without a state list are laid out the same
    /// way, with no state image (#1208; `lv1066.c` rounds lv1085, lv1125,
    /// lv1201, lv1205, lv1245 and lv1273, `testdata/lv1085v6-windows.txt`,
    /// `lv1124v6`, `lv1201v6`, `lv1205v6`, `lv1273v6`): the icon rectangle
    /// the image and as much of the spacing as is left either side of it
    /// (`(spacing - image) / 2` each, so an odd spacing's cell less a
    /// pixel), 4 higher than the image; the label 1 under it, in its
    /// middle; the bounds and the select bounds both ("Vicon" of 43 with no
    /// images at 21,2: bounds 0 0 42 22, icon 0 0 42 4, label 2 5 39 22;
    /// "Vicon L32" of 75: 0 0 74 54, 0 0 74 36, 18 37 55 54; "Vicon L32 P"
    /// of 60: 0 0 60 54 at 14,2; "Vicon L16" of 59: 0 0 58 38; "Vicon L32
    /// t4", a label of two lines 70 wide: 2 37 72 69; "Vicon t4" wider
    /// than the icon, 43: label 0 5 43 37). Version 5's are
    /// `icon_item_rects`' (13 0 61 55 of 75).
    fn with_state(&self, index: usize, at: crate::win32::gfx::Rect, rects: ItemRects) -> ItemRects {
        use crate::win32::gfx::Rect;
        if let (LVS_ICON, true) = (self.view, self.themed) {
            let (iw, ih) = self.image.unwrap_or((0, 0));
            let beside = (self.spacing().0 - iw) / 2;
            let top = at.top - 2;
            let high = self.large_state.map_or(0, |(_, height)| height).max(self.kept_state);
            let icon = Rect::new(at.left - beside, top, at.left + beside + iw + self.state_room(), top + ih.max(high) + 4);
            let (label_width, label_height) = (rects.label.width(), rects.label.height());
            let label = Rect::sized(icon.left + (icon.width() - label_width) / 2, icon.bottom + 1, label_width, label_height);
            let bounds = icon.union(&label);
            let state = self.large_state.map(|(width, height)| Rect::sized(at.left, at.top + (ih - height).max(0) / 2, width, height));
            return ItemRects { bounds, icon, label, select: bounds, state, text: label };
        }
        if let (LVS_ICON, Some((width, height))) = (self.view, self.large_state) {
            let iw = self.image.map_or(0, |i| i.0);
            let (left, bottom) = (rects.icon.left + (rects.icon.width() - iw) / 2, rects.icon.bottom - 2);
            // (#1253: the bounds reach the state images' width further
            // left, from the icon's or the label's left, while the item
            // has a state image; their top and the rest stay.)
            let bounds = if self.stated.get(index).copied().unwrap_or(false) { Rect::new(rects.bounds.left - width, rects.bounds.top, rects.bounds.right, rects.bounds.bottom) } else { rects.bounds };
            return ItemRects { bounds, state: Some(Rect::new(left - width, bottom - height, left, bottom)), ..rects };
        }
        let Some((width, _)) = self.state else { return rects };
        match self.view {
            LVS_LIST => {
                let room = self.state_room();
                let icon = rects.icon.offset(room, 0);
                let label = Rect::new(icon.right, at.top, at.right.max(icon.right), at.bottom);
                let text = Rect::new(label.left, label.top, (label.left + rects.text.width()).min(label.right), label.bottom);
                let state = Some(Rect::new(at.left, at.top, at.left + width, at.bottom));
                // (The select bounds from the image, but from the cell's
                // left under version 6's Explorer theme: #1277, lv1277
                // "Explorer, state images" select 0 0 224 17 where the
                // icon is 19 0 19 17.)
                let select = if self.explorer { at } else { Rect::new(icon.left, at.top, at.right, at.bottom) };
                ItemRects { bounds: at, icon, label, select, state, text }
            }
            LVS_SMALLICON if !self.themed && self.stated.get(index).copied().unwrap_or(false) => {
                let state = Rect::new(rects.icon.left - width, rects.icon.top, rects.icon.left, rects.icon.bottom);
                ItemRects { bounds: rects.bounds.union(&state), state: Some(state), ..rects }
            }
            _ => rects,
        }
    }

    /// Where item `index`'s state image is drawn, and its index in the
    /// state list (#1219): at the state images' left, in version 6's
    /// small icons after the Explorer theme's 4 ("Vsmall E S16 X16 I1"
    /// drawn at 6 and the small image at 25, of an icon rectangle 2 2 41
    /// 21); nothing for state image index 0.
    pub(super) fn state_image_at(&self, rects: &ItemRects, state: u32) -> Option<(i32, i32, i32)> {
        let index = ((state & LVIS_STATEIMAGEMASK) >> 12) as i32;
        if index == 0 {
            return None;
        }
        // (Large icons: where it is hit, #1237 and #1245; version 5's
        // with no large images from the image's top, where it is hit
        // above it, #1253: lv1245 "Vicon S16 X16 I1" ink at 5..21 from 2
        // down to the label, hit from -14 to 2.)
        if let (LVS_ICON, Some(at)) = (self.view, rects.state) {
            let top = if self.themed || self.image.is_some() { at.top } else { rects.icon.top + 2 };
            return Some((at.left, top, index - 1));
        }
        let (at, (_, height)) = (rects.state?, self.state?);
        let x = at.left + if matches!(self.v6, Some((true, _))) { 4 } else { 0 };
        Some((x, rects.icon.top + (rects.icon.height() - height).max(0) / 2, index - 1))
    }

    /// The room item `index` at `point` takes among the cells, for where
    /// the others go: its bounds, in version 6's small icons where they
    /// would be without the 2 under the point (#1066; lv1066.c, run
    /// 50547136013: rows of 19 whose bounds are 19 high from 2, one item
    /// to a row).
    fn place_bounds(&self, index: usize, point: (i32, i32), text_width: i32) -> crate::win32::gfx::Rect {
        // (Not version 5's state image left of a small icon, #1219: the
        // items stay where they are, lv1219 "Vsmall C1" at 0,0 0,16.)
        let bounds = self.item_at(index, point, text_width).select;
        if self.v6.is_some() { bounds.offset(0, -2) } else { bounds }
    }

    /// What a hit test finds item `index` by: its parts, but in version
    /// 6's small icons with the Explorer theme the image and label as
    /// without it, and down to the next row (#1066; lv1066.c, run
    /// 50547136013: Segoe UI 9, images of 16, the image 0..16 and the
    /// label 16..42 across, 2..22 down where the bounds are 0 2 46 21).
    /// The state images are hit before them (#1219, lv1219, run
    /// 50844082241: "Vsmall E S16 X16" 2..21 the state image, 21..37 the
    /// image, 37..74 the label, as without the theme); version 6's list
    /// view hits its items' images and labels 3 left of their rectangles,
    /// right after the state images ("Vlist S16 X16": the state image
    /// 0..16, the image 16..32, the label 32..69, where the icon
    /// rectangle is 19 0 35 17).
    /// A list view's labels are hit as `list_label_hit` says.
    fn hit_item(&self, index: usize, text_width: i32) -> ItemRects {
        use crate::win32::gfx::Rect;
        let rects = self.item(index, text_width);
        // (Version 6's large icons with a state list, #1245, lv1245: the
        // image 8 either side of it, as when without, down to the label;
        // the label as far right of its rectangle as half the
        // `state_room`: "Vicon L32 C1" the image
        // 29..77 on rows 0..36, the label 34..71 where its rectangle is
        // 26 37 63 54; "Vicon L32 X16 I1" 32..80 and 37..74 of 28 37 65 54.)
        if let (LVS_ICON, true, Some(state)) = (self.view, self.themed, rects.state.filter(|_| self.large_state.is_some())) {
            let iw = self.image.map_or(0, |i| i.0);
            let beside = ((self.spacing().0 - iw) / 2).min(8);
            let room = self.state_room();
            let image = state.left + room;
            let icon = Rect::new(image - beside, rects.icon.top, image + iw + beside, rects.label.top.max(rects.icon.bottom));
            return ItemRects { icon, text: rects.label.offset(room / 2, 0), ..rects };
        }
        // (Large icons' image down to their label, 2 under the icon
        // rectangle: #1237, lv1237b, "Vicon L32 C1" the image 13..61 on
        // rows 34..37 of an icon rectangle 13 0 61 36, the label from 38.)
        // Version 6's are hit only so far either side of the image, as
        // version 5's, not across the whole icon rectangle (#1208; lv1273
        // "Vicon L32": "hits at y 27: -20:-1/1 13:0/2 61:-1/1" of an icon
        // rectangle 0 0 74 36).
        if self.view == LVS_ICON {
            let (left, right) = match self.themed {
                true => {
                    let iw = self.image.map_or(0, |i| i.0);
                    let beside = ((self.spacing().0 - iw) / 2).min(8);
                    let image = rects.icon.left + (rects.icon.width() - iw) / 2;
                    (image - beside, image + iw + beside)
                }
                false => (rects.icon.left, rects.icon.right),
            };
            let icon = Rect::new(left, rects.icon.top, right, rects.label.top.max(rects.icon.bottom));
            return ItemRects { icon, ..rects };
        }
        if self.view == LVS_LIST {
            let shift = if self.themed && self.state.is_some() { -3 } else { 0 };
            let text = list_label_hit(rects.text.offset(shift, 0), rects.label.right, text_width, self.explorer);
            return ItemRects { icon: rects.icon.offset(shift, 0), text, ..rects };
        }
        let Some((true, _)) = self.v6 else { return rects };
        let iw = self.image.map_or(0, |i| i.0);
        let (top, bottom) = (rects.bounds.top, rects.bounds.top + self.cell.1);
        // (The image from the rectangle's left, where the state image is
        // not: #1237, lv1237b "Vsmall E S16 C1" 2..34 above and under it.)
        let left = rects.icon.left + self.state_room();
        let icon = Rect::new(rects.icon.left, top, left + iw, bottom);
        let text = Rect::new(left + iw, top, left + iw + rects.label.width(), bottom);
        ItemRects { icon, text, ..rects }
    }

    /// Item `index`'s parts in the items' coordinates.
    pub(super) fn content_item(&self, index: usize, text_width: i32) -> ItemRects {
        self.item_at(index, self.point(index), text_width)
    }

    /// Where large or small icons whose labels are `widths` wide reach,
    /// in the items' coordinates: the left and top of the bounds furthest
    /// left and up, and 2 pixels past the right of the item furthest
    /// right and the bottom of the lowest (Windows: 30 small icons 16
    /// high, one to a row, give a vertical range of 0 to 481, run
    /// 50468784227; 12 large icons three to a row of 43, the last's label
    /// 43 wide, a view rectangle of 131 by 154, run 50481418143). None
    /// for no items.
    ///
    /// Version 6's small icons reach 4 past them (#1066; lv1066.c, run
    /// 50547136013: 8 items in rows of 19, the last's bounds ending at
    /// 154, LVM_GETVIEWRECT 0 0 55 158 and SB_VERT 0..157).
    pub(super) fn extent(&self, widths: &[i32]) -> Option<(i32, i32, i32, i32)> {
        let past = if self.v6.is_some() { 4 } else { 2 };
        let mut extent: Option<(i32, i32, i32, i32)> = None;
        for (index, &width) in widths.iter().enumerate() {
            // (Without version 5's state image left of a small icon,
            // #1219: its bar stays, lv1219 "Vsmall C1" SB_VERT 0..481.)
            let b = self.content_item(index, width).select;
            extent = Some(match extent {
                None => (b.left, b.top, b.right + past, b.bottom + past),
                Some(e) => (e.0.min(b.left), e.1.min(b.top), e.2.max(b.right + past), e.3.max(b.bottom + past)),
            });
        }
        extent
    }

    /// Version 6's view rectangle of large or small icons whose labels
    /// are `widths` wide, in the items' coordinates (#1085; lv1066.c's
    /// round lv1085, run 50818262551): large icons' bounds and 2 under
    /// them (six in two columns of 75, bounds 0 0 149 204: 0 0 149 206);
    /// small icons from their points to 4 past their bounds (bounds 0 2
    /// 53 116: 0 0 57 120; with no images, 2 right of the points, 2 2 39
    /// 154: 0 0 43 158). None for no items.
    pub(super) fn view_v6(&self, widths: &[i32]) -> Option<(i32, i32, i32, i32)> {
        let mut view: Option<(i32, i32, i32, i32)> = None;
        for (index, &width) in widths.iter().enumerate() {
            let b = self.content_item(index, width).bounds;
            let r = if self.view == LVS_ICON {
                (b.left, b.top, b.right, b.bottom + 2)
            } else {
                let point = self.point(index);
                (point.0, point.1, b.right + 4, b.bottom + 4)
            };
            view = Some(view.map_or(r, |v| (v.0.min(r.0), v.1.min(r.1), v.2.max(r.2), v.3.max(r.3))));
        }
        view
    }

    /// Whether these are version 6's small icons.
    pub(super) fn small_v6(&self) -> bool {
        self.v6.is_some()
    }

    /// Item `index`'s parts, its label `text_width` wide.
    pub(super) fn item(&self, index: usize, text_width: i32) -> ItemRects {
        let rects = self.content_item(index, text_width);
        let (dx, dy) = (-self.origin.0, self.top - self.origin.1);
        ItemRects {
            bounds: rects.bounds.offset(dx, dy),
            icon: rects.icon.offset(dx, dy),
            label: rects.label.offset(dx, dy),
            select: rects.select.offset(dx, dy),
            state: rects.state.map(|s| s.offset(dx, dy)),
            text: rects.text.offset(dx, dy),
        }
    }

    /// Where item `index`'s image is drawn: inside its icon rectangle
    /// (large icons: at the item's point, 2 under the rectangle's top;
    /// version 6's small icons at its right, after the Explorer theme's 4
    /// and the state images, #1219: "Vsmall E S16" drawn at 6 of an icon
    /// rectangle 2 2 22 21, "Vsmall S16 X16" at 21 of 2 2 37 21; lv1219,
    /// run 50844082241).
    pub(super) fn image_at(&self, rects: &ItemRects) -> (i32, i32) {
        let iw = self.image.map_or(0, |i| i.0);
        // (Version 6's large icons with a state list: after the state
        // image and 3, at the icon rectangle's top and 2, however tall the
        // state images; #1245, lv1245 "Vicon L32 X48 I1" ink at 72..103
        // from 2 down.)
        if let (LVS_ICON, true, Some(state)) = (self.view, self.themed, rects.state.filter(|_| self.large_state.is_some())) {
            return (state.left + self.state_room(), rects.icon.top + 2);
        }
        if self.view == LVS_ICON {
            (rects.icon.left + (rects.icon.width() - iw) / 2, rects.icon.top + 2)
        } else {
            let left = if self.v6.is_some() { rects.icon.right - iw } else { rects.icon.left };
            // (Version 5's small icons at the icon rectangle's top in a
            // row the font makes taller, #1319: lv1298 "Vsmall o1 Fa p",
            // an image of 16 in 0 0 16 24, its first row at 0.)
            if self.view == LVS_SMALLICON && self.v6.is_none() {
                return (left, rects.icon.top);
            }
            (left, rects.icon.top + (rects.icon.height() - self.image.map_or(0, |i| i.1)).max(0) / 2)
        }
    }

    /// Whether the state list is the check boxes' own (drawn as check
    /// boxes, not as the list's images): version 5's are drawn 2 into
    /// their images ("Vlist C1" ink at 2..14 of 0..16), version 6's at
    /// their left (1..11 of 0..13, the theme's box; lv1219).
    pub(super) fn check_box_left(&self, x: i32) -> Option<i32> {
        self.check_boxes.then_some(x + if self.themed { 0 } else { 2 })
    }

    /// Where the check box of a state image drawn at `x`, `y` goes: 13
    /// square at `check_box_left`, in the middle of the icon rectangle's
    /// height; version 5's large icons' 2 into the image and as big as it
    /// less 3 (#1253; lv1245, run 50863640659: "Vicon L32 C1" ink at
    /// -9..20 and 4..33 of check boxes of 32 drawn at -11,2, "Vicon L16
    /// C1" 7..20 and 4..17 of 16 at 5,2).
    pub(super) fn check_box_at(&self, rects: &ItemRects, x: i32, y: i32) -> Option<crate::win32::gfx::Rect> {
        use crate::win32::gfx::Rect;
        let left = self.check_box_left(x)?;
        if let (LVS_ICON, false, Some((width, height))) = (self.view, self.themed, self.large_state) {
            return Some(Rect::new(left, y + 2, x + width - 1, y + height - 1));
        }
        Some(Rect::sized(left, rects.icon.top + (rects.icon.height() - 13).max(0) / 2, 13, 13))
    }
}

/// The list's client area as it would be without its scroll bars, under
/// its header.
fn room_without_bars(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    let room = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), |w| {
        let (l, t, r, b) = user::nc_insets_for(w.style & !(user::WS_VSCROLL | user::WS_HSCROLL), w.ex_style, false);
        (w.width - l - r, w.height - t - b)
    });
    (room.0, room.1 - header_height(ctx, hwnd))
}

/// The room `room` (a client area under its header) of large and small
/// icons for their lines: version 6's LVS_ALIGNLEFT columns are as high
/// as fit above the horizontal bar, whether the bar is there or not, as a
/// list view's are (#1307; Windows Server 2025, `scripts/windows-oracle/
/// lv1066.c` rounds lv1084 and lv1085, runs 50804595342 and 50818262551:
/// in a client 86 high, small icons three of 19 to a column, "items 12: 0
/// 2 395 59", where version 5's go five of 17; 30 large icons of 43 one
/// to a column, SB_HORZ 0..1290, where version 5's go two, 0..646).
/// Version 5's, and any with LVS_NOSCROLL, take the room as it is.
fn columns_room(ctx: &ApiContext, hwnd: u32, room: (i32, i32)) -> (i32, i32) {
    let style = list_style(ctx, hwnd);
    if !ctx.shared.borrow().uxtheme.themed || style & (LVS_ALIGNLEFT | LVS_NOSCROLL) != LVS_ALIGNLEFT {
        return room;
    }
    (room.0, room_without_bars(ctx, hwnd).1 - user::SCROLL_SIZE)
}

/// The room large and small icons added take their places in: the
/// client area under its header as it is now (`columns_room`).
pub(super) fn icon_room(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    let (width, height) = client_size(ctx, hwnd);
    columns_room(ctx, hwnd, (width, height - header_height(ctx, hwnd)))
}

/// How many cells of `cell` a line of a client area `room` holds: across
/// for rows, down with LVS_ALIGNLEFT (`down`).
fn slots_per_line(room: (i32, i32), cell: (i32, i32), down: bool) -> i32 {
    if down { room.1 / cell.1.max(1) } else { room.0 / cell.0.max(1) }.max(1)
}

/// Note the view the items are laid out in (#977): from large icons to
/// small ones or back the items take new places; leaving large icons
/// measures a list view's column again (#976: Windows' is then the small
/// images, the widest label and 12: 51 for a label of 39, 67 with
/// images of 16, where it was 96).
///
/// When the column is measured (#1205; Windows Server 2025 and 2022,
/// lv1066.c rounds lv1124, lv1125b and lv1205, run 50827234073): the
/// state images, the small images' room, the widest label and 12.
/// Version 5 measures it where the list leaves large icons, and where
/// it comes to small icons or large icons and the icon view it was last
/// in was the other of the two (`small_placed`, small icons for a list
/// made in them and large icons for any other): "Vlist Vsmall" and
/// "Vreport Vsmall" 51 x 16, "Vlist S16 S0 Vsmall" 67 x 17, "Vsmall
/// Vicon" 51 x 16, "Vsmall S16 Vlist Vicon" 67 x 17, "Vicon X32 Vsmall"
/// 83 x 33; not "Vsmall Vlist Vsmall" (96 x 16), "Vlist Vicon" (96 x
/// 16) or "Vlist Vsmall S16 Vlist Vsmall" (112 x 17). Version 6
/// measures it for its list view alone, at each change into it ("Vsmall
/// Vlist" 51 x 16, "Vsmall X16 Vlist" 70 x 17 with the state images and
/// 3, "Vsmall S16 X32 Vlist" 102 x 33); its small icons are counted
/// again instead (`count_column`). Its report view goes on answering
/// the width of the view it came from ("Vsmall Vlist Vreport" 51 x 19,
/// "Vsmall X16 Vreport" 96 x 19), but from large icons the large
/// images, the state images, the widest label and 12 ("Vicon L32
/// Vreport" 83 x 19, "Vicon L32 S16 Vreport" 83 too, "Vicon X16
/// Vreport" 70, "Vicon S16 Vreport" 51), and its large icons the width
/// of the view before ("Vsmall S16 Vlist Vicon" 67 x 16, "Vicon L32
/// Vreport Vicon" 83 x 33).
pub(super) fn note_view(ctx: &ApiContext, hwnd: u32) {
    let view = view_of(ctx, hwnd);
    let Some(was) = with_list(ctx, hwnd, |list| list.shown_view.replace(view)) else {
        with_list(ctx, hwnd, |list| list.small_placed = view == LVS_SMALLICON);
        return;
    };
    if was == view {
        return;
    }
    let v6 = ctx.shared.borrow().uxtheme.themed;
    let widest = |ctx: &ApiContext| icon_widths(ctx, hwnd, &ListFont::of(ctx, hwnd)).into_iter().max().unwrap_or(0) + LIST_LABEL_PADDING;
    // (The column of the view left, as many to a row as the client area
    // holds now: where version 6's small icons are first put, #1214.)
    let mut column = 0;
    // (Version 6's large icons' spacing is taken again, #1084, from
    // the lists as they are, #1125, which also forgets the room of small
    // images taken away, #1124; then its small icons' rows are measured
    // again, #1087. A list coming to large icons goes on answering the
    // small spacing's width it answered before, #1187.)
    if v6 {
        let before = small_answer(ctx, hwnd, was).0;
        let state = |list: &super::listview::ListView| {
            let live = list.images[2] != 0 || list.ex_style & LVS_EX_CHECKBOXES != 0;
            if live && list.image_rooms[2].0 > 0 { list.image_rooms[2].0 + 3 } else { 0 }
        };
        // (From large icons the large images' room the list kept, the
        // small images it has, the state images, the widest label and
        // 12: "Vicon L32 Vsmall", "Vicon L16 L0 Vsmall", "Vicon S16
        // Vsmall" and "Vicon X16 Vsmall" one to a row, "Vicon S16 S0
        // Vsmall" two. Both images together not measured.)
        if was == LVS_ICON {
            let labels = widest(ctx);
            let small = list_image(ctx, with_list(ctx, hwnd, |list| list.images[1]), -1).0.map_or(0, |size| size.0);
            column = with_list(ctx, hwnd, |list| list.image_rooms[0].0 + small + state(list) + labels);
        } else {
            column = before;
        }
        measure_icon_spacing(ctx, hwnd, true, true);
        match view {
            LVS_ICON => with_list(ctx, hwnd, |list| list.small_in_icons = Some((before, 0))),
            LVS_REPORT if was == LVS_ICON => {
                let labels = widest(ctx);
                with_list(ctx, hwnd, |list| list.report_width = Some(list.image_rooms[0].0 + state(list) + labels));
            }
            LVS_REPORT => with_list(ctx, hwnd, |list| list.report_width = Some(before)),
            LVS_LIST => {
                count_column(ctx, hwnd);
                let labels = widest(ctx);
                with_list(ctx, hwnd, |list| list.measured_column = Some(list.state_counted + list.image_rooms[1].0 + labels));
                // (From small icons LVM_SETCOLUMNWIDTH's column gives way
                // to the column as made, #1285; lv1299: "Vlist t4 i11
                // Vsmall Vlist" 96, "Vlist S16 i11 Vsmall Vlist" 112;
                // from report view and large icons it stays, 60.)
                if was == LVS_SMALLICON {
                    with_list(ctx, hwnd, |list| {
                        if list.list_column.take().is_some() {
                            list.measured_column = None;
                        }
                    });
                }
            }
            _ => count_column(ctx, hwnd),
        }
    }
    measure_small_rows(ctx, hwnd);
    retake_small_left(ctx, hwnd, Retake::Again);
    if !v6 {
        carry_order(ctx, hwnd, view);
        let placed = with_list(ctx, hwnd, |list| {
            let placed = list.small_placed;
            list.small_placed = match view {
                LVS_ICON => false,
                LVS_SMALLICON => true,
                _ => placed,
            };
            placed
        });
        if was == LVS_ICON || (view == LVS_ICON && placed) || (view == LVS_SMALLICON && !placed) {
            let labels = widest(ctx);
            with_list(ctx, hwnd, |list| list.measured_column = Some(list.image_rooms[2].0 + list.image_rooms[1].0 + labels));
        } else if view == LVS_LIST {
            // (Into a list view from report view or small icons the
            // column only widens to the labels as they are, #1285;
            // lv1299: "Vlist t4 Vreport Vlist" and "Vsmall t4 Vlist" 135,
            // "Vlist i1 i7 Vreport Vlist" stays 205.)
            let labels = with_list(ctx, hwnd, |list| list.image_rooms[2].0 + list.image_rooms[1].0) + widest(ctx);
            let now = list_column_now(ctx, hwnd, false);
            with_list(ctx, hwnd, |list| list.measured_column = Some(now.max(labels)));
        }
    }
    if matches!((was, view), (LVS_ICON, LVS_SMALLICON) | (LVS_SMALLICON, LVS_ICON)) {
        with_list(ctx, hwnd, |list| {
            list.free_slot = 0;
            list.items.kept.iter_mut().for_each(|item| item.place = None);
        });
    }
    // (Version 6's small icons come to their cells past those of the
    // column of the view left, and the list with its origin at 0 is
    // then kept inside its view: `place_small_again`, `sync_list_scroll`,
    // #1214.)
    // (Version 6's origin is 0,0 at any change of view, as LVM_SETVIEW
    // has it in both: "Vlist L32 Vicon Vlist L16 Vsmall Vicon" large
    // icons at 0,0 after small icons at 283.)
    small_from_start(ctx, hwnd);
    if v6 {
        if view == LVS_SMALLICON && list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0 && !with_list(ctx, hwnd, |list| list.items.is_virtual()) {
            place_small_again(ctx, hwnd, Before::Column(column), false);
        }
        let down = if view == LVS_SMALLICON { SMALL_ABOVE } else { 0 };
        with_list(ctx, hwnd, |list| (list.scrolled, list.scrolled_across) = (down, 0));
    }
}

/// Version 5's large and small icons under LVS_AUTOARRANGE coming to
/// `view` from the other of the two (through the list and report views
/// too) are arranged in the order of their places in the view they were
/// placed in: by that view's rows, its cells' height, then across
/// (`icon_order`), not the new view's (#1317, #1272; Windows Server 2025
/// and 2022, `scripts/windows-oracle/lv1066.c` rounds lv1125, lv1205 and
/// lv1308, runs 50810622124, 50827234073 and 50909783438,
/// `testdata/lv1308-windows.txt`): large icons held at 21,2 64,2 107,2
/// 21,45 64,45 under a spacing of 59 are all of one row, so "Vicon L16
/// Vsmall" goes 0, 3, 1, 4, 2 by x, two to a row of 51: 0,0 0,16 0,32
/// 51,0 51,16 (and "Vicon L32 S16 Vreport Vsmall" in rows of 75), where
/// "Vicon Vsmall" in rows of 43 goes 0 to 4; back in large icons "Vicon
/// L16 Vsmall Vicon" goes by the small icons' rows of 16, 0, 3, 1, 4, 2:
/// 21,2 21,61 21,120 80,2 80,61, and "Vsmall o1 Vicon" (item 4 put
/// second) 0, 4, 1, 2, 3. Version 6 lays them out by their indexes
/// (#1308); a list without LVS_AUTOARRANGE takes its cells by the
/// items' indexes, as before (not measured).
fn carry_order(ctx: &ApiContext, hwnd: u32, view: u32) {
    let from = if with_list(ctx, hwnd, |list| list.small_placed) { LVS_SMALLICON } else { LVS_ICON };
    let placed = with_list(ctx, hwnd, |list| !list.items.is_virtual() && list.items.kept.iter().any(|item| item.place.is_some()));
    if !matches!(view, LVS_ICON | LVS_SMALLICON) || view == from || !placed || list_style(ctx, hwnd) & LVS_AUTOARRANGE == 0 {
        return;
    }
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let order = icon_order(&IconLayout::of(ctx, hwnd, from, &font, &widths));
    with_list(ctx, hwnd, |list| list.carried_order = order);
}

/// How far version 6's small icons' bounds are under their points: their
/// LVM_GETORIGIN is `scrolled` less it (#1066).
pub(super) const SMALL_ABOVE: i32 = 2;

/// Large and small icons take their places (#977; Windows, lvicon927.c,
/// run 50481418143, and lv977.c, run 50496805347). Each item keeps a
/// place of its own: an item added takes the first cell no item's bounds
/// overlap from the one after the last an item took (`free_slot`; from
/// the first after LVM_SETITEMPOSITION: two added after items were moved
/// go to the first two free cells), the cells as many to a line as the client area held when it
/// was added (`ListView::room`: 30 icons placed three to a row of 43 in
/// a client area 129 wide, one added after the view was made 300 wide
/// goes to the fourth cell of the sixth row of six, the first free from
/// cell 30; in columns, LVS_ALIGNLEFT, two to a column of 96 until the
/// horizontal bar leaves 79, then one), and the items stay where they
/// are when the view's size or the spacing changes, or another goes.
/// With LVS_AUTOARRANGE they are arranged (`arrange_icons`) each time.
/// A virtual list's items are at their cells by their index.
pub(super) fn place_icons(ctx: &ApiContext, hwnd: u32) {
    let view = view_of(ctx, hwnd);
    if !matches!(view, LVS_ICON | LVS_SMALLICON) || with_list(ctx, hwnd, |list| list.items.is_virtual() || list.items.len() == 0) {
        return;
    }
    if list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0 {
        let held = with_list(ctx, hwnd, |list| (list.arrangement_held == Some(view) || list.scroll_held) && list.items.kept.iter().all(|item| item.place.is_some()));
        if held {
            return;
        }
        return arrange_icons(ctx, hwnd);
    }
    // (Version 6 lays items no program put anywhere out again in other
    // cells without LVS_AUTOARRANGE too, #1308: `arrange_icons`.)
    let relaid = ctx.shared.borrow().uxtheme.themed && with_list(ctx, hwnd, |list| !list.moved && list.arranged_cell.is_some());
    let all_placed = with_list(ctx, hwnd, |list| list.items.kept.iter().all(|item| item.place.is_some()));
    if all_placed && !relaid {
        return;
    }
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    if relaid && with_list(ctx, hwnd, |list| list.arranged_cell != Some(layout.cell)) {
        return arrange_icons(ctx, hwnd);
    }
    if all_placed {
        return;
    }
    let room = with_list(ctx, hwnd, |list| list.room).unwrap_or_else(|| icon_room(ctx, hwnd));
    let per_line = slots_per_line(room, layout.cell, layout.down);
    // The cells each item's bounds overlap.
    let mut taken = std::collections::HashSet::new();
    let take = |bounds: crate::win32::gfx::Rect, taken: &mut std::collections::HashSet<i64>| {
        if bounds.is_empty() {
            return;
        }
        let (cw, ch) = (layout.cell.0.max(1), layout.cell.1.max(1));
        let (columns, rows) = (bounds.left.div_euclid(cw).max(0)..=(bounds.right - 1).div_euclid(cw), bounds.top.div_euclid(ch).max(0)..=(bounds.bottom - 1).div_euclid(ch));
        for column in columns {
            for row in rows.clone() {
                let (along, across) = if layout.down { (row, column) } else { (column, row) };
                if along < per_line {
                    taken.insert(i64::from(across) * i64::from(per_line) + i64::from(along));
                }
            }
        }
    };
    for (index, place) in layout.places.iter().enumerate() {
        if let Some(point) = place {
            take(layout.place_bounds(index, *point, widths.get(index).copied().unwrap_or(0)), &mut taken);
        }
    }
    let mut next = with_list(ctx, hwnd, |list| list.free_slot);
    let mut placed = Vec::new();
    for (index, place) in layout.places.iter().enumerate() {
        if place.is_some() {
            continue;
        }
        let mut slot = next;
        while taken.contains(&slot) {
            slot += 1;
        }
        let point = layout.point_in(icon_cell(slot.min(i64::from(i32::MAX)) as usize, per_line, layout.down, layout.cell));
        take(layout.place_bounds(index, point, widths.get(index).copied().unwrap_or(0)), &mut taken);
        placed.push((index, point));
        next = slot + 1;
    }
    with_list(ctx, hwnd, |list| {
        list.free_slot = next;
        for (index, point) in placed {
            if let Some(item) = list.items.kept.get_mut(index) {
                item.place = Some(point);
            }
        }
    });
}

/// Version 5's large icons under LVS_AUTOARRANGE stay where they are
/// when images, a state list or check boxes are given, though the
/// spacing they set is another, until something arranges them again: a
/// spacing set, WM_SETTINGCHANGE, another view or style, a size, items
/// added, deleted, moved or sorted or LVM_ARRANGE, from where they were
/// held (not a click: lv1237 "Vicon L32 C1 Bs Bi Bl" stays) (#1253;
/// Windows Server 2025 and 2022, `scripts/windows-oracle/lv1066.c`
/// rounds lv1125 and lv1245, runs 50810622124 and 50863640659: "Vicon
/// L32" stays at 21,2 64,2 107,2 21,45 64,45, the cells of 43, with a
/// spacing of 75, and after C1, X16, I1 and a longer label; "Vicon L32
/// T" and "P" arrange them, "Vicon L32 C1 T" at 40,2 40,152 ...).
/// Version 6 arranges them at once. Called before message `msg` is
/// handled (`after` false), where it holds them, and after, where it lets
/// them go: the message handled with the items where they were held
/// ("Vicon L32 P": the items in the order of their cells of 43, 14,2
/// 74,2 14,42). Held so, large icons keep their bars too (#1317;
/// lv1308, run 50909783438: "Vicon P L32" at 30,2 90,2 with SB_VERT
/// 0..584 as after P, though their labels now reach past the client
/// area's right: `sync_list_scroll`).
///
/// Version 5's small icons are held the same way, and by WM_SETFONT too
/// (#1319; lv1066.c rounds lv1124, lv1125, lv1205, lv1298 and lv1308,
/// runs 50814177245, 50810622124, 50827234073, 50909252860 and
/// 50909783438): items placed in rows of 16 (Segoe UI 9, no images) stay
/// 16 apart after small images of 16 ("Vsmall o1" 0,0 0,16 0,32 with
/// bounds 17 high, so they overlap by a row), of 32, a state list or
/// check boxes ("Vsmall S16 X32", "Vsmall S16 S0 C1" 0,16), and after
/// Arial -20 ("Vsmall o1 Fa" 0,16, bounds 24 high) or Tahoma 8 ("Vsmall
/// Ft" 0,16 in rows of 14); a change to the list or report view and
/// back leaves them ("Vsmall S16 S0 Vlist Vsmall", "Mlist Msmall" 0,16).
/// WM_SETTINGCHANGE, LVM_SETICONSPACING, LVM_SETITEMPOSITION32 and the
/// large icons arrange them in the rows the font and images make ("Vsmall
/// S16 T", "P", "Vsmall S16 o3" 0,17; "Vsmall S16 Vicon S0 Vsmall" 0,0
/// 67,0 0,17).
pub(super) fn hold_arrangement(ctx: &ApiContext, hwnd: u32, msg: u32, after: bool) {
    match msg {
        0x1003 | 0x1036 | 0x0030 if !after => {
            let v5 = !ctx.shared.borrow().uxtheme.themed;
            let view = view_of(ctx, hwnd);
            let held = matches!((msg, view), (0x1003 | 0x1036, LVS_ICON) | (_, LVS_SMALLICON));
            let placed = with_list(ctx, hwnd, |list| list.arrangement_held != Some(view) && !list.items.is_virtual() && list.items.len() > 0);
            if v5 && held && placed && list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0 {
                settle_icons(ctx, hwnd);
                with_list(ctx, hwnd, |list| (list.arrangement_held, list.bars_held) = (Some(view), true));
            }
        }
        // (A change of view lets them go when it is to large icons, or
        // takes LVS_AUTOARRANGE away; small icons held stay through the
        // list and report views, and the sizes their bars give the client
        // area on the way: a size of the window unmeasured, #1319.)
        0x007D | 0x108E if after => {
            with_list(ctx, hwnd, |list| list.scroll_held = false);
            if view_of(ctx, hwnd) == LVS_ICON || list_style(ctx, hwnd) & LVS_AUTOARRANGE == 0 {
                with_list(ctx, hwnd, |list| list.arrangement_held = None);
            }
        }
        0x0005 if after => {
            let view = view_of(ctx, hwnd);
            with_list(ctx, hwnd, |list| {
                list.scroll_held = false;
                list.arrangement_held = list.arrangement_held.filter(|&held| held != view || view != LVS_ICON);
            });
        }
        0x001A | 0x1007 | 0x1008 | 0x1009 | 0x100F | 0x1016 | 0x1030 | 0x1031 | 0x1035 | 0x104D | 0x106B if after => {
            with_list(ctx, hwnd, |list| {
                list.arrangement_held = None;
                list.scroll_held = false;
            });
        }
        _ => {}
    }
}

/// Version 5's large and small icons under LVS_AUTOARRANGE stay where
/// they are when the view scrolls (OTW arranges them each time it lays
/// them out, by the origin: `arrange_icons`), until something else
/// arranges them (`hold_arrangement`: a size too, in both views)
/// (#1207; Windows, lv1066.c rounds lv1300, lv1207 and lv1085, runs
/// 50903915099, 50980062175 and 50818262551: eight small
/// icons in rows of 17 under SB_VERT 0..137 page 66 at 0 stay so for
/// LVM_SCROLL 0,-3; twelve large icons in a column arranged from the
/// origin at 35 keep their left at the client's after 6,6; the window
/// made 400 x 300 lays eight small icons in rows across, bottom 51).
pub(super) fn hold_while_scrolled(ctx: &ApiContext, hwnd: u32) {
    let view = view_of(ctx, hwnd);
    if ctx.shared.borrow().uxtheme.themed || !matches!(view, LVS_ICON | LVS_SMALLICON) || list_style(ctx, hwnd) & LVS_AUTOARRANGE == 0 {
        return;
    }
    settle_icons(ctx, hwnd);
    with_list(ctx, hwnd, |list| {
        if !list.items.is_virtual() && list.items.len() > 0 && list.items.kept.iter().all(|item| item.place.is_some()) {
            list.scroll_held = true;
        }
    });
}

/// The items added take their places now, in the room the view has
/// (what Windows does when it is next asked where its items are:
/// LVM_GETITEMRECT, a hit test, the paint, ...).
pub(super) fn settle_icons(ctx: &ApiContext, hwnd: u32) {
    note_view(ctx, hwnd);
    place_icons(ctx, hwnd);
    with_list(ctx, hwnd, |list| (list.room, list.carried_order) = (None, Vec::new()));
}

/// The order large and small icons are arranged and snapped in (#977,
/// #989): by their points' rows, then x (with LVS_ALIGNLEFT by columns,
/// then y), those with no place yet last in the order of the items. A
/// large icon's row is its y divided by the cells' height, rounded toward
/// 0 (so -1 is in the first row with 0; Windows, lv977.c, run
/// 50496805347: points 21,2, 100,50, 3,4, -20,300, -1,-1, 96,152, 21,77
/// and 21,152 in rows of 75 go 4, 2, 0, 1, 6, 7, 5, 3, and in columns 4,
/// 0, 2, 3, 1, 6, 7, 5; lv989.c, run 50504499585: small icons at 0,0,
/// 96,0, 192,0, 96,2 go 0, 1, 3, 2), those at one point in the order of
/// the items.
fn icon_order(layout: &IconLayout) -> Vec<usize> {
    let mut order: Vec<usize> = (0..layout.places.len()).collect();
    let (cw, ch) = (layout.cell.0.max(1), layout.cell.1.max(1));
    order.sort_by_key(|index| match layout.places[*index] {
        Some((x, y)) if layout.down => (false, x / cw, y),
        Some((x, y)) => (false, y / ch, x),
        None => (true, 0, 0),
    });
    order
}

/// Large and small icons arranged (LVM_ARRANGE, LVS_AUTOARRANGE; #977):
/// in their cells one after another (`icon_order`), as many to a line as
/// the client area without its bars holds (Windows, lvicon927.c, run
/// 50481418143: two of 43 to a row of a client area 79 wide beside a bar
/// of 17). An item skips each cell that overlaps the one placed before
/// it where that one shows, scrolled by the origin (#989; Windows,
/// lv989.c, run 50504499585: with the origin at -28 large icons of 75
/// go to every other cell, 21, 171 and 321 in a row of five, and one
/// to a row of two; at -13 their bounds, 48 wide from 13, end short of
/// the next cell and nothing is skipped; small icons with the origin at
/// -50,-30 go every third row down; a label of 111 at -34, LVS_NOLABELWRAP,
/// sends the next item to the second row). (Under LVS_AUTOARRANGE an
/// item LVM_SETITEMPOSITION moves to 3,4 goes first, one moved to
/// -20,300 last.)
///
/// Version 6 (#1308; Windows Server 2025 and 2022, `scripts/windows-
/// oracle/lv1066.c` round lv1308, runs 50909408575 and 50909783438,
/// `testdata/lv1308v6-windows.txt`) lays items out again in other cells
/// (new images, a spacing, check boxes) in the order of their indexes,
/// with LVS_AUTOARRANGE or without, unless the program put one somewhere
/// since they were last arranged under LVS_AUTOARRANGE: "Vicon L32" from
/// 21,2 64,2 107,2 21,45 64,45 to 21,2 21,77 21,152 21,227 21,302, and
/// item 4 put at 3,4 and arranged first by LVS_AUTOARRANGE turned on is
/// back last ("Vicon z0 o1 z1 L32", also after LVM_ARRANGE, and after
/// LVS_AUTOARRANGE was taken away again: "z0 o1 z1 z0 L32"). In the same
/// cells (WM_SETTINGCHANGE, a font, the theme, LVM_SETVIEW of the same
/// view) they stay as they are; LVM_ARRANGE, LVS_AUTOARRANGE turned on
/// and items put somewhere ("Vicon z0 o3 L32 z1": by their places in rows
/// of the new cells, 21,2 21,152 21,302 21,77 21,227) go by their places.
pub(super) fn arrange_icons(ctx: &ApiContext, hwnd: u32) {
    let view = view_of(ctx, hwnd);
    if !matches!(view, LVS_ICON | LVS_SMALLICON) || with_list(ctx, hwnd, |list| list.items.is_virtual()) {
        return;
    }
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    let (dx, dy) = (-layout.origin.0, layout.top - layout.origin.1);
    let auto = list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0;
    let by_index = layout.themed && with_list(ctx, hwnd, |list| !list.moved && list.arranged_cell.is_some_and(|cell| cell != layout.cell));
    // (Version 6's small icons each from the cell it was last placed
    // again in, #1214: past where the others still were.)
    let small = layout.small_v6() && auto;
    if small && with_list(ctx, hwnd, |list| core::mem::take(&mut list.small_again)) {
        place_small_again(ctx, hwnd, Before::Places(&layout.places), by_index);
    }
    let from = if small { with_list(ctx, hwnd, |list| list.small_from.clone()) } else { Vec::new() };
    let mut points = Vec::new();
    let (mut slot, mut before): (usize, Option<crate::win32::gfx::Rect>) = (0, None);
    // (Version 6's large icons go on to the next cell however far down
    // the one before reaches, with a state list or without: #1245, lv1245,
    // "Vicon L32 C1 P" at 14,2 14,42 14,82 with bounds 54 high and cells
    // of 40; #1208, lv1124 "Vicon L32 P" 14,2 74,2 14,42 74,42 14,82,
    // bounds 0 0 60 54.)
    let overlap = !(view == LVS_ICON && layout.themed);
    // (Version 5's items come from the other icon view in the order of
    // their places there, `carry_order`, #1317, until they settle there:
    // the bars' arrangement, `sync_list_scroll`, leaves them unplaced.)
    let carried = with_list(ctx, hwnd, |list| list.carried_order.clone());
    let order = match () {
        _ if by_index => (0..layout.places.len()).collect(),
        _ if carried.len() == layout.places.len() => carried,
        _ => icon_order(&layout),
    };
    for (nth, index) in order.into_iter().enumerate() {
        let cell = |slot: usize| icon_cell(slot, layout.per_line, layout.down, layout.cell);
        slot = slot.max(from.get(nth).copied().unwrap_or(0));
        while overlap && before.is_some_and(|shown| !cell(slot).intersect(&shown).is_empty()) {
            slot += 1;
        }
        let point = layout.arranged_point(index, cell(slot), widths.get(index).copied().unwrap_or(0));
        before = Some(layout.place_bounds(index, point, widths.get(index).copied().unwrap_or(0)).offset(dx, dy));
        points.push((index, point));
        slot += 1;
    }
    with_list(ctx, hwnd, |list| {
        list.free_slot = 0;
        for (index, point) in points {
            if let Some(item) = list.items.kept.get_mut(index) {
                item.place = Some(point);
            }
        }
        if layout.themed {
            list.arranged_cell = Some(layout.cell);
            list.moved &= !auto;
        }
    });
    arranged_from_origin(ctx, hwnd);
}

/// Version 5's LVM_ARRANGE and LVS_AUTOARRANGE with the view scrolled
/// right of its items' left (#1207; Windows Server 2025 and 2022, `scripts/windows-oracle/
/// lv1066.c` round lv1207, run 50980062175, `testdata/lv1207-windows.txt`):
/// the items arranged in their cells go right with the origin, until
/// their left is the client's, in rows and in columns alike; down they
/// stay. Large icons with the origin at 35, their bounds 13 right of
/// their cells: 43,2 75 apart, their left at 35 ("LVS_ALIGNLEFT, after
/// 35,20"); at 100,30, 108,2 with the top 30 above the client ("after
/// 0,30, SB_RIGHT"); at 3, 21,2, left alone ("after 3,0"); small icons
/// at 35,18, 35,0 ("LVS_SMALLICON ... after 35,20"). Version 6 leaves
/// them in their cells (lv1207v6, the same run: 21,2 at 35). Under
/// LVS_AUTOARRANGE alike (an item added: 943,2 for the new one and 43,2
/// from the origin at 35); the view scrolled leaves them
/// (`hold_while_scrolled`).
fn arranged_from_origin(ctx: &ApiContext, hwnd: u32) {
    let view = view_of(ctx, hwnd);
    if ctx.shared.borrow().uxtheme.themed || !matches!(view, LVS_ICON | LVS_SMALLICON) || with_list(ctx, hwnd, |list| list.items.is_virtual()) {
        return;
    }
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    let left = layout.places.iter().enumerate().filter_map(|(index, place)| place.map(|point| layout.place_bounds(index, point, widths.get(index).copied().unwrap_or(0)).left)).min();
    let Some(shift) = left.map(|left| layout.origin.0 - left).filter(|&shift| shift > 0) else { return };
    with_list(ctx, hwnd, |list| {
        for item in &mut list.items.kept {
            if let Some(place) = &mut item.place {
                place.0 += shift;
            }
        }
    });
}

/// Where version 6's small icons were before they are placed again
/// (`place_small_again`): at their places, or for a change of view in
/// the cells of a column this wide, as many to a row as the client area
/// holds, as high as the small icons' rows.
pub(super) enum Before<'a> {
    Places(&'a [Option<(i32, i32)>]),
    Column(i32),
}

/// Version 6's small icons placed again under LVS_AUTOARRANGE (#1214):
/// each in their order goes, from the cell after the one before it, to
/// the first cell no other item's bounds overlap where that item still
/// is (`before`; those placed already where they went), and is arranged
/// from there on (`small_from`). Windows Server 2025 and 2022
/// (`scripts/windows-oracle/lv1066.c` rounds lv1124, lv1125, lv1186,
/// lv1201 and lv1205): 30 items one to a row of 19, given small images
/// of 32 (rows of 33), go from 594, the first cell below item 29's
/// bounds at 551 ("Vsmall S32" at 0,594 0,627), and with the Explorer
/// theme's rows of 20 from 580 ("Vsmall E S16"); a state list given or
/// taken away, or check boxes turned on, do the same ("Vsmall X32",
/// "Vsmall S32 X16" back at 0,0). A change into small icons first puts
/// the items in the cells of the column the list measured for the view
/// it leaves, as many to a row as its client area held (two of 51 in
/// 129 beside the bar, from large icons with no images: 15 rows, so
/// from 285, "Vicon Vsmall" and "Vsmall L16 Vlist Vsmall" at 0,285;
/// one of 70 with state images of 16 or 83 with large images of 32: at
/// 0,0). From 285, small images of 32 put items 0 to 19 at 0 to 627,
/// item 20 at 891 below item 29's bounds and the rest after it ("Vsmall
/// S32 S0 Vlist Vsmall S32": SB_VERT 0..1226). Small images taken away,
/// large images, WM_SETFONT and the theme
/// leave them ("Vicon Vsmall F" and "Vsmall S32 S0" stay); LVM_ARRANGE,
/// WM_SETTINGCHANGE and LVM_SETICONSPACING arrange them from the first
/// cell (`small_from_start`).
pub(super) fn place_small_again(ctx: &ApiContext, hwnd: u32, before: Before, by_index: bool) {
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let mut layout = IconLayout::of(ctx, hwnd, LVS_SMALLICON, &font, &widths);
    layout.places = match before {
        Before::Places(places) => places.to_vec(),
        Before::Column(width) => {
            // (As many to a row as the client area holds, beside the
            // vertical bar where their rows need it.)
            let room = room_without_bars(ctx, hwnd);
            let fit = |room: i32| (room / width.max(1)).max(1) as usize;
            let mut per_row = fit(room.0);
            if widths.len().div_ceil(per_row) as i32 * layout.cell.1 > room.1 {
                per_row = fit(room.0 - user::SCROLL_SIZE);
            }
            (0..widths.len()).map(|index| Some(((index % per_row) as i32 * width, (index / per_row) as i32 * layout.cell.1))).collect()
        }
    };
    // (In the order `arrange_icons` takes them: `by_index`, #1308.)
    let order = if by_index { (0..layout.places.len()).collect() } else { icon_order(&layout) };
    // Each item's bounds where it still is: the ones after it in the
    // order are (those before went to cells before its).
    let taken: Vec<Option<crate::win32::gfx::Rect>> = layout.places.iter().enumerate().map(|(index, place)| place.map(|point| layout.place_bounds(index, point, widths.get(index).copied().unwrap_or(0)))).collect();
    let (mut from, mut slot) = (Vec::with_capacity(order.len()), 0);
    let cell = |slot: usize| icon_cell(slot, layout.per_line, layout.down, layout.cell);
    for nth in 0..order.len() {
        while slot < 1 << 24 && order[nth + 1..].iter().any(|&other| taken[other].is_some_and(|rect| !cell(slot).intersect(&rect).is_empty())) {
            slot += 1;
        }
        from.push(slot);
        slot += 1;
    }
    // (None where they go where an arrangement puts them anyway.)
    if from.iter().enumerate().all(|(nth, &slot)| slot == nth) {
        from.clear();
    }
    with_list(ctx, hwnd, |list| list.small_from = from);
}

/// Version 6's small icons are placed again past where they still are
/// when next arranged (`place_small_again`), called before the change:
/// small images given, a
/// state list given or taken away, check boxes turned on or off
/// (#1214: "Vsmall C1 X32 C0" back at 0,0 from 594).
pub(super) fn small_again(ctx: &ApiContext, hwnd: u32) {
    if ctx.shared.borrow().uxtheme.themed && view_of(ctx, hwnd) == LVS_SMALLICON && list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0 {
        // (Where they are before the change: the items not yet asked
        // for take their places first.)
        settle_icons(ctx, hwnd);
        with_list(ctx, hwnd, |list| list.small_again = true);
    }
}

/// Version 6's small icons are arranged from the first cell again
/// (#1214): LVM_ARRANGE, WM_SETTINGCHANGE, LVM_SETICONSPACING ("Vicon
/// Vsmall A", "Vsmall S32 T", "Vsmall S16 X32 P" at 0,0).
pub(super) fn small_from_start(ctx: &ApiContext, hwnd: u32) {
    with_list(ctx, hwnd, |list| (list.small_from, list.small_again) = (Vec::new(), false));
}

/// LVM_ARRANGE(LVA_SNAPTOGRID): each large or small icon goes to its
/// nearest cell, and one that finds the one before it (`icon_order`) in
/// its row there or further on goes to the cell after that one's
/// (#989; Windows, lv989.c, run 50504499585: cells of 43 from a point's
/// x less 21 and y less 2, half a cell or more rounding away from 0,
/// so 42,22 goes to 21,2 and 43,23 to 64,2, -5,-5 to -22,2; an item put
/// at 30,5 before items at 21,2 ... goes to 64,2, the one there to
/// 107,2 and the one there to 150,2, past the client area; with
/// LVS_ALIGNLEFT the items go by columns and still on across, so two
/// may share a cell). The bars stay as they were (`ListView::snapped`).
pub(super) fn snap_icons(ctx: &ApiContext, hwnd: u32) {
    with_list(ctx, hwnd, |list| list.snapped = true);
    let view = view_of(ctx, hwnd);
    if !matches!(view, LVS_ICON | LVS_SMALLICON) || with_list(ctx, hwnd, |list| list.items.is_virtual()) {
        return;
    }
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    let (cw, ch) = (layout.cell.0.max(1), layout.cell.1.max(1));
    let offset = layout.point_in(crate::win32::gfx::Rect::sized(0, 0, cw, ch));
    let nearest = |at: i32, size: i32| if at >= 0 { (at + size / 2) / size } else { (at - size / 2) / size } * size;
    let mut points: Vec<(usize, (i32, i32))> = Vec::new();
    for index in icon_order(&layout) {
        let (x, y) = layout.point(index);
        let mut point = (nearest(x - offset.0, cw) + offset.0, nearest(y - offset.1, ch) + offset.1);
        if let Some((_, before)) = points.last() {
            if before.1 == point.1 && point.0 <= before.0 {
                point.0 = before.0 + cw;
            }
        }
        points.push((index, point));
    }
    with_list(ctx, hwnd, |list| {
        list.free_slot = 0;
        for (index, point) in points {
            if let Some(item) = list.items.kept.get_mut(index) {
                item.place = Some(point);
            }
        }
    });
}

/// The item of an icon view whose cell (x, y) is in, if any.
pub(super) fn icon_item_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, view: u32, x: i32, y: i32) -> Option<usize> {
    settle_icons(ctx, hwnd);
    let font = ListFont::of(ctx, hwnd);
    let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    (0..widths.len()).find(|&i| layout.cell_of(i).contains(x, y))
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

/// Item `index`'s parts in the list's view (LVM_GETITEMRECT); None past
/// the items.
pub(super) fn item_rects(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> Option<ItemRects> {
    let view = view_of(ctx, hwnd);
    let font = ListFont::of(ctx, hwnd);
    if view != LVS_REPORT {
        settle_icons(ctx, hwnd);
        let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
        let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
        return widths.get(index).map(|&width| layout.item(index, width));
    }
    let (columns, top, total) = with_list(ctx, hwnd, |list| (list.columns.clone(), list.top, list.items.len()));
    if index >= total {
        return None;
    }
    let label = display_text(ctx, memory, hwnd, index, 0);
    Some(report_layout(ctx, hwnd, &columns).item(index as i32 - top as i32, font.width(&label)))
}

/// LVM_HITTEST (`subitems` false) and LVM_SUBITEMHITTEST at (x, y): the
/// item there (-1 for none), its subitem and what of it is there
/// (LVHT_*). An item is hit on its checkbox, its image or its label's
/// text (a whole row with LVS_EX_FULLROWSELECT or LVS_OWNERDRAWFIXED); a subitem anywhere in
/// its cell. A miss's subitem is the column at x in the report view (-1
/// past them) and 0 in the others.
///
/// Outside the client (#1260; lv1066.c round lv1260, run 50876277559,
/// in all four views, with and without bars, a header or full-row
/// selection): version 5 answers LVHT_TOLEFT, LVHT_TORIGHT, LVHT_ABOVE
/// and LVHT_BELOW, together in the corners ("-20:-1/48" above and left);
/// version 6 LVHT_NOWHERE ("-20:-1/1"), even where an item's row goes on
/// past the client. Version 5's LVM_SUBITEMHITTEST in the report view
/// left or right of the columns finds nothing there, not a side
/// ("-20:-1/48 -1,-1.-1/1").
///
/// LVM_SUBITEMHITTEST does not stop at the client (#1265; lv1260 and
/// lv1066.c round lv1265, run 50881119493, Server 2025 and 2022 the
/// same): version 6 finds items there by their places in every view
/// (large icons with the bars, client 99 high: "y 570: 0:-1/1
/// 39,39.0/4"), and so does version 5 in a report's columns after the
/// first; there, and in version 6's report and list views, the row is
/// the distance from the first row's top over the row's height
/// truncated toward zero, so a part of a row above the first is the
/// first ("no header", "y -1: 0:-1/1 0,0.0/4"). Version 5 answers rows
/// above that too, as negative items, all but -1 ("far, x 150": "-28:-2.1/4
/// ... -130:-9.1/4", "-12:-1.1/1"). See `subitem_hit` and
/// `list_subitem_hit` for the parts.
pub(super) fn hit_test(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, x: i32, y: i32, subitems: bool) -> (i32, i32, u32) {
    let (width, height) = client_size(ctx, hwnd);
    let view = view_of(ctx, hwnd);
    let report = view == LVS_REPORT;
    let v6 = ctx.shared.borrow().uxtheme.themed;
    let (columns, top, total, ex_style) = with_list(ctx, hwnd, |list| (list.columns.clone(), list.top, list.items.len(), list.ex_style));
    let layout = report.then(|| report_layout(ctx, hwnd, &columns));
    let column = layout.as_ref().map_or(Some(0), |layout| layout.column_at(x));
    let miss = |flags: u32| (-1, column.map_or(-1, |c| c as i32), flags);
    let outside = if x < 0 { LVHT_TOLEFT } else if x >= width { LVHT_TORIGHT } else { 0 } | if y < 0 { LVHT_ABOVE } else if y >= height { LVHT_BELOW } else { 0 };
    let unclipped = subitems && (v6 || report && column.is_some_and(|c| c != 0));
    if outside != 0 && !unclipped {
        let side = v6 || subitems && column.is_none();
        return miss(if side { LVHT_NOWHERE } else { outside });
    }
    let font = ListFont::of(ctx, hwnd);
    let Some(layout) = layout else {
        settle_icons(ctx, hwnd);
        let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
        let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
        if subitems && v6 && view == LVS_LIST {
            return list_subitem_hit(&layout, &widths, x, y).unwrap_or(miss(LVHT_NOWHERE));
        }
        // A list view's item past its label in its cell is found with
        // LVHT_NOWHERE, in both versions (#1277; lv1277, "Item 12" in a
        // column of 205: "43..204:3/1"; lv1219 "Vlist": "69:0/1").
        let found = |rects: ItemRects| rects.hit(x, y).or_else(|| (view == LVS_LIST && rects.bounds.contains(x, y)).then_some(LVHT_NOWHERE));
        return widths.iter().enumerate().find_map(|(i, &w)| found(layout.hit_item(i, w)).map(|flags| (i as i32, 0, flags))).unwrap_or(miss(LVHT_NOWHERE));
    };
    let full_row = full_row(ctx, hwnd);
    // The row at y, under the header too: a list scrolled down finds
    // the rows it hides there, in both versions (lv1260, "report, bars
    // scrolled": "y 0: ... 0:2/4" in version 5, "0:1/4" in version 6).
    let (pitch, first) = (layout.row_height, layout.header + layout.gap - top as i32 * layout.row_height);
    let sub = column.filter(|&c| c != 0);
    let truncated = subitems && (v6 || sub.is_some());
    let index = if truncated { ((y - first) / pitch) as i64 } else { (y - first).div_euclid(pitch) as i64 };
    let found = (0..total as i64).contains(&index) || subitems && !v6 && sub.is_some() && index < -1;
    if !found {
        return miss(LVHT_NOWHERE);
    }
    if let (true, Some(sub)) = (subitems, sub) {
        return (index as i32, sub as i32, subitem_hit(&layout, sub, ex_style, x));
    }
    let index = index as usize;
    let row = index as i32 - top as i32;
    let rects = layout.item(row, font.width(&display_text(ctx, memory, hwnd, index, 0)));
    // (The parts across, at a row truncated to from above or below it.)
    let y = y.clamp(rects.bounds.top, rects.bounds.bottom - 1);
    let in_row = rects.bounds.contains(x, y) || columns.is_empty() && x < layout.list_width;
    // A whole row's other places (#1249; lv1066.c round lv1249, run
    // 50870483110, two columns of 100, "O O w1"): version 5 finds
    // LVHT_ONITEM there ("0:0/e 2:0/4 43:0/e" to the client's end),
    // version 6 the label to the first column's end and LVHT_ONITEM
    // after it ("0:0/4 100:0/e").
    let rest_of_row = if layout.v6 && x < layout.first_end() { LVHT_ONITEMLABEL } else { LVHT_ONITEM };
    // LVM_SUBITEMHITTEST in version 6 (#1265; lv1260 and lv1265): the
    // first column's item past its parts with LVHT_NOWHERE ("90:-1/1
    // 0,0.0/1"), left of the columns the item, subitem -1, on its label
    // ("-20:-1/1 0,0.-1/4"); version 5 there finds what LVM_HITTEST does
    // ("60:-1/1 -1,-1.0/1").
    let flags = match layout.hit(&rects, x, y) {
        Some(flags) if column.unwrap_or(0) == 0 => Some(flags),
        _ if full_row && in_row => Some(rest_of_row),
        _ if subitems && v6 && column == Some(0) => Some(LVHT_NOWHERE),
        _ if subitems && v6 && column.is_none() && !columns.is_empty() && x < -layout.left => return (index as i32, -1, LVHT_ONITEMLABEL),
        _ => None,
    };
    match flags {
        Some(flags) => (index as i32, column.unwrap_or(0) as i32, flags),
        None => miss(LVHT_NOWHERE),
    }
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
fn subitem_hit(layout: &ReportLayout, sub: usize, ex_style: u32, x: i32) -> u32 {
    const LVS_EX_SUBITEMIMAGES: u32 = 0x2;
    let room = if !layout.v6 || ex_style & LVS_EX_SUBITEMIMAGES != 0 { layout.image.map_or(0, |(width, _)| width) } else { 0 };
    if x <= layout.left_of(sub) + room {
        LVHT_ONITEMICON
    } else {
        LVHT_ONITEMLABEL
    }
}

/// Version 6's LVM_SUBITEMHITTEST in the list view (#1265; lv1260, run
/// 50876277559, columns of 96 and rows of 16): the item whose column
/// and row the point is in, those of a point less than a column left
/// of the first or a row above it the first's ("list, no bars": "y -1:
/// 0:-1/1 0,0.0/4"), past the client too ("list, bars", a client 146
/// wide: "146:-1/1 6,6.0/1"); its part across at x, LVHT_NOWHERE past
/// its label and LVHT_ONITEMSTATEICON left of it ("-20:-1/1 0,0.0/8").
fn list_subitem_hit(layout: &IconLayout, widths: &[i32], x: i32, y: i32) -> Option<(i32, i32, u32)> {
    let first = layout.hit_item(0, *widths.first()?).bounds;
    let (across, down) = layout.cell;
    let x_in = if x < first.left && x > first.left - across { first.left } else { x };
    let y_in = if y < first.top && y > first.top - down { first.top } else { y };
    widths.iter().enumerate().find_map(|(i, &w)| {
        let rects = layout.hit_item(i, w);
        rects.bounds.contains(x_in, y_in).then(|| (i as i32, 0, if x < rects.bounds.left { LVHT_ONITEMSTATEICON } else { rects.hit(x, y_in).unwrap_or(LVHT_NOWHERE) }))
    })
}

/// LVM_SETCOLUMNWIDTH's measured widths: LVSCW_AUTOSIZE, the widest
/// text of column `column` in the list's font (the first column's with
/// its checkbox and image) and the padding Windows adds;
/// LVSCW_AUTOSIZE_USEHEADER, that or the header's text and its padding,
/// or the last column the rest of the list. None for no such column.
pub(super) fn autosize_width(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, column: usize, mode: i32) -> Option<i32> {
    let (columns, total, owner_data, top, ex_style, small) = with_list(ctx, hwnd, |list| (list.columns.clone(), list.items.len(), list.items.is_virtual(), list.top, list.ex_style, list.images[1]));
    let title = &columns.get(column)?.0;
    let font = ListFont::of(ctx, hwnd);
    // (The header's text as GetTextExtentPoint32W measures it, in both
    // versions of comctl32: 136 and 12 for "AVATAR To office", #886.)
    let header = font.extent_width(title) + TRAILING_HEADER_PADDING;
    // The last column left to right (#605): the rest of the list, of its
    // window's width (#886: 205 in a list 205 wide whose border leaves a
    // client area of 203, 165 after a column of 40).
    let (order, _) = column_order(ctx, hwnd, columns.len());
    if mode == LVSCW_AUTOSIZE_USEHEADER && order.last() == Some(&column) {
        let left: i32 = order.iter().take_while(|&&i| i != column).map(|&i| columns[i].1).sum();
        let window = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.width);
        return Some((window - left).max(header));
    }
    // A virtual list measures the rows shown: the others are its owner's.
    let rows = if owner_data { top..(top + visible_rows(ctx, hwnd)).min(total) } else { 0..total };
    let mut widest = rows.map(|i| font.extent_width(&display_text(ctx, memory, hwnd, i, column))).max().unwrap_or(0);
    if column == 0 {
        if let (Some((width, _)), _) = list_image(ctx, small, -1) {
            widest += width + 2;
        }
        if ex_style & LVS_EX_CHECKBOXES != 0 {
            widest += 17;
        }
    }
    let mut width = widest + if column == 0 { TRAILING_ITEM_PADDING } else { TRAILING_LABEL_PADDING };
    if ctx.shared.borrow().uxtheme.themed {
        width = width.max(FITTED_MINIMUM);
    }
    Some(if mode == LVSCW_AUTOSIZE_USEHEADER { width.max(header) } else { width })
}

/// How the list's view lays its items out, for the keys and Shift's
/// rectangle (#764): the report view's rows shown and first row; an icon
/// view's grid, items across and rows shown; the list view's items down a
/// column and columns shown.
pub(super) fn grid_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> crate::win32::listselect::Grid {
    use crate::win32::listselect::Grid;
    let view = view_of(ctx, hwnd);
    let (count, top) = with_list(ctx, hwnd, |list| (list.items.len(), list.top));
    if view == LVS_REPORT {
        return Grid { view, count, per_row: 1, per_column: visible_rows(ctx, hwnd), top };
    }
    let font = ListFont::of(ctx, hwnd);
    let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    // (Icons in columns, LVS_ALIGNLEFT, move as a list view's items do.)
    let lines = layout.per_line as usize;
    if layout.down {
        return Grid { view: LVS_LIST, count, per_row: (layout.size.0 / layout.cell.0.max(1)).max(1) as usize, per_column: lines, top: 0 };
    }
    Grid { view, count, per_row: lines, per_column: (layout.size.1 / layout.cell.1.max(1)).max(1) as usize, top: 0 }
}

pub(super) fn visible_rows(ctx: &ApiContext, hwnd: u32) -> usize {
    let (_, height) = client_size(ctx, hwnd);
    ((height - rows_top(ctx, hwnd)) / row_height(ctx, hwnd)).max(1) as usize
}

pub(super) fn ensure_visible(ctx: &ApiContext, hwnd: u32, index: usize) {
    if view_of(ctx, hwnd) != LVS_REPORT {
        // (When the bars next follow the list: `sync_list_scroll`.)
        with_list(ctx, hwnd, |list| list.reveal = Some(index));
        return;
    }
    let rows = visible_rows(ctx, hwnd);
    with_list(ctx, hwnd, |list| {
        if index < list.top {
            list.top = index;
        } else if index >= list.top + rows {
            list.top = index + 1 - rows;
        }
    });
}
