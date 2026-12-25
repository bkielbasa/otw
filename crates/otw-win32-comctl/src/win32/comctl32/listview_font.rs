//! The font a list view measures and draws its text in, and its texts.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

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
            None => match (self.system(), self.face_line(text)) {
                (Some(face), crate::win32::ttfont::FaceLine::Bytes(bytes)) => face.text_width(&bytes),
                (Some(face), line) => line.width(face),
                (None, crate::win32::ttfont::FaceLine::Bytes(bytes)) => user::text_width(&bytes),
                (None, line) => line.width(Self::face()),
            },
        }
    }

    /// The System font's face when that is the font (SYSTEM_FONT given
    /// with WM_SETFONT): its text is measured in it, as it is drawn
    /// (#2235; tv2222.c, run 51851142525: a tree's "root", 25 wide in
    /// SYSTEM_FONT, has a text rectangle of 29).
    pub(super) fn system(&self) -> Option<&'static crate::win32::gfx::FontFace> {
        let system = crate::win32::gfx::system_face();
        let face = self.ctx.shared.borrow().gdi.font(self.handle).face();
        (self.truetype.is_none() && core::ptr::eq(face, system)).then_some(system)
    }

    /// The bitmap face text is drawn in without a TrueType font.
    pub(crate) fn face() -> &'static crate::win32::gfx::FontFace {
        crate::win32::gfx::pick_face(13, false)
    }

    /// Text laid out in the bitmap face (`face`).
    pub(crate) fn face_line(&self, text: &[u16]) -> crate::win32::ttfont::FaceLine {
        crate::win32::ttfont::FaceLine::new(&self.ctx, self.system().unwrap_or(Self::face()), text)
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

    /// The font's tmHeight as GetTextMetrics answers it, which a list
    /// view's rows are made of (`row_height`): a TrueType font's, a
    /// raster font's (MS Sans Serif -11 13, System 16) and, for a handle
    /// that names no font (the list's own font once deleted, #1294), the
    /// system font's 16, which Windows measures in then (lv1313: "WM_SETFONT
    /// of WM_GETFONT's ... GetObject 0 ...: tm 16 13 3 3 0"). No handle at
    /// all, which no list has on Windows (a list made has its own font),
    /// is OTW's bitmap face standing in for Segoe UI 9: its 15, as the
    /// replays that draw in it count on (`ROW_HEIGHT` a row in version 5).
    pub(super) fn cell(&self) -> i32 {
        if let Some(font) = &self.truetype {
            return font.text_metrics().height;
        }
        let shared = self.ctx.shared.borrow();
        match shared.gdi.objects.get(&self.handle) {
            _ if self.handle == 0 => ROW_HEIGHT - 1,
            Some(crate::win32::gdi::GdiObject::Font(font)) => font.face().height,
            _ => crate::win32::gfx::system_face().height,
        }
    }

    /// A row of the report and list views (and version 5's small icons):
    /// the font's tmHeight (`cell`) and a pixel, or the small or state
    /// images' height and a pixel when that is more; version 6's report
    /// rows are the text and 4 (`small_icon_rows_v6`). Neither the external
    /// leading, LVS_EX_GRIDLINES, the Explorer theme nor
    /// LVM_SETICONSPACING counts. Windows Server 2025 and 2022
    /// (`scripts/windows-oracle/lv1066.c` round lv1313, run 51001382278,
    /// `testdata/lv1313-windows.txt` and `lv1313v6-windows.txt`): 1944
    /// lines each, Segoe UI, Tahoma, Arial, Courier New and MS Sans Serif
    /// at -8 to -32, normal and bold, small images of 0, 16 and 32, state
    /// images of 16, 24 and 40, the stock fonts and a list's own font
    /// deleted, all fit ("Arial -27 bold, report, small 0: tm 32 ...;
    /// row0 0 36 100 69" in version 5; Segoe UI -12 rows of 16, 17 with
    /// images of 16, 19 in version 6's report).
    pub(super) fn row_height(&self, image: Option<(i32, i32)>) -> i32 {
        self.cell().max(image.map_or(0, |i| i.1)) + 1
    }

    /// A large icon label's line: the font's height and a pixel, OTW's 16
    /// in the bitmap face (as the icon views' replays pin it; lv1313
    /// measured no icon view).
    pub(super) fn icon_label_row(&self) -> i32 {
        match &self.truetype {
            Some(_) => self.text_height() + 1,
            None => ROW_HEIGHT,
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
            // (A bitmap face's height and 3 as well, no less than OTW's
            // 16: 18 in the System font, 16 high, as Windows' tree is
            // with SYSTEM_FONT; tv2222, "SYSTEM_FONT: height 18"; #2235.)
            None => ROW_HEIGHT.max(self.ctx.shared.borrow().gdi.font(self.handle).face().height + 3),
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
    /// middle, a raster font's (MS Sans Serif) by its own height (`cell`;
    /// lv1259: version 6 draws it at "DrawTextW rect 6 26" in a row of 17
    /// from 24); OTW's bitmap face a pixel under a row's top, as before.
    pub(crate) fn text_top(&self, top: i32, height: i32) -> i32 {
        let raster = self.handle != 0 && matches!(self.ctx.shared.borrow().gdi.objects.get(&self.handle), Some(crate::win32::gdi::GdiObject::Font(_)));
        match &self.truetype {
            Some(_) => top + (height - self.text_height()) / 2,
            None if raster => top + (height - self.cell()) / 2,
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

/// Where version 6 puts a large icon's label `width` wide under its icon
/// rectangle `left..right` of the client: in the middle, the half pixel
/// of an odd difference rounded toward 0 (C's division of the client's
/// numbers). So a label a pixel wider than its icon starts a pixel left
/// of it, but not where the icon starts at the client's left edge
/// (#1353; Windows, `lv1066.c` rounds lv1312 and lv1273, runs
/// 51009484825 and 50884900474: "Item 10", 43, under icons 86..128 at
/// 85, and under 3..45 with the view's origin -3 at 2; "" and "A longer
/// label of item 0", 43, under 0..42 at 0; a label of 75 under 2..76 at
/// 1). So the view rectangle, made of the labels as the client sees them
/// now, depends on the origin: lv1260's 40 items, a label of 43 in the
/// first column, have a view from -2 at the origin 0, lv1312's 13 from -3
/// at -3 (`IconLayout::view_v6`). In the items' own coordinates the half
/// pixel goes left (`IconLayout::with_state`). Version 5 centres the
/// label on the image (`icon_item_rects`).
pub(super) fn v6_label_left(left: i32, right: i32, width: i32) -> i32 {
    (left + right - width) / 2
}

/// How wide a large icon's empty label is in a cell `spacing` across:
/// the whole spacing, one line high, in both versions (#1309; Windows
/// Server 2025, `lv1066.c` round lv1273, run 50884900474, "Vicon L32 t0":
/// version 5's label 0 38 75 55 under an icon 13 0 61 36, version 6's 1
/// 37 76 54 under 2 0 76 36; "Vicon t0", no images, 0 6 43 23 and 0 5
/// 43 22). So version 6's label, centred under its icon rectangle a
/// pixel narrower than it (`v6_label_left`), reaches 2 pixels left of
/// its view's left edge with its 2 of room (`IconLayout::view_v6`), and
/// where no bar shows the origin follows the view there: 30 items of
/// images of 32 in one column show item 0's icon 2 right, the label 1.
pub(super) fn empty_icon_label(spacing: i32) -> i32 {
    spacing.max(1)
}

/// Version 6's large icon `rects` in the items' coordinates as the
/// client `dx` across from them sees them: the label where
/// `v6_label_left` puts it, the bounds and select bounds with it.
pub(super) fn v6_label_seen(rects: ItemRects, dx: i32) -> ItemRects {
    let icon = rects.icon.offset(dx, 0);
    let left = v6_label_left(icon.left, icon.right, rects.label.width()) - dx;
    if left == rects.label.left {
        return rects;
    }
    let label = rects.label.offset(left - rects.label.left, 0);
    let bounds = rects.icon.union(&label);
    ItemRects { bounds, label, select: bounds, text: label, ..rects }
}

/// `ListFont::list_mode_label`'s rule: `text`, whose DrawText line is
/// `line` wide and whose pieces TextOut draws `extent` wide, in a label
/// rectangle `label` wide.
pub(super) fn list_mode_cut(text: &[u16], line: i32, label: i32, extent: impl Fn(&[u16]) -> i32) -> Vec<u16> {
    // (At least the first character before the dots: `gdi::ellipsis`.)
    crate::win32::gdi::ellipsis::end_ellipsis(text, line.min(label - LIST_LABEL_MARGINS), 1, extent)
}

/// `text` as it fits in `room` pixels, measured by `width`: all of it,
/// or as much as fits before "...", or "..." alone (clipped where it is
/// drawn) when nothing does (DT_END_ELLIPSIS).
/// (Cut between characters: never inside a surrogate pair.)
pub(super) fn ellipsize(text: &[u16], room: i32, width: impl Fn(&[u16]) -> i32) -> Vec<u16> {
    crate::win32::gdi::ellipsis::end_ellipsis(text, room, 0, width)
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
