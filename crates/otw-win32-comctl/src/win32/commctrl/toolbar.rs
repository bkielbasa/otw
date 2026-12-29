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
/// What a BTNS_DROPDOWN button's arrow adds to its width with
/// TBSTYLE_EX_DRAWDDARROWS: Windows Server 2022 and 2025, comctl32
/// versions 5 and 6 (#2236; tb2222.c, run 51851142525: buttons of 23,
/// 41 and 80 are 38, 56 and 95 wide, a TBSTYLE_LIST toolbar's of 43 58).
pub(super) const DROPDOWN_ARROW: i32 = 15;

#[derive(Clone, Debug, Default)]
pub(super) struct Button {
    pub(super) image: i32,
    pub(super) command: u32,
    pub(super) state: u8,
    pub(super) style: u8,
    /// dwData, pointer-sized: a 64-bit program's whole (#2082).
    pub(super) data: u64,
    /// Its label, as UTF-16 (a W program's whole, #717).
    pub(super) text: Vec<u16>,
    /// Its own width (TBIF_SIZE), 0 for the toolbar's.
    pub(super) cx: i32,
    /// Its label's width as drawn (its `&` prefixes taken out), in the
    /// toolbar's face (`label_face`).
    pub(super) label_width: i32,
    /// Its label's width with its `&` prefixes counted as characters:
    /// what version 5 sizes the buttons by (`calc_strings`).
    pub(super) raw_width: i32,
    /// A BTNS_AUTOSIZE button's width as it was last measured
    /// (`measure_autosize`): kept until something measures it again.
    pub(super) auto_cx: i32,
    /// The string its iString numbers (TB_ADDSTRING's), until
    /// TB_SETBUTTONINFO gives it a label of its own: its label once the
    /// toolbar has that string, even if it is added later (#1184,
    /// `strings_added`).
    pub(super) string: Option<usize>,
    /// Version 6: its label is a string added after it, which measuring
    /// it as a BTNS_AUTOSIZE button leaves out (`autosize_width`).
    pub(super) late: bool,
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
    /// A label line's height where it is not the font's (0: the
    /// font's): comctl32 version 6 after WM_SETFONT (`font_changed`).
    pub(super) line: i32,
    /// The images TB_ADDBITMAP has added: its next answer (0 at first
    /// with an image list of the program's too, #1086).
    pub(super) added_images: u32,
    /// The bitmaps TB_ADDBITMAP has added (`toolbar_bitmaps`).
    pub(super) added_bitmaps: Vec<super::toolbar_bitmaps::Added>,
    /// The left button went down here (the command it was on, -1 off
    /// the buttons) and is not up yet: its release tells NM_CLICK
    /// (#2222, `toolbar_mouse`).
    pub(super) left_down: Option<i32>,
    /// The style the toolbar goes by and TB_GETSTYLE answers, apart from
    /// the window's (#2342): the one it was created with (`created_style`),
    /// then TB_SETSTYLE's or SetWindowLong's.
    pub(super) style: Option<u32>,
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
            line: 0,
            added_images: 0,
            added_bitmaps: Vec::new(),
            left_down: None,
            style: None,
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

/// A string argument of an A or W message as UTF-16 (none below 0x10000),
/// at its whole address: a 64-bit program's may be above 4 GiB (#2076).
pub(super) fn read_units(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if va < 0x10000 {
        Vec::new()
    } else if wide {
        unicode::read_wstr_at(memory, va)
    } else {
        unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, va))
    }
}

/// Text into an A or W message's buffer of `capacity` characters, cut to
/// it: UTF-16 for W, the code page's for A. Returns the characters
/// written (without the NUL). (The buffer whole, #2076.)
pub(super) fn write_units(memory: &mut dyn GuestMemory, va: u64, capacity: usize, text: &[u16], wide: bool) -> usize {
    if va == 0 || capacity == 0 {
        return 0;
    }
    if wide {
        let count = text.len().min(capacity - 1);
        unicode::write_wide_at(memory, va, &text[..count], true);
        count
    } else {
        let mut bytes = unicode::wide_to_ansi(text);
        bytes.truncate(capacity - 1);
        let count = bytes.len();
        bytes.push(0);
        let _ = memory.write_bytes_at(va, &bytes);
        count
    }
}

/// A TBBUTTON at `va`, whole; its iString whole too: a 64-bit
/// program's string above 4 GiB may have a low half under 0x10000, once
/// taken for a string's number (#2076).
pub(super) fn read_button(memory: &mut dyn GuestMemory, va: u64, wide: bool, strings: &[Vec<u16>]) -> Button {
    let v = crate::win32::x64::View::new_at(memory, &TBBUTTON, va);
    let string = v.get(memory, 6);
    // (dwData whole, #2082.)
    let (image, command, state, style, data) =
        (v.get32(memory, 0), v.get32(memory, 1), v.get32(memory, 2) as u8, v.get32(memory, 3) as u8, v.get(memory, 5));
    // (-1: none; below 0x10000 a string's number, #1184.)
    let (text, number) = if string as u32 == u32::MAX && (string >> 32 == 0 || string == u64::MAX) {
        (Vec::new(), None)
    } else if string >= 0x10000 {
        (read_units(memory, string, wide), None)
    } else {
        (strings.get(string as usize).cloned().unwrap_or_default(), Some(string as usize))
    };
    Button { image: image as i32, command, state, style, data, text, string: number, ..Default::default() }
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
    /// Comctl32 version 6 (a program with the manifest for it).
    pub(super) themed: bool,
}

impl Default for Metrics {
    fn default() -> Self {
        Self { list: false, bitmap: (16, 16), images: 0, font: LabelFont::default(), text_height: label_face().height, pad: PAD, themed: false }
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
/// raster one (MS Sans Serif) in OTW's bitmap face, with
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

/// Whether a button shows its label: text rows allowed, not hidden, and
/// in a TBSTYLE_LIST toolbar under TBSTYLE_EX_MIXEDBUTTONS only a
/// BTNS_SHOWTEXT button's. A toolbar without TBSTYLE_LIST shows every
/// label with the style too: Windows Server 2022 and 2025, comctl32
/// versions 5 and 6 (#1185; tb1086.c, run 50801590477: its buttons stay
/// 65 x 42, the BTNS_AUTOSIZE ones 44, 69 and 32 wide, where a
/// TBSTYLE_LIST toolbar's are 85 x 22 and 24 wide).
pub(super) fn shows_label(toolbar: &Toolbar, m: &Metrics, button: &Button) -> bool {
    button.state & TBSTATE_HIDDEN == 0 && may_show_label(toolbar, m, button)
}

/// `shows_label` whether or not the button is hidden.
fn may_show_label(toolbar: &Toolbar, m: &Metrics, button: &Button) -> bool {
    let hidden_by_style = m.list && toolbar.ex_style & TBSTYLE_EX_MIXEDBUTTONS != 0 && button.style & BTNS_SHOWTEXT == 0;
    toolbar.max_text_rows > 0 && !hidden_by_style && !button.text.is_empty()
}

/// Whether the toolbar has text at all: its buttons are then sized by
/// it; a toolbar of images alone keeps the sizes it was given.
pub(super) fn has_labels(toolbar: &Toolbar) -> bool {
    !toolbar.strings.is_empty() || toolbar.buttons.iter().any(|b| !b.text.is_empty())
}

/// A button's label size as measured, (0, 0) when it shows none.
fn string_size(toolbar: &Toolbar, button: &Button, m: &Metrics) -> (i32, i32) {
    if shows_label(toolbar, m, button) { (sizing_width(button, m), m.text_height) } else { (0, 0) }
}

/// A label's width as the buttons' common size counts it: as drawn in
/// version 6, with its `&` prefixes as characters in version 5. Windows
/// Server 2022 and 2025 (#2236; tb2222.c, run 51851142525, Segoe UI 9):
/// "&Save", 34 wide whole and 24 drawn, makes the buttons 41 wide in
/// version 5 (a TBSTYLE_LIST toolbar's 61) and 31 (51) in version 6; a
/// BTNS_AUTOSIZE button of it is 35 wide in both.
fn sizing_width(button: &Button, m: &Metrics) -> i32 {
    if m.themed { button.label_width } else { button.raw_width.max(button.label_width) }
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
        // A label TBSTYLE_EX_MIXEDBUTTONS alone hides counts across:
        // Windows Server 2022 and 2025, comctl32 versions 5 and 6
        // (#1086; tb1086.c, run 50801590477): a TBSTYLE_LIST toolbar's
        // buttons, 85 x 25 for "Second", are 85 x 22 with the style.
        let hidden_by_style = button.state & TBSTATE_HIDDEN == 0 && !button.text.is_empty() && !shows_label(toolbar, m, button);
        size = (size.0.max(if hidden_by_style { sizing_width(button, m) } else { w }), size.1.max(h));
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
    // (And a label narrower than the images counts as wide as they are:
    // #2236; tb2222.c, run 51851142525: "i", 3 wide, and "W", 11, make a
    // TBSTYLE_LIST toolbar's buttons 43 wide under images of 16, "Wh",
    // 18, 45.)
    if m.list && string.0 < m.bitmap.0 {
        string.0 = m.bitmap.0;
    }
    let (mut cx, cy) = measure_button_with(m, string, true, m.images > 0, Some(0));
    if !has_labels(toolbar) {
        return (cx, cy);
    }
    // (`whole_arrow`: room for a BTNS_WHOLEDROPDOWN button's arrow.)
    if !m.list && toolbar.buttons.iter().any(|b| b.style & BTNS_WHOLEDROPDOWN != 0 && b.style & BTNS_SEP == 0) {
        cx = cx.max(m.bitmap.0 + WHOLE_ROOM);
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
        .filter(|b| shows_label(toolbar, m, b))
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
/// changed. With `widths` a toolbar with text measures its
/// BTNS_AUTOSIZE buttons too (`measure_autosize`).
fn calc(toolbar: &mut Toolbar, m: &Metrics, rows: i32, bare: bool, widths: bool) -> bool {
    if widths && has_labels(toolbar) {
        measure_autosize(toolbar, m, None);
    }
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

/// The width a BTNS_AUTOSIZE button is given when it is measured: its
/// label with its edges, or its image, and the padding; a TBSTYLE_LIST
/// toolbar's the image and its gap, the label with its edges, and the
/// padding. Windows Server 2022 and 2025, comctl32 versions 5 and 6:
/// #1008 (bars985.c, run 50504366329: with the standard images "First",
/// 22 in Segoe UI 9, is 33 wide, 7, 2 x 2 and 22); #886 (LABELS guests,
/// run 50394543470: a TBSTYLE_LIST button is its label and 31, one whose
/// image is I_IMAGENONE its label and 11); #1086 (tb1086.c, run
/// 50801590477, in DejaVu Sans 16: "First", 33, is 44, a TBSTYLE_LIST
/// toolbar's 64 with images of 16 and 72 with images of 24; without a
/// label 23 and 31, a TBSTYLE_LIST toolbar's 27 and 35); #1040
/// (tb1040.c, run 50547136013: I_IMAGENONE and no label, 7). Version
/// 6 leaves out a label that is a string added after the button
/// (`Button::late`; #1184, tb1184.c, run 50819001280: "Str" makes such
/// buttons 30 x 42, but they stay 23 wide, a TBSTYLE_LIST toolbar's 27,
/// through TB_ADDSTRING, TB_SETBUTTONINFO's width of 0 and TB_AUTOSIZE;
/// version 5's are 34 and 54).
fn autosize_width(toolbar: &Toolbar, m: &Metrics, button: &Button) -> i32 {
    let label = (may_show_label(toolbar, m, button) && !button.late).then_some(2 * EDGE + button.label_width);
    let image = button.image != I_IMAGENONE;
    if m.list {
        m.pad.0 + if image { m.bitmap.0 + LIST_GAP } else { 0 } + label.unwrap_or(0)
    } else if let Some(label) = label {
        m.pad.0 + label.max(m.bitmap.0)
    } else {
        m.pad.0 + if image { m.bitmap.0 } else { 0 }
    }
}

/// Measure BTNS_AUTOSIZE buttons (`only` one, or all): a button keeps
/// the width it is given here until it is measured again, whatever
/// happens to the images, the padding or the buttons' size meanwhile.
/// Windows Server 2022 and 2025, comctl32 versions 5 and 6 (#1086;
/// tb1086.c, run 50801590477): buttons measured with images of 24 keep
/// their widths (31, a TBSTYLE_LIST toolbar's 35, "First" 72) across
/// TB_SETIMAGELIST, TB_SETBITMAPSIZE, TB_ADDBITMAP, TB_SETBUTTONSIZE,
/// TB_SETPADDING, TB_AUTOSIZE, TB_DELETEBUTTON, TB_HIDEBUTTON,
/// TB_SETSTATE, TB_CHANGEBITMAP, TB_SETINDENT, TB_SETSTYLE, a new size
/// and TB_SETBUTTONINFO's image; measured are a button when it is added,
/// when TB_SETBUTTONINFO gives it a label, BTNS_AUTOSIZE or a width of
/// 0, and all of them when a toolbar with labels sizes its buttons
/// (`calc`) and when TBSTYLE_EX_MIXEDBUTTONS changes.
pub(super) fn measure_autosize(toolbar: &mut Toolbar, m: &Metrics, only: Option<usize>) {
    for index in 0..toolbar.buttons.len() {
        if only.is_some_and(|i| i != index) || toolbar.buttons[index].style & BTNS_AUTOSIZE == 0 {
            continue;
        }
        let width = autosize_width(toolbar, m, &toolbar.buttons[index]);
        toolbar.buttons[index].auto_cx = width;
    }
}

/// The width of a button with an image that can show no label, where
/// that is not its own: with TB_SETMAXTEXTROWS 0 a BTNS_AUTOSIZE
/// button's, and in a TBSTYLE_LIST toolbar with TBSTYLE_EX_MIXEDBUTTONS
/// that of every button without BTNS_SHOWTEXT. The image and the
/// padding, a TBSTYLE_LIST toolbar's the image, its gap and the edges.
/// The width the button was measured with comes back with the labels.
/// Windows Server 2022 and 2025, comctl32 versions 5 and 6 (#1086;
/// tb1086.c, run 50801590477): images of 16 make such buttons 23 and 24
/// wide, the others 23 and 43; after TB_SETMAXTEXTROWS 1 unlabelled
/// buttons are 31 and 35 again, as measured with images of 24.
pub(super) fn textless_width(toolbar: &Toolbar, m: &Metrics, button: &Button) -> Option<i32> {
    if button.image == I_IMAGENONE || button.style & BTNS_SEP != 0 || button.cx != 0 {
        return None;
    }
    let mixed = m.list && toolbar.ex_style & TBSTYLE_EX_MIXEDBUTTONS != 0 && button.style & BTNS_SHOWTEXT == 0;
    if !mixed && !(toolbar.max_text_rows <= 0 && button.style & BTNS_AUTOSIZE != 0) {
        return None;
    }
    Some(if m.list { m.bitmap.0 + LIST_GAP + 2 * EDGE } else { m.bitmap.0 + m.pad.0 })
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
    let width = if let Some(width) = textless_width(toolbar, m, button) {
        width
    } else if button.style & BTNS_AUTOSIZE != 0 {
        button.auto_cx
    } else if m.list && toolbar.ex_style & TBSTYLE_EX_MIXEDBUTTONS != 0 {
        // A TBSTYLE_LIST toolbar with TBSTYLE_EX_MIXEDBUTTONS sizes each
        // button by its own label, BTNS_AUTOSIZE or not (#2236;
        // tb2222.c, run 51851142525, "widths list mixed show text": the
        // buttons' size is 43 for "i", 3 wide, but the BTNS_SHOWTEXT
        // button of it is 34 wide and one without a label 27).
        autosize_width(toolbar, m, button)
    } else {
        toolbar.button_size.0 + arrow_room(toolbar, m).0
    };
    width + if has_arrow(toolbar, button) { DROPDOWN_ARROW } else { 0 } + if whole_arrow(toolbar, m, button) { WHOLE_ARROW } else { 0 }
}

/// What a BTNS_WHOLEDROPDOWN button's arrow adds to its width.
const WHOLE_ARROW: i32 = 9;
/// What a labelled toolbar's buttons are wide at least, past their
/// images, when one of them is a BTNS_WHOLEDROPDOWN button.
const WHOLE_ROOM: i32 = 26;

/// Whether a BTNS_WHOLEDROPDOWN button is `WHOLE_ARROW` wider for its
/// arrow: always in a TBSTYLE_LIST toolbar; else when it shows no label,
/// and a BTNS_AUTOSIZE one also when its label is narrower than its
/// image and the arrow. One with a label and the buttons' common width
/// is no wider, but the common width is the images' and `WHOLE_ROOM` at
/// least (`calc_size`).
///
/// Windows Server 2022 and 2025, comctl32 versions 5 and 6 (#2236;
/// tb2222.c, runs 51851142525 and 51854970594, two buttons in Segoe UI
/// 9, `testdata/tb2236*-windows.txt`). Images of 16: labelled "i", both
/// are 42 wide, "Second" (39) 46; the second without a label 51 and 55;
/// neither labelled 32, a TBSTYLE_LIST toolbar's 36 (their size 23 and
/// 27); a TBSTYLE_LIST toolbar's 52 for "i" where plain buttons are 43,
/// 33 where TBSTYLE_EX_MIXEDBUTTONS hides the label (24). BTNS_AUTOSIZE:
/// "Wh" (18) 38, "First" (22) 42, "&Save" (24) 44, but "Who" (25) 36 and
/// "Whole" (34) 45, as without the style; after a button labelled "A
/// longer label" the same. Images of 24: 50 wide at least; BTNS_AUTOSIZE
/// "Open" (29) 49, "Whole" (34) 45. Images of 32: 58.
fn whole_arrow(toolbar: &Toolbar, m: &Metrics, button: &Button) -> bool {
    if button.style & BTNS_WHOLEDROPDOWN == 0 {
        return false;
    }
    if m.list || !may_show_label(toolbar, m, button) {
        return true;
    }
    button.style & BTNS_AUTOSIZE != 0 && button.label_width < m.bitmap.0 + WHOLE_ARROW
}

/// What comctl32 version 6 adds to the buttons' size in a toolbar with
/// labels and TBSTYLE_EX_DRAWDDARROWS that has a BTNS_DROPDOWN button:
/// 6 across and 8 down, TB_GETBUTTONSIZE's too. Windows Server 2022 and
/// 2025 (#2236; tb2222.c, run 51851142525): "i" under images of 16 makes
/// such buttons 29 x 46 (23 x 38 in version 5 and without the arrows),
/// 44 wide with the arrow; a TBSTYLE_LIST toolbar's 49 x 30 (43 x 22);
/// under images of 24 37 x 54 (31 x 46); TB_SETBUTTONSIZE's 40 x 30 reads
/// 46 x 38.
pub(super) fn arrow_room(toolbar: &Toolbar, m: &Metrics) -> (i32, i32) {
    let arrows = m.themed && toolbar.ex_style & TBSTYLE_EX_DRAWDDARROWS != 0 && has_labels(toolbar);
    if arrows && toolbar.buttons.iter().any(|b| b.style & BTNS_DROPDOWN != 0 && b.style & BTNS_SEP == 0) { (6, 8) } else { (0, 0) }
}

/// TB_GETMAXSIZE's size for buttons laid out at `rects` (its handler
/// has what Windows gives).
pub(super) fn max_size(toolbar: &Toolbar, m: &Metrics, rects: &[Rect]) -> (i32, i32) {
    let right = if m.themed {
        rects.iter().map(|r| r.right).max().unwrap_or(0)
    } else {
        toolbar.buttons.iter().filter(|b| b.state & TBSTATE_HIDDEN == 0).map(|b| if b.style & BTNS_SEP != 0 { 8 } else { toolbar.button_size.0 }).sum()
    };
    (right, rects.iter().map(|r| r.bottom).max().unwrap_or(0) - rects.iter().map(|r| r.top).min().unwrap_or(0))
}

/// TB_GETIDEALSIZE's width: the visible buttons' and separators' widths
/// side by side, whatever the toolbar's width, its rows and its indent.
/// Windows Server 2022 and 2025, comctl32 versions 5 and 6 (#2741;
/// `scripts/windows-oracle/bcdboot2741.c`, run 52495572892,
/// `testdata/tb2741-windows.txt`).
pub(super) fn ideal_width(toolbar: &Toolbar, m: &Metrics) -> i32 {
    toolbar.buttons.iter().filter(|b| b.state & TBSTATE_HIDDEN == 0).map(|b| button_width(toolbar, m, b)).sum()
}

/// Button rectangles in client coordinates (hidden buttons are empty),
/// wrapping onto more rows when the toolbar is too narrow.
pub(super) fn layout(toolbar: &Toolbar, m: &Metrics, width: i32, top: i32) -> Vec<Rect> {
    let mut x = toolbar.indent;
    let mut y = top;
    let h = toolbar.button_size.1 + arrow_room(toolbar, m).1;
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
    // (The images' size is the toolbar's own: TB_SETIMAGELIST makes it
    // the list's, TB_SETBITMAPSIZE and the standard images another.)
    let images = match lists.get(&image_list) {
        Some(l) if image_list != 0 => l.images.len(),
        _ => lists.get(&own_list).filter(|_| own_list != 0).map(|l| l.images.len()).unwrap_or(0),
    };
    drop(shared);
    let font = LabelFont::of_window(ctx, hwnd).drawn();
    let (pad, line) = with_toolbar(ctx, hwnd, |t| (t.padding, t.line));
    let themed = ctx.shared.borrow().uxtheme.themed;
    Metrics { list, bitmap, images, font, text_height: if line > 0 { line } else { font.height() }, pad, themed }
}

/// Measure the labels of the buttons from `from` on, `count` of them,
/// in the toolbar's font.
pub(super) fn measure_labels(ctx: &ApiContext, hwnd: u32, from: usize, count: usize) {
    let font = LabelFont::of_window(ctx, hwnd).drawn();
    let texts: Vec<(Vec<u16>, bool)> = with_toolbar(ctx, hwnd, |t| t.buttons.iter().skip(from).take(count).map(|b| (b.text.clone(), b.style & BTNS_NOPREFIX != 0)).collect());
    let widths: Vec<(i32, i32)> = texts
        .iter()
        .map(|(text, no_prefix)| {
            let drawn = if text.is_empty() { 0 } else { label_width(ctx, &font, text, *no_prefix) };
            (drawn, if *no_prefix || !text.contains(&u16::from(b'&')) { drawn } else { font.width(ctx, text) })
        })
        .collect();
    with_toolbar(ctx, hwnd, |t| {
        for (index, (drawn, raw)) in widths.into_iter().enumerate() {
            t.buttons[from + index].label_width = drawn;
            t.buttons[from + index].raw_width = raw;
        }
    });
}

/// WM_SETFONT's font is the toolbar's now, its lines `old` high before.
/// Version 5 measures every label in it. Version 6 keeps the widths the
/// labels were measured with, and a line no higher than it was while
/// there are labels: Windows Server 2022 and 2025 (#1086; tb1086.c, run
/// 50801590477): "First", "Second", "Ab" and "Pl" under the standard
/// images in DejaVu Sans 16 are 44, 69, 32 and 65 wide and 42 high;
/// WM_SETFONT of DejaVu Sans 24 makes version 5's 61, 97, 42 and 93 x
/// 51 and leaves version 6's as they were; from 24 to 16 version 6's
/// keep 61, 97, 42 and 93 and are 42 high. A label given later is
/// measured in the new font ("Longer label" 155), a BTNS_AUTOSIZE
/// button added later too, and the lines are the font's again (63 wide,
/// 51 high; `added`); TB_SETBUTTONWIDTH makes the lines the font's too.
pub(super) fn font_changed(ctx: &ApiContext, hwnd: u32, old: i32) {
    if !ctx.shared.borrow().uxtheme.themed {
        with_toolbar(ctx, hwnd, |t| t.line = 0);
        let count = with_toolbar(ctx, hwnd, |t| t.buttons.len());
        measure_labels(ctx, hwnd, 0, count);
        return;
    }
    let new = LabelFont::of_window(ctx, hwnd).height();
    with_toolbar(ctx, hwnd, |t| t.line = if old < new && t.buttons.iter().any(|b| !b.text.is_empty()) { old } else { 0 });
}

/// Buttons were added at `from`, `count` of them: measured; a labelled
/// BTNS_AUTOSIZE one makes the lines the font's again (`font_changed`).
pub(super) fn added(ctx: &ApiContext, hwnd: u32, from: usize, count: usize) {
    with_toolbar(ctx, hwnd, |t| {
        if t.buttons.iter().skip(from).take(count).any(|b| b.style & BTNS_AUTOSIZE != 0 && !b.text.is_empty()) {
            t.line = 0;
        }
    });
    measure_labels(ctx, hwnd, from, count);
    let m = metrics(ctx, hwnd);
    with_toolbar(ctx, hwnd, |t| (from..from + count).for_each(|index| measure_autosize(t, &m, Some(index))));
}

/// TB_ADDSTRING added strings: a button whose iString numbers one of
/// them takes it as its label, measured in the toolbar's font. Windows
/// Server 2022 and 2025 (#1184; tb1184.c, run 50819001280): buttons
/// added with iString 0 and no strings have no label; "Str" added later
/// is the label of each (TB_GETBUTTONTEXT), a button numbering a string
/// still missing gets its label when that one comes. Version 6 leaves
/// such a label out of a BTNS_AUTOSIZE button's width (`late`).
pub(super) fn strings_added(ctx: &ApiContext, hwnd: u32) {
    let themed = ctx.shared.borrow().uxtheme.themed;
    let labelled: Vec<usize> = with_toolbar(ctx, hwnd, |t| {
        let strings = &t.strings;
        let mut labelled = Vec::new();
        for (index, button) in t.buttons.iter_mut().enumerate() {
            if let Some(text) = button.string.filter(|_| button.text.is_empty()).and_then(|n| strings.get(n)) {
                button.text = text.clone();
                button.late = themed;
                labelled.push(index);
            }
        }
        labelled
    });
    for index in labelled {
        measure_labels(ctx, hwnd, index, 1);
    }
}

/// Size the buttons to their labels; a toolbar that may size itself
/// follows a new button height.
pub(super) fn recalc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    recalc_with(ctx, memory, hwnd, false, false);
}

/// `recalc`, the BTNS_AUTOSIZE buttons of a toolbar with text measured
/// too (`calc`): buttons were added.
pub(super) fn recalc_widths(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    recalc_with(ctx, memory, hwnd, false, true);
}

/// `recalc_widths`, a TBSTYLE_LIST toolbar without labels measured too
/// (`calc`).
pub(super) fn remeasure(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    recalc_with(ctx, memory, hwnd, true, true);
}

fn recalc_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, bare: bool, widths: bool) {
    let m = metrics(ctx, hwnd);
    let rows = text_rows(ctx, &with_toolbar(ctx, hwnd, |t| t.clone()), &m);
    if with_toolbar(ctx, hwnd, |t| calc(t, &m, rows, bare, widths)) {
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

/// The style a toolbar goes by, its own (`Toolbar::style`); a status
/// bar's, and that of a toolbar not given one, the window's.
pub(super) fn style_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    let shared = ctx.shared.borrow();
    let own = shared.gui.ext.get::<crate::win32::comctl32::Controls>().toolbars.get(&hwnd).and_then(|t| t.style);
    own.or_else(|| shared.gui.window(hwnd).map(user::full_style)).unwrap_or(0)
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
    let top = if style_of(ctx, hwnd) & CCS_NODIVIDER == 0 { 2 } else { 0 };
    let mut shared = ctx.shared.borrow_mut();
    let Some(window) = shared.gui.window_mut(hwnd) else { return };
    if window.nc_extra_top != top {
        window.nc_extra_top = top;
        window.nc_dirty = true;
    }
}

/// The font a toolbar, a status bar and a rebar have before WM_SETFONT
/// (WM_GETFONT answers it): the icon title and status font, Segoe UI 9
/// (12 pixels, lines 15 high; OTW's stand-in, Selawik, has Segoe UI's
/// cell, #1083). Windows Server 2022 and 2025, comctl32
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
        rect.left + EDGE + if shows_label(toolbar, m, button) { m.pad.0 / 2 } else { LIST_GAP / 2 }
    } else {
        rect.left + (rect.width() - arrow - m.bitmap.0) / 2
    };
    (x + shift, rect.top + m.pad.1 / 2 + shift)
}
