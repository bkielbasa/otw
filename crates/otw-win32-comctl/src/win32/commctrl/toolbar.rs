//! The toolbar (`ToolbarWindow32`): its buttons, their metrics and layout.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Toolbar ─────────────────────────────────────────────────────────────

pub(super) const TBSTATE_CHECKED: u8 = 0x01;
pub(super) const TBSTATE_PRESSED: u8 = 0x02;
pub(super) const TBSTATE_ENABLED: u8 = 0x04;
pub(super) const TBSTATE_HIDDEN: u8 = 0x08;
pub(super) const BTNS_SEP: u8 = 0x01;
pub(super) const BTNS_CHECK: u8 = 0x02;
pub(super) const BTNS_GROUP: u8 = 0x04;
pub(super) const BTNS_DROPDOWN: u8 = 0x08;
pub(super) const BTNS_AUTOSIZE: u8 = 0x10;
pub(super) const BTNS_NOPREFIX: u8 = 0x20;
pub(super) const BTNS_SHOWTEXT: u8 = 0x40;
pub(super) const BTNS_WHOLEDROPDOWN: u8 = 0x80;
pub(super) const TBSTATE_INDETERMINATE: u8 = 0x10;
/// TB_MARKBUTTON's highlight (#769).
pub(super) const TBSTATE_MARKED: u8 = 0x80;
pub(super) const TBSTYLE_FLAT: u32 = 0x800;
/// NM_CUSTOMDRAW's erase stages around the background (#769).
pub(super) const TBSTYLE_CUSTOMERASE: u32 = 0x2000;
/// The parent draws the background (#769).
pub(super) const TBSTYLE_TRANSPARENT: u32 = 0x8000;
pub(super) const TBSTYLE_LIST: u32 = 0x1000;
pub(super) const TBSTYLE_EX_DRAWDDARROWS: u32 = 0x1;
pub(super) const TBSTYLE_EX_MIXEDBUTTONS: u32 = 0x8;
/// The padding around a button's image and label (Wine's DEFPAD_CX/CY,
/// what TB_GETPADDING gives).
pub(super) const PAD: (i32, i32) = (7, 6);
/// Between a TBSTYLE_LIST button's image and label (DEFLISTGAP).
pub(super) const LIST_GAP: i32 = 4;
/// A list button's vertical padding without an image (LISTPAD_CY).
const LIST_PAD_CY: i32 = 9;
/// SM_CXEDGE.
pub(super) const EDGE: i32 = 2;
/// I_IMAGECALLBACK: the parent names the image.
const I_IMAGECALLBACK: i32 = -1;
/// I_IMAGENONE: the button has no image, and in a TBSTYLE_LIST toolbar
/// no room for one.
pub(super) const I_IMAGENONE: i32 = -2;
pub(super) const TBN_DROPDOWN: u32 = -710i32 as u32;
/// The hot button is to change (NMTBHOTITEM); a non-zero answer keeps it.
pub(super) const TBN_HOTITEMCHANGE: u32 = -713i32 as u32;
/// NMTBHOTITEM's dwFlags: why the hot button changes.
pub(super) const HICF_OTHER: u32 = 0x0;
pub(super) const HICF_MOUSE: u32 = 0x1;
pub(super) const HICF_ENTERING: u32 = 0x10;
pub(super) const HICF_LEAVING: u32 = 0x20;
/// NMTBHOTITEM: NMHDR (a structure of its own), idOld, idNew, dwFlags.
pub(super) const NMTBHOTITEM: crate::win32::x64::Layout = {
    use crate::win32::x64::F::*;
    crate::win32::x64::Layout::new(&[P, P, D, AlignP, D, D, D])
};
/// NMTBCUSTOMDRAW: NMCUSTOMDRAW (fields 0 to 9), hbrMonoDither,
/// hbrLines, hpenLines, clrText, clrMark, clrTextHighlight, clrBtnFace,
/// clrBtnHighlight, clrHighlightHotTrack, rcText, nStringBkMode,
/// nHLStringBkMode, iListGap.
pub(super) const NMTBCUSTOMDRAW: crate::win32::x64::Layout = {
    use crate::win32::x64::F::*;
    crate::win32::x64::Layout::new(&[P, P, D, AlignP, D, P, A(4), P, D, P, P, P, P, D, D, D, D, D, D, A(4), D, D, D])
};
pub(super) const TBCD_TEXT: usize = 13;
pub(super) const TBCD_MARK: usize = 14;
pub(super) const TBCD_TEXT_HIGHLIGHT: usize = 15;
pub(super) const TBCD_BTNFACE: usize = 16;
pub(super) const TBCD_BTNHIGHLIGHT: usize = 17;
pub(super) const TBCD_HOTTRACK: usize = 18;
pub(super) const TBCD_RCTEXT: usize = 19;
pub(super) const TBCD_STRINGBKMODE: usize = 20;
pub(super) const TBCD_HLSTRINGBKMODE: usize = 21;
/// The toolbar's own NM_CUSTOMDRAW answers (high word): no edges around
/// buttons, the hot button in clrHighlightHotTrack with clrTextHighlight
/// text, no shift of a pressed one's image and label, no marked look, a
/// disabled label not embossed, no themed background.
pub(super) const TBCDRF_NOEDGES: u32 = 0x1_0000;
pub(super) const TBCDRF_HILITEHOTTRACK: u32 = 0x2_0000;
pub(super) const TBCDRF_NOOFFSET: u32 = 0x4_0000;
pub(super) const TBCDRF_NOMARK: u32 = 0x8_0000;
pub(super) const TBCDRF_NOETCHEDEFFECT: u32 = 0x10_0000;
/// The image blended 50 % with the background (#769).
pub(super) const TBCDRF_BLENDICON: u32 = 0x20_0000;
pub(super) const TBCDRF_NOBACKGROUND: u32 = 0x40_0000;
/// The parent's text colours even in a themed program (#769).
pub(super) const TBCDRF_USECDCOLORS: u32 = 0x80_0000;
/// NM_CUSTOMDRAW's erase stages and the answer asking for the second.
pub(super) const CDDS_PREERASE: u32 = 0x3;
pub(super) const CDDS_POSTERASE: u32 = 0x4;
pub(super) const CDRF_NOTIFYPOSTERASE: u32 = 0x40;
/// NMCUSTOMDRAW's uItemState bits a toolbar sets.
pub(super) const CDIS_SELECTED: u32 = 0x1;
pub(super) const CDIS_DISABLED: u32 = 0x4;
pub(super) const CDIS_CHECKED: u32 = 0x8;
pub(super) const CDIS_HOT: u32 = 0x40;
pub(super) const CDIS_MARKED: u32 = 0x80;
pub(super) const CDIS_INDETERMINATE: u32 = 0x100;
/// CCS_TOP, and CCS_NOMOVEY (CCS_BOTTOM is both).
pub(super) const CCS_TOP: u32 = 0x1;
pub(super) const CCS_NOMOVEY: u32 = 0x2;
pub(super) const CCS_NORESIZE: u32 = 0x4;
pub(super) const CCS_NOPARENTALIGN: u32 = 0x8;
pub(super) const CCS_NODIVIDER: u32 = 0x40;
pub(super) const DROPDOWN_ARROW: i32 = 12;

#[derive(Clone, Debug, Default)]
pub(super) struct Button {
    pub(super) image: i32,
    pub(super) command: u32,
    pub(super) state: u8,
    pub(super) style: u8,
    pub(super) data: u32,
    /// Its label, as UTF-16 (a W program's whole, #717).
    pub(super) text: Vec<u16>,
    /// Its own width (TBIF_SIZE), 0 for the toolbar's.
    pub(super) cx: i32,
    /// Its label's width as drawn (its `&` prefixes taken out), in the
    /// toolbar's face (`label_face`).
    pub(super) label_width: i32,
}

#[derive(Clone, Debug)]
pub struct Toolbar {
    pub(super) buttons: Vec<Button>,
    pub(super) image_list: u32,
    pub(super) hot_list: u32,
    pub(super) disabled_list: u32,
    /// The list TB_ADDBITMAP fills when no image list was set.
    pub(super) own_list: u32,
    pub(super) button_size: (i32, i32),
    pub(super) bitmap_size: (i32, i32),
    pub(super) ex_style: u32,
    pub(super) parent: u32,
    pub(super) pressed: Option<usize>,
    /// TB_ADDSTRING's strings, as UTF-16.
    pub(super) strings: Vec<Vec<u16>>,
    pub(super) indent: i32,
    /// TB_SETMAXTEXTROWS: 0 shows no labels.
    pub(super) max_text_rows: i32,
    /// TB_SETBUTTONWIDTH's limits (0 or -1: none).
    pub(super) cx_min: i32,
    pub(super) cx_max: i32,
    /// The hot button (under the pointer in a flat or themed toolbar,
    /// or TB_SETHOTITEM's), by index (#751).
    pub(super) hot: Option<usize>,
    /// TB_SETANCHORHIGHLIGHT: the hot button stays when the pointer
    /// leaves the buttons.
    pub(super) anchor: bool,
    /// TB_SETPADDING's room around a button's image and label (#1040).
    pub(super) padding: (i32, i32),
}

impl Default for Toolbar {
    fn default() -> Self {
        Self {
            buttons: Vec::new(),
            image_list: 0,
            hot_list: 0,
            disabled_list: 0,
            own_list: 0,
            button_size: (23, 22),
            // 16 x 16, not the 16 x 15 the documentation names: Windows
            // Server 2022 and 2025, comctl32 version 5 (#1008;
            // `scripts/windows-oracle/bars1008.c`, run 50509578644): a
            // labelled toolbar with no bitmap size given has buttons 38
            // high (16, 6, 1 and a line of 15), one given 16 x 15 37.
            bitmap_size: (16, 16),
            ex_style: 0,
            parent: 0,
            pressed: None,
            strings: Vec::new(),
            indent: 0,
            max_text_rows: 1,
            // (0..0: TB_SETBUTTONWIDTH 0..0 changes nothing, #1028.)
            cx_min: 0,
            cx_max: 0,
            hot: None,
            anchor: false,
            padding: PAD,
        }
    }
}

pub(super) fn with_toolbar<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut Toolbar) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().toolbars.entry(hwnd).or_default())
}

/// TBBUTTON: iBitmap, idCommand, fsState, fsStyle, reserved bytes (2 in a
/// 32-bit process, 6 in a 64-bit one), dwData, iString.
pub(super) const TBBUTTON: crate::win32::x64::Layout = {
    use crate::win32::x64::F::*;
    crate::win32::x64::Layout::new(&[D, D, B, B, AlignP, P, P])
};

pub(super) fn button_size(memory: &dyn GuestMemory) -> u32 {
    if memory.ptr_size() == 8 { 32 } else { 20 }
}

/// TBBUTTONINFO: cbSize, dwMask, idCommand, iImage, fsState, fsStyle, cx,
/// lParam, pszText, cchText.
pub(super) const TBBUTTONINFO: crate::win32::x64::Layout = {
    use crate::win32::x64::F::*;
    crate::win32::x64::Layout::new(&[D, D, D, D, B, B, W, P, P, D])
};

/// A string argument of an A or W message as UTF-16 (none below 0x10000).
pub(super) fn read_units(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Vec<u16> {
    if va < 0x10000 {
        Vec::new()
    } else if wide {
        unicode::read_wstr(memory, va)
    } else {
        unicode::ansi_to_wide(&read_cstr(memory, va))
    }
}

/// Text into an A or W message's buffer of `capacity` characters, cut to
/// it: UTF-16 for W, the code page's for A. Returns the characters
/// written (without the NUL).
pub(super) fn write_units(memory: &mut dyn GuestMemory, va: u32, capacity: usize, text: &[u16], wide: bool) -> usize {
    if va == 0 || capacity == 0 {
        return 0;
    }
    if wide {
        let count = text.len().min(capacity - 1);
        unicode::write_wide(memory, va, &text[..count], true);
        count
    } else {
        let mut bytes = unicode::wide_to_ansi(text);
        bytes.truncate(capacity - 1);
        let count = bytes.len();
        bytes.push(0);
        let _ = memory.write_bytes(va, &bytes);
        count
    }
}

pub(super) fn read_button(memory: &mut dyn GuestMemory, va: u32, wide: bool, strings: &[Vec<u16>]) -> Button {
    let v = crate::win32::x64::View::new(memory, &TBBUTTON, va);
    let string = v.get32(memory, 6);
    let (image, command, state, style, data) =
        (v.get32(memory, 0), v.get32(memory, 1), v.get32(memory, 2) as u8, v.get32(memory, 3) as u8, v.get32(memory, 5));
    // (-1: none.)
    let text = if string == u32::MAX {
        Vec::new()
    } else if string >= 0x10000 {
        read_units(memory, string, wide)
    } else {
        strings.get(string as usize).cloned().unwrap_or_default()
    };
    Button { image: image as i32, command, state, style, data, text, ..Default::default() }
}

/// What a toolbar's layout reads from outside its own state.
#[derive(Clone, Copy, Debug)]
pub(super) struct Metrics {
    /// TBSTYLE_LIST: labels beside the images, not below them.
    pub(super) list: bool,
    /// The images' size: the image list's, else TB_SETBITMAPSIZE's.
    pub(super) bitmap: (i32, i32),
    /// The images in the default list (0: no list, or an empty one).
    pub(super) images: usize,
    /// The labels' font (WM_SETFONT's, #750).
    pub(super) font: LabelFont,
    /// A label line's height in it.
    pub(super) text_height: i32,
    /// TB_SETPADDING's room around the image and label (`PAD` at first).
    pub(super) pad: (i32, i32),
}

impl Default for Metrics {
    fn default() -> Self {
        Self { list: false, bitmap: (16, 16), images: 0, font: LabelFont::default(), text_height: label_face().height, pad: PAD }
    }
}

/// The face a toolbar's labels are drawn in without WM_SETFONT: the GUI
/// font's (MS Sans Serif 8), with what it lacks linked
/// (`ttfont::FaceLine`).
pub(super) fn label_face() -> &'static crate::win32::gfx::FontFace {
    crate::win32::gfx::pick_face(13, false)
}

/// The font a control's labels (a toolbar's buttons, a rebar's band
/// headers) are measured and drawn in (#750): the one WM_SETFONT gave it,
/// as Wine's TOOLBAR_SetFont and REBAR_SetFont keep it, else the GUI
/// face. A TrueType font is measured as GetTextExtentPoint32W measures it
/// and drawn as ExtTextOutW draws it (on the paint DC, `draw_on_dc`); a
/// raster one (MS Sans Serif, MS Shell Dlg) in OTW's bitmap face, with
/// what that face lacks linked.
#[derive(Clone, Copy)]
pub(crate) enum LabelFont {
    Face(&'static crate::win32::gfx::FontFace),
    /// (`lines`: its text is DrawText's line, kerned and with the font's
    /// ligatures, drawn and measured so: a toolbar's, `drawn`.)
    TrueType { handle: u32, height: i32, lines: bool },
}

impl core::fmt::Debug for LabelFont {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Face(face) => write!(f, "Face({})", face.height),
            Self::TrueType { handle, height, .. } => write!(f, "TrueType({handle:#x}, {height})"),
        }
    }
}

impl Default for LabelFont {
    fn default() -> Self {
        Self::Face(label_face())
    }
}

impl LabelFont {
    /// The font of a WM_SETFONT handle (0: the default).
    pub(crate) fn of(ctx: &ApiContext, handle: u32) -> Self {
        if handle == 0 {
            return Self::default();
        }
        let shared = ctx.shared.borrow();
        match crate::win32::ttfont::handle_font(&shared, handle) {
            Some(font) => Self::TrueType { handle, height: font.text_metrics().height, lines: false },
            None => Self::Face(shared.gdi.font(handle).face()),
        }
    }

    /// The font of a window's WM_SETFONT.
    pub(crate) fn of_window(ctx: &ApiContext, hwnd: u32) -> Self {
        let handle = ctx.shared.borrow().gui.window(hwnd).map(|w| w.font).unwrap_or(0);
        Self::of(ctx, handle)
    }

    /// The font with its text as DrawText draws and measures it. A
    /// toolbar's button text is (#866: LABELS guest, run 50367668728, in
    /// comctl32 version 5 and 6: "AVATAR To office" in DejaVu Sans 16
    /// inks 127 pixels as DrawTextW's does, TextOutW's 135, and a
    /// TBSTYLE_LIST button is DT_CALCRECT's 128 and 11 wide).
    pub(crate) fn drawn(self) -> Self {
        match self {
            Self::TrueType { handle, height, .. } => Self::TrueType { handle, height, lines: true },
            face => face,
        }
    }

    /// A line's height (tmHeight).
    pub(crate) fn height(&self) -> i32 {
        match self {
            Self::Face(face) => face.height,
            Self::TrueType { height, .. } => *height,
        }
    }

    /// The width of a line of text as drawn.
    pub(crate) fn width(&self, ctx: &ApiContext, units: &[u16]) -> i32 {
        if units.is_empty() {
            return 0;
        }
        match self {
            Self::Face(face) => crate::win32::ttfont::FaceLine::new(ctx, face, units).width(face),
            Self::TrueType { handle, lines: true, .. } => crate::win32::gdi::font_draw_text_width(ctx, *handle, units).unwrap_or(0),
            Self::TrueType { handle, .. } => crate::win32::ttfont::font_text_width(ctx, *handle, units),
        }
    }

    /// A line laid out for the painter (a bitmap face's); None for a
    /// TrueType font, drawn on the DC.
    pub(crate) fn line(&self, ctx: &ApiContext, units: &[u16]) -> Option<crate::win32::ttfont::FaceLine> {
        match self {
            Self::Face(face) => Some(crate::win32::ttfont::FaceLine::new(ctx, face, units)),
            Self::TrueType { .. } => None,
        }
    }

    /// Draw a line of a TrueType font on a paint DC at (x, y) in client
    /// coordinates, cut at `clip`, in an RGB colour.
    pub(crate) fn draw_on_dc(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], colour: Rgb, clip: Rect) {
        let Self::TrueType { handle, lines, .. } = self else { return };
        let saved = {
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&hdc) else { return };
            std::mem::replace(&mut dc.attrs.font, *handle)
        };
        if *lines {
            crate::win32::gdi::draw_text_line(ctx, memory, hdc, x, y, units, crate::win32::gfx::rgb_to_colorref(colour), Some(clip));
        } else {
            crate::win32::ttfont::draw_text_in(ctx, memory, hdc, x, y, units, crate::win32::gfx::rgb_to_colorref(colour), Some(clip));
        }
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = saved;
        }
    }
}

/// A label as DrawText shows it without DT_NOPREFIX: each `&` taken out,
/// `&&` kept as one (BTNS_NOPREFIX keeps them all). The underline it
/// marks stays hidden, as Windows draws it while keyboard cues are off.
pub(crate) fn shown_label(text: &[u16], no_prefix: bool) -> Vec<u16> {
    if no_prefix {
        return text.to_vec();
    }
    let amp = u16::from(b'&');
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i] == amp {
            i += 1;
            if i < text.len() {
                out.push(text[i]);
            }
        } else {
            out.push(text[i]);
        }
        i += 1;
    }
    out
}

/// The width of a label as drawn in `font`.
pub(super) fn label_width(ctx: &ApiContext, font: &LabelFont, text: &[u16], no_prefix: bool) -> i32 {
    font.width(ctx, &shown_label(text, no_prefix))
}

/// Whether a button shows its label (Wine's TOOLBAR_MeasureString): text
/// rows allowed, not hidden, and under TBSTYLE_EX_MIXEDBUTTONS only a
/// BTNS_SHOWTEXT button's.
pub(super) fn shows_label(toolbar: &Toolbar, button: &Button) -> bool {
    toolbar.max_text_rows > 0
        && button.state & TBSTATE_HIDDEN == 0
        && (toolbar.ex_style & TBSTYLE_EX_MIXEDBUTTONS == 0 || button.style & BTNS_SHOWTEXT != 0)
        && !button.text.is_empty()
}

/// Whether the toolbar has text at all: its buttons are then sized by
/// it; a toolbar of images alone keeps the sizes it was given.
pub(super) fn has_labels(toolbar: &Toolbar) -> bool {
    !toolbar.strings.is_empty() || toolbar.buttons.iter().any(|b| !b.text.is_empty())
}

/// A button's label size as measured, (0, 0) when it shows none.
fn string_size(toolbar: &Toolbar, button: &Button, m: &Metrics) -> (i32, i32) {
    if shows_label(toolbar, button) { (button.label_width, m.text_height) } else { (0, 0) }
}

/// The widest and tallest label (TOOLBAR_CalcStrings): a toolbar with
/// strings and no buttons yet is a line tall.
fn calc_strings(toolbar: &Toolbar, m: &Metrics) -> (i32, i32) {
    if toolbar.max_text_rows <= 0 {
        return (0, 0);
    }
    let mut size = (0, if toolbar.buttons.is_empty() && !toolbar.strings.is_empty() { m.text_height } else { 0 });
    for button in &toolbar.buttons {
        let (w, h) = string_size(toolbar, button, m);
        size = (size.0.max(w), size.1.max(h));
    }
    size
}

/// A button's size for a label of `string` (TOOLBAR_MeasureButton): in a
/// TBSTYLE_LIST toolbar the label beside the image, else below it.
/// `image_room` is the room a TBSTYLE_LIST button keeps for its image:
/// the image and that gap, or none at all (`None`). Windows' (#886;
/// LABELS guests, run 50394543470, both versions of comctl32, a label
/// 150 wide in DejaVu Sans 16): a BTNS_AUTOSIZE button is 181 wide, its
/// label and 31, with an image list or without one; one whose image is
/// I_IMAGENONE 161, its label and 11; TB_GETBUTTONSIZE's width is 177,
/// the image and the label without the gap between them.
fn measure_button_with(m: &Metrics, string: (i32, i32), has_bitmap: bool, valid_list: bool, image_room: Option<i32>) -> (i32, i32) {
    let (bw, bh) = m.bitmap;
    if m.list {
        let mut cy = (if has_bitmap { bh } else { 0 }).max(string.1);
        cy += if !valid_list { m.pad.1 } else if has_bitmap { m.pad.1 } else { LIST_PAD_CY };
        let mut cx = 2 * EDGE + image_room.map_or(0, |gap| bw + gap);
        if string.0 > 0 {
            cx += string.0 + m.pad.0;
        }
        (cx, cy)
    } else if has_bitmap {
        (m.pad.0 + string.0.max(bw), bh + m.pad.1 + if string.1 > 0 { 1 + string.1 } else { 0 })
    } else {
        (m.pad.0 + (2 * EDGE + string.0).max(bw), string.1 + m.pad.1 + 2)
    }
}

/// The buttons' width as the labels and TB_SETBUTTONWIDTH's limits make
/// it, and their height for labels `rows` lines tall. A TBSTYLE_LIST
/// toolbar showing no label is measured as if its label were as wide as
/// the images, and TB_SETBUTTONWIDTH's limits do not hold without text:
/// Windows Server 2022 and 2025, comctl32 version 5 (#1028;
/// `scripts/windows-oracle/nc1018.c`, run 50516485587): with bitmaps of
/// 20, 40 and 8 WM_SETFONT makes such a toolbar's buttons 51, 91 and 27
/// wide (twice the image, its gap of 4 and the padding of 7), 43 with
/// TB_SETBUTTONWIDTH 60..80.
pub(super) fn calc_size(toolbar: &Toolbar, m: &Metrics, rows: i32) -> (i32, i32) {
    let mut string = calc_strings(toolbar, m);
    if string.1 > 0 {
        string.1 = m.text_height * rows.max(1);
    }
    if m.list && string.0 == 0 {
        string.0 = m.bitmap.0;
    }
    let (mut cx, cy) = measure_button_with(m, string, true, m.images > 0, Some(0));
    if !has_labels(toolbar) {
        return (cx, cy);
    }
    if toolbar.cx_min >= 0 && cx < toolbar.cx_min {
        cx = toolbar.cx_min;
    }
    if toolbar.cx_max > 0 && cx > toolbar.cx_max {
        cx = toolbar.cx_max;
    }
    (cx, cy)
}

/// How many lines the labels take (#750): one, or with TB_SETMAXTEXTROWS
/// above 1 under the images, as many as the longest label wraps onto at
/// word breaks in the buttons' width (DT_WORDBREAK), up to that many.
pub(super) fn text_rows(ctx: &ApiContext, toolbar: &Toolbar, m: &Metrics) -> i32 {
    if toolbar.max_text_rows <= 1 || m.list {
        return 1;
    }
    let room = calc_size(toolbar, m, 1).0 - 2 * EDGE;
    toolbar
        .buttons
        .iter()
        .filter(|b| shows_label(toolbar, b))
        .map(|b| wrap_label(ctx, &m.font, &shown_label(&b.text, b.style & BTNS_NOPREFIX != 0), room, toolbar.max_text_rows).len() as i32)
        .max()
        .unwrap_or(1)
        .max(1)
}

/// Size the buttons to their labels (TOOLBAR_CalcToolbar), as the
/// toolbar does when buttons, strings, the text rows, the font or the
/// button width limits change; the labels `rows` lines tall. A toolbar
/// without text keeps its size, but when `bare`: WM_SETFONT,
/// TB_SETMAXTEXTROWS, TB_SETBUTTONWIDTH, TB_SETEXTENDEDSTYLE and
/// TB_ADDSTRING measure it, back to the images and their padding (a
/// TBSTYLE_LIST one's as `calc_size` says), what TB_SETBUTTONSIZE gave
/// gone; unlabelled buttons added do not (#1028; nc1018.c, runs
/// 50516485587 and 50517496642: 30 x 28 given, WM_SETFONT makes them
/// 23 x 22, a TBSTYLE_LIST toolbar's 43 x 22). Returns whether the size
/// changed.
fn calc(toolbar: &mut Toolbar, m: &Metrics, rows: i32, bare: bool) -> bool {
    if !has_labels(toolbar) && !bare {
        return false;
    }
    let size = calc_size(toolbar, m, rows);
    let old = std::mem::replace(&mut toolbar.button_size, size);
    old != toolbar.button_size
}

pub(super) fn has_arrow(toolbar: &Toolbar, button: &Button) -> bool {
    button.style & BTNS_DROPDOWN != 0 && toolbar.ex_style & TBSTYLE_EX_DRAWDDARROWS != 0
}

fn button_width(toolbar: &Toolbar, m: &Metrics, button: &Button) -> i32 {
    if button.style & BTNS_SEP != 0 {
        return if button.cx > 0 {
            button.cx
        } else if button.image > 0 {
            button.image
        } else {
            8
        };
    }
    if button.cx != 0 {
        return button.cx;
    }
    // A BTNS_AUTOSIZE button showing a label is as wide as it; under
    // the image (not TBSTYLE_LIST) the label keeps its edges whether
    // or not the button has an image. Windows Server 2022 and 2025,
    // comctl32 version 5 (#1008; bars985.c, run 50504366329): with the
    // standard images "First" (22 in Segoe UI 9) is 33 wide, 7, 2 x 2
    // and 22.
    let width = if button.style & BTNS_AUTOSIZE != 0 && shows_label(toolbar, button) {
        let valid_image = m.list && ((button.image >= 0 && (button.image as usize) < m.images) || button.image == I_IMAGECALLBACK);
        let image_room = (button.image != I_IMAGENONE).then_some(LIST_GAP);
        measure_button_with(m, string_size(toolbar, button, m), valid_image, m.images > 0, image_room).0
    } else {
        toolbar.button_size.0
    };
    width + if has_arrow(toolbar, button) { DROPDOWN_ARROW } else { 0 }
}

/// Button rectangles in client coordinates (hidden buttons are empty),
/// wrapping onto more rows when the toolbar is too narrow.
pub(super) fn layout(toolbar: &Toolbar, m: &Metrics, width: i32, top: i32) -> Vec<Rect> {
    let mut x = toolbar.indent;
    let mut y = top;
    let (_, h) = toolbar.button_size;
    toolbar
        .buttons
        .iter()
        .map(|button| {
            if button.state & TBSTATE_HIDDEN != 0 {
                return Rect::new(x, y, x, y);
            }
            let w = button_width(toolbar, m, button);
            if x + w > width && x > toolbar.indent && button.style & BTNS_SEP == 0 && width > 0 {
                x = toolbar.indent;
                y += h;
            }
            let rect = Rect::new(x, y, x + w, y + h);
            x += w;
            rect
        })
        .collect()
}

/// The toolbar's metrics: its style, its default image list's image size
/// and count.
pub(super) fn metrics(ctx: &ApiContext, hwnd: u32) -> Metrics {
    let list = style_of(ctx, hwnd) & TBSTYLE_LIST != 0;
    let (image_list, own_list, bitmap) = with_toolbar(ctx, hwnd, |t| (t.image_list, t.own_list, t.bitmap_size));
    let shared = ctx.shared.borrow();
    let lists = shared.ext.get::<ImageLists>();
    let (bitmap, images) = match lists.get(&image_list) {
        Some(l) if image_list != 0 => ((l.width, l.height), l.images.len()),
        _ => (bitmap, lists.get(&own_list).filter(|_| own_list != 0).map(|l| l.images.len()).unwrap_or(0)),
    };
    drop(shared);
    let font = LabelFont::of_window(ctx, hwnd).drawn();
    let pad = with_toolbar(ctx, hwnd, |t| t.padding);
    Metrics { list, bitmap, images, font, text_height: font.height(), pad }
}

/// Measure the buttons' labels again (after a label or the buttons
/// changed).
pub(super) fn measure_labels(ctx: &ApiContext, hwnd: u32) {
    let font = LabelFont::of_window(ctx, hwnd).drawn();
    let texts: Vec<(Vec<u16>, bool)> = with_toolbar(ctx, hwnd, |t| t.buttons.iter().map(|b| (b.text.clone(), b.style & BTNS_NOPREFIX != 0)).collect());
    let widths: Vec<i32> = texts.iter().map(|(text, no_prefix)| if text.is_empty() { 0 } else { label_width(ctx, &font, text, *no_prefix) }).collect();
    with_toolbar(ctx, hwnd, |t| {
        for (button, width) in t.buttons.iter_mut().zip(widths) {
            button.label_width = width;
        }
    });
}

/// Size the buttons to their labels; a toolbar that may size itself
/// follows a new button height.
pub(super) fn recalc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    recalc_with(ctx, memory, hwnd, false);
}

/// `recalc`, a TBSTYLE_LIST toolbar without labels measured too (`calc`).
pub(super) fn remeasure(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    recalc_with(ctx, memory, hwnd, true);
}

fn recalc_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, bare: bool) {
    let m = metrics(ctx, hwnd);
    let rows = text_rows(ctx, &with_toolbar(ctx, hwnd, |t| t.clone()), &m);
    if with_toolbar(ctx, hwnd, |t| calc(t, &m, rows, bare)) {
        auto_size(ctx, memory, hwnd);
    }
    invalidate(ctx, hwnd);
}

pub(super) fn client(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    let shared = ctx.shared.borrow();
    shared
        .gui
        .window(hwnd)
        .map(|window| {
            let (l, t, r, b) = user::nc_insets(window);
            (window.width - l - r, window.height - t - b)
        })
        .unwrap_or((0, 0))
}

pub(super) fn style_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0)
}

/// How far down the client area the first row of buttons is: 2, a
/// flat toolbar's 0. Windows Server 2022 and 2025, comctl32 version 5
/// (#985; `scripts/windows-oracle/bars985.c`, run 50504366329, and
/// tabs917.c, run 50482346371; #1027, nc1018.c, run 50516485587): a
/// toolbar's buttons are at 2, a TBSTYLE_FLAT one's at 0; without
/// CCS_NODIVIDER the divider is non-client (`sync_divider`), above.
///
/// Version 6's are at 0 whatever the style (#1040; tb1040.c, run
/// 50547136013: TBSTYLE_FLAT or not, TBSTYLE_LIST, TBSTYLE_TRANSPARENT,
/// TBSTYLE_WRAPABLE, with labels or not).
fn toolbar_top(ctx: &ApiContext, hwnd: u32) -> i32 {
    if ctx.shared.borrow().uxtheme.themed {
        return 0;
    }
    top_margin(style_of(ctx, hwnd))
}

pub(super) fn top_margin(style: u32) -> i32 {
    if style & TBSTYLE_FLAT != 0 { 0 } else { 2 }
}

/// The divider a toolbar without CCS_NODIVIDER has: its WM_NCCALCSIZE
/// takes 2 from the client area's top inside the frame, where it draws
/// a line in COLOR_3DSHADOW over one in COLOR_3DHILIGHT (#1027; Windows
/// Server 2022 and 2025, comctl32 versions 5 and 6, nc1018.c, run
/// 50516485587: a toolbar 40 high has a client area of 38 starting 2
/// down, a WS_BORDER one's 3 down).
pub(super) fn sync_divider(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(window) = shared.gui.window_mut(hwnd) else { return };
    let top = if window.style & CCS_NODIVIDER == 0 { 2 } else { 0 };
    if window.nc_extra_top != top {
        window.nc_extra_top = top;
        window.nc_dirty = true;
    }
}

/// The font a toolbar, a status bar and a rebar have before WM_SETFONT
/// (WM_GETFONT answers it): the icon title and status font, Segoe UI 9
/// (12 pixels, lines 15 high; OTW's stand-in, Selawik, has lines of 16,
/// as on Windows). Windows Server 2022 and 2025, comctl32
/// version 5 (#985; bars985.c, run 50504366329): all three answer
/// WM_GETFONT with "Segoe UI" -12, and size themselves by it: a
/// TBSTYLE_LIST button "First" 33 x 21 (its label 22 and 11), a status
/// bar 22 high.
pub(crate) fn give_bar_font(ctx: &ApiContext, hwnd: u32) -> u32 {
    let font = crate::win32::controls::command_link_fonts(ctx).1;
    let mut shared = ctx.shared.borrow_mut();
    match shared.gui.window_mut(hwnd) {
        Some(w) if w.font == 0 => {
            w.font = font;
            font
        }
        Some(w) => w.font,
        None => 0,
    }
}

pub(super) fn rects(ctx: &ApiContext, hwnd: u32) -> Vec<Rect> {
    let width = client(ctx, hwnd).0;
    let top = toolbar_top(ctx, hwnd);
    let m = metrics(ctx, hwnd);
    with_toolbar(ctx, hwnd, |toolbar| layout(toolbar, &m, width, top))
}

pub(super) fn invalidate(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

pub(super) fn notify_parent(ctx: &ApiContext, hwnd: u32) -> (u32, u32) {
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(hwnd);
    let parent = shared.gui.ext.get::<crate::win32::comctl32::Controls>().toolbars.get(&hwnd).map(|t| t.parent).filter(|p| *p != 0);
    (parent.or(window.map(|w| w.parent)).unwrap_or(0), window.map(|w| w.id).unwrap_or(0))
}

/// Toolbars size themselves to the top of their parent.
pub(super) fn auto_size(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let style = style_of(ctx, hwnd);
    if style & (CCS_NORESIZE | CCS_NOPARENTALIGN) != 0 {
        invalidate(ctx, hwnd);
        return;
    }
    let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap_or(0);
    let width = client(ctx, parent).0;
    let rects = {
        let top = toolbar_top(ctx, hwnd);
        let m = metrics(ctx, hwnd);
        with_toolbar(ctx, hwnd, |toolbar| layout(toolbar, &m, width, top))
    };
    // The rows and 4, flat or not, and the frame and divider round them
    // (#1027: Windows' client areas are 26 and 42 for buttons 22 and 38
    // high, with or without TBSTYLE_FLAT, nc1018.c, run 50516485587).
    let button_height = with_toolbar(ctx, hwnd, |t| t.button_size.1);
    let top = toolbar_top(ctx, hwnd);
    let bottom = rects.iter().map(|r| r.bottom).max().unwrap_or(top + button_height);
    let (_, t, _, b) = ctx.shared.borrow().gui.window(hwnd).map(user::nc_insets).unwrap_or_default();
    let height = bottom - top + 4 + t + b;
    user::set_window_pos(ctx, memory, hwnd, 0, 0, 0, width, height, 0x4 | 0x10);
    invalidate(ctx, hwnd);
}

pub(super) fn index_of(ctx: &ApiContext, hwnd: u32, command: u32) -> Option<usize> {
    with_toolbar(ctx, hwnd, |toolbar| toolbar.buttons.iter().position(|b| b.command == command))
}

/// Where a button's label goes (Wine's rcText): the button less its
/// drop-down arrow and edges; in a TBSTYLE_LIST toolbar right of the
/// image, else below it. A pressed or checked button's moves down and
/// right with it.
pub(super) fn text_rect(toolbar: &Toolbar, m: &Metrics, button: &Button, rect: Rect) -> Rect {
    let mut r = rect;
    if has_arrow(toolbar, button) {
        r.right = (r.right - DROPDOWN_ARROW).max(r.left);
    }
    r = Rect::new(r.left + EDGE, r.top, r.right - EDGE, r.bottom);
    if m.list && button.image == I_IMAGENONE {
        r.left += m.pad.0 / 2;
    } else if m.list {
        r.left += m.bitmap.0 + LIST_GAP + 2;
    } else if m.images > 0 {
        r.top += m.pad.1 / 2 + m.bitmap.1 + 1;
    } else {
        r.top += m.pad.1 / 2 + 2;
    }
    if button.state & (TBSTATE_PRESSED | TBSTATE_CHECKED) != 0 {
        r = r.offset(1, 1);
    }
    r
}

/// A label of `width` in its text rectangle: a list toolbar's left and
/// centred on the line (DT_LEFT | DT_VCENTER | DT_SINGLELINE), else
/// centred along the top (DT_CENTER).
pub(super) fn text_origin(m: &Metrics, r: Rect, width: i32) -> (i32, i32) {
    if m.list {
        (r.left, r.top + (r.height() - m.text_height) / 2)
    } else {
        (r.left + (r.width() - width) / 2, r.top)
    }
}

/// Where a button's image goes: centred in a toolbar without text, as
/// before; with labels where Windows puts it (Wine's rcBitmap): at the
/// padding's half from the top, centred across or, in a list toolbar,
/// at the left.
pub(super) fn image_origin(toolbar: &Toolbar, m: &Metrics, button: &Button, rect: Rect, image: (i32, i32)) -> (i32, i32) {
    let arrow = if has_arrow(toolbar, button) { DROPDOWN_ARROW } else { 0 };
    let shift = i32::from(button.state & (TBSTATE_PRESSED | TBSTATE_CHECKED) != 0);
    if !has_labels(toolbar) {
        return (rect.left + (rect.width() - arrow - image.0) / 2 + shift, rect.top + (rect.height() - image.1) / 2 + shift);
    }
    let x = if m.list {
        rect.left + EDGE + if shows_label(toolbar, button) { m.pad.0 / 2 } else { LIST_GAP / 2 }
    } else {
        rect.left + (rect.width() - arrow - m.bitmap.0) / 2
    };
    (x + shift, rect.top + m.pad.1 / 2 + shift)
}
