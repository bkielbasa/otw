//! Pure font measurement, dialog unit, edit state, and combo geometry
//! helpers shared between the Win32 core (`SharedState`, `GuiState`,
//! `user`, `xp_user`) and the controls family (#2821).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{gdi, gfx, ApiContext, GuestWindow, SharedState};

/// The stock SYSTEM_FONT: what a control never sent WM_SETFONT draws
/// with, as on Windows (#549; its WM_GETFONT stays 0).
pub const SYSTEM_FONT: u32 = gdi::STOCK_BASE + 13 * 4;

/// The font a control's text is in: WM_SETFONT's, else the System font.
pub fn font_or_system(handle: u32) -> u32 {
    if handle == 0 {
        SYSTEM_FONT
    } else {
        handle
    }
}

/// The GDI font handle `hwnd` draws its control text in.
pub fn control_font(shared: &SharedState, hwnd: u32) -> u32 {
    font_or_system(shared.gui.window(hwnd).map_or(0, |w| w.font))
}

/// A font's cell height (tmHeight): a TrueType font's, else its raster
/// face's.
pub fn font_cell_height(shared: &SharedState, font: u32) -> i32 {
    crate::win32::ttfont::handle_font(shared, font)
        .map_or_else(|| shared.gdi.font(font).face().height, |truetype| truetype.text_metrics().height)
}

/// The frame round a combo box's field: its window is the field and
/// three pixels above and below (2 x SM_CYFIXEDFRAME, as WinForms'
/// `GetComboHeight` adds it up after user32).
pub const COMBO_FIELD_FRAME: i32 = 6;

/// Whether windows of class `name` are combo boxes (ComboBoxEx32 is one,
/// with the extended messages on top).
pub fn is_combo_class(name: &str) -> bool {
    name.eq_ignore_ascii_case("ComboBox") || name.eq_ignore_ascii_case("ComboBoxEx32")
}

/// Whether `w` is a combo box (`ComboBox` or `ComboBoxEx32`, or a class
/// built over one).
pub fn is_combo_window(w: &GuestWindow) -> bool {
    w.combo || w.is_control("ComboBox") || w.is_control("ComboBoxEx32")
}

/// The ComboBox inside ComboBoxEx32 `ex` (0: none).
pub fn combo_ex_inner_of(ctx: &ApiContext, ex: u32) -> u32 {
    let shared = ctx.shared.borrow();
    if !shared.gui.window(ex).is_some_and(|w| w.is_control("ComboBoxEx32")) {
        return 0;
    }
    shared
        .gui
        .windows
        .iter()
        .find(|w| w.parent == ex && w.class.eq_ignore_ascii_case("ComboBox"))
        .map_or(0, |w| w.hwnd)
}

/// A combo box's field height (CB_GETITEMHEIGHT -1): the one
/// CB_SETITEMHEIGHT -1 set, else its font's cell and two pixels, as
/// Windows makes it (#569). `hwnd` 0 or a window not made yet: the System
/// font's.
pub fn combo_field_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    // (A ComboBoxEx32's field is its ComboBox's, #2362.)
    let hwnd = match combo_ex_inner_of(ctx, hwnd) {
        0 => hwnd,
        inner => inner,
    };
    let shared = ctx.shared.borrow();
    match shared.gui.window(hwnd).map(|w| w.control.field_height) {
        Some(set) if set > 0 => set,
        _ => font_cell_height(&shared, control_font(&shared, hwnd)) + 2,
    }
}

/// A drop-down combo box's closed height: its field and frame (#569).
pub fn combo_closed_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    combo_field_height(ctx, hwnd) + COMBO_FIELD_FRAME
}

/// The resource ordinal an item's title is (0xFFFF and the ordinal in the
/// template, kept so in `title_wide`): an icon's or a bitmap's static.
pub fn title_ordinal(title_wide: &[u16]) -> Option<u16> {
    match title_wide {
        [0xFFFF, ordinal] => Some(*ordinal),
        _ => None,
    }
}

const DWL_MSGRESULT: usize = 0;

/// DWLP_MSGRESULT is an LRESULT: 8 bytes in a 64-bit process (#282).
fn msg_result_size(ctx: &ApiContext) -> usize {
    if ctx.shared.borrow().x64 { 8 } else { 4 }
}

pub fn set_msg_result(ctx: &ApiContext, hwnd: u32, value: u32) {
    let size = msg_result_size(ctx);
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        if w.extra.len() >= size {
            let value = crate::kernel::syscall::widen(value).to_le_bytes();
            w.extra[DWL_MSGRESULT..DWL_MSGRESULT + size].copy_from_slice(&value[..size]);
        }
    }
}

pub fn msg_result(ctx: &ApiContext, hwnd: u32) -> u32 {
    let size = msg_result_size(ctx);
    let value = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .filter(|w| w.extra.len() >= size)
        .map(|w| {
            let mut bytes = [0u8; 8];
            bytes[..size].copy_from_slice(&w.extra[DWL_MSGRESULT..DWL_MSGRESULT + size]);
            u64::from_le_bytes(bytes)
        })
        .unwrap_or(0);
    // A 64-bit program's result whole.
    crate::win32::x64::give_back(ctx, value)
}

/// A bitmap face's dialog base units, as GdiGetCharDimensions measures
/// them.
fn face_base_units(face: &gfx::FontFace) -> (i32, i32) {
    let sample = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let average = (face.text_width(sample) + 26) / 52;
    (average.max(1), face.height)
}

/// The system font's dialog base units (horizontal, vertical), what
/// GetDialogBaseUnits gives and a dialog whose template names no font (no
/// DS_SETFONT) is laid out by: 8 x 16 at 96 dpi as on Windows (#545).
pub fn base_units() -> (i32, i32) {
    face_base_units(gfx::system_face())
}

/// `base_units` as a program at `dpi` is told them (#1773): above 96 DPI
/// the large System font's, 10 x 20 (`gdi::LARGE_BASE_UNITS`).
pub fn base_units_at(dpi: u32) -> (i32, i32) {
    if dpi > crate::win32::dpi::BASE_DPI {
        crate::win32::gdi::LARGE_BASE_UNITS
    } else {
        base_units()
    }
}

/// The dialog base units of a GDI font, as Windows' dialog manager takes
/// them from its template's font (GdiGetCharDimensions).
pub fn font_base_units(shared: &SharedState, font: u32) -> (i32, i32) {
    let font = EditFont::of(shared, font);
    (font.average.max(1), font.height.max(1))
}

/// A window's dialog base units: those its template's font gave it (fixed
/// when it was made, as Windows keeps them), else the default ones.
pub fn dialog_base_units(shared: &SharedState, hwnd: u32) -> (i32, i32) {
    shared.gui.window(hwnd).and_then(|w| w.dlg_base_units).unwrap_or_else(base_units)
}

/// Dialog units to pixels with base units `(bx, by)`, as MapDialogRect:
/// MulDiv(x, bx, 4) and MulDiv(y, by, 8), rounded half away from zero.
pub fn map_dialog_units(x: i32, y: i32, (bx, by): (i32, i32)) -> (i32, i32) {
    let mul_div = |value: i32, base: i32, div: i32| {
        let product = value * base;
        let half = div / 2;
        if product < 0 { (product - half) / div } else { (product + half) / div }
    };
    (mul_div(x, bx, 4), mul_div(y, by, 8))
}

/// Size in pixels of dialog units of the system font (a dialog with no
/// DS_SETFONT).
pub fn dialog_units_to_pixels(x: i32, y: i32) -> (i32, i32) {
    map_dialog_units(x, y, base_units())
}

/// What an edit keeps beside its text, caret and margins.
#[derive(Clone, Debug, Default)]
pub struct EditExtras {
    /// What EM_UNDO takes back (None: EM_CANUNDO says 0).
    pub undo: Option<EditUndo>,
    /// EM_SETPASSWORDCHAR's character (0: none); None: its style's.
    pub password: Option<u16>,
    /// EM_FMTLINES: its text is given with its soft line breaks.
    pub soft_breaks: bool,
    /// The caret where End put it, after the last character of a line
    /// broken to the edit's width (the place is also the next line's
    /// start).
    pub line_end: Option<usize>,
    /// EM_SETTABSTOPS's stops in dialog units: none, one for all, or each.
    pub tabs: Vec<i32>,
}

/// How an edit's text is changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditChange {
    /// A character typed (or Enter).
    Typed,
    /// WM_PASTE.
    Pasted,
    /// EM_REPLACESEL with its wParam TRUE: it can be undone.
    Replaced,
    /// EM_REPLACESEL with its wParam FALSE: nothing can be undone after.
    ReplacedForGood,
    /// Backspace, Delete, WM_CUT and WM_CLEAR.
    Deleted,
}

/// An edit's one step of undo: the text that went and the text that came,
/// of the changes made one after another. Taken back, it is the step that
/// makes them again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditUndo {
    /// The text that went, and where it was.
    pub deleted: Vec<u16>,
    pub at: usize,
    /// Where the text that came is.
    pub inserted: Option<(usize, usize)>,
    /// It came by typing or EM_REPLACESEL: the caret of a single-line edit
    /// (user32's, not comctl32 6's) is at the text's start when that is
    /// taken back.
    pub typed: bool,
}

impl EditUndo {
    /// The step with `units[start..end]` deleted after it: more text
    /// deleted beside the text deleted last joins it, any other deletion
    /// is a step of its own (Backspace after typing gives back the letter
    /// it took, not the typing).
    pub fn delete(step: Option<Self>, units: &[u16], start: usize, end: usize) -> Self {
        let text = &units[start..end];
        match step {
            Some(mut step) if step.inserted.is_none() && end == step.at => {
                step.deleted.splice(0..0, text.iter().copied());
                step.at = start;
                step
            }
            Some(mut step) if step.inserted.is_none() && start == step.at => {
                step.deleted.extend_from_slice(text);
                step
            }
            _ => Self { deleted: text.to_vec(), at: start, inserted: None, typed: false },
        }
    }

    /// The step with text come at `start..end` after it: over a selection,
    /// or typed where text was deleted, it is one step with what went; a
    /// character typed after the last joins it.
    pub fn insert(step: Option<Self>, start: usize, end: usize, how: EditChange, over: bool) -> Self {
        let typed = matches!(how, EditChange::Typed | EditChange::Replaced);
        match step {
            Some(mut step) if step.inserted.is_none() && (over || (how == EditChange::Typed && step.at == start)) => {
                step.inserted = Some((start, end));
                step.typed = typed;
                step
            }
            Some(mut step) if how == EditChange::Typed && step.inserted.is_some_and(|(_, to)| to == start) => {
                step.inserted = step.inserted.map(|(from, _)| (from, end));
                step.typed = true;
                step
            }
            _ => Self { deleted: Vec::new(), at: start, inserted: Some((start, end)), typed },
        }
    }
}

/// How an edit control measures its text: in the TrueType face its
/// WM_SETFONT font names (`ttfont::names_truetype`), with the advances
/// GDI's GetTextExtentPoint32 gives that font, or else (no font, a
/// raster name such as MS Sans Serif) with OTW's bitmap face.
#[derive(Clone)]
pub struct EditFont {
    /// Each byte's advance (the process's code page).
    pub advances: [i32; 256],
    /// A line's height: the font's cell.
    pub height: i32,
    /// The average width of a-z and A-Z, rounded (GdiGetCharDimensions):
    /// what EC_USEFONTINFO's margins come from.
    pub average: i32,
    pub truetype: bool,
    /// A TrueType font's least left and right side bearings
    /// (GetCharWidthInfo's), which its margins are no wider than.
    pub bearings: (i32, i32),
    pub face: &'static gfx::FontFace,
    /// The TrueType font, for the characters the code page lacks (#668).
    pub font: Option<crate::win32::ttfont::Font>,
    /// The edit's tab stops in pixels (EM_SETTABSTOPS): none, one for all
    /// (every so many), or each.
    pub tabs: Vec<i32>,
}

impl EditFont {
    /// The font of a GDI font handle (0: the System font, #549): measured
    /// once for the font the handle names now, then kept (`EditFonts`).
    pub fn of(shared: &SharedState, handle: u32) -> Self {
        let handle = font_or_system(handle);
        let key = (shared.gdi.font(handle), shared.ttfont.generation());
        if let Some(font) = shared.edit_fonts.get(&key) {
            return font;
        }
        let font = Self::measure(shared, handle);
        shared.edit_fonts.keep(key, font.clone());
        font
    }

    /// Measure the font of a GDI font handle: its 256 advances, cell,
    /// average width and bearings, all of them from the LOGFONT the handle
    /// names and the fonts the program added.
    pub fn measure(shared: &SharedState, handle: u32) -> Self {
        let face = shared.gdi.font(handle).face();
        let truetype = crate::win32::ttfont::handle_font(shared, handle);
        let mut advances = [0; 256];
        let height = match &truetype {
            Some(font) => {
                let units = crate::win32::unicode::ansi_to_wide(&(0..=255u8).collect::<Vec<u8>>());
                for (byte, advance) in advances.iter_mut().enumerate() {
                    *advance = font.char_advance(units.get(byte).copied().unwrap_or(byte as u16) as u32);
                }
                font.text_metrics().height
            }
            None => {
                for (byte, advance) in advances.iter_mut().enumerate() {
                    *advance = face.advance(byte as u8);
                }
                face.height
            }
        };
        let letters: i32 = (b'a'..=b'z').chain(b'A'..=b'Z').map(|b| advances[b as usize]).sum();
        let is_truetype = truetype.is_some();
        let bearings = truetype.as_ref().map_or((0, 0), |font| font.min_side_bearings());
        let font = truetype.or_else(|| {
            crate::win32::ttfont::Font::realize(
                &shared.ttfont,
                &crate::win32::gdi::mixed::fallback_logfont(face, &shared.gdi.font(handle)),
            )
        });
        Self { advances, height: height.max(1), average: (letters + 26) / 52, truetype: is_truetype, bearings, face, font, tabs: Vec::new() }
    }

    /// Where the pen goes after a byte (a tab's stop: `advance_at`).
    pub fn advance(&self, byte: u8) -> i32 {
        if byte == b'\t' {
            self.advances[b' ' as usize] * 8
        } else {
            self.advances[byte as usize]
        }
    }

    /// The width of ANSI text (tests; the control measures its UTF-16
    /// text, `units_width`).
    #[cfg(any(test, feature = "testing"))]
    pub fn width(&self, bytes: &[u8]) -> i32 {
        bytes.iter().map(|&b| self.advance(b)).sum()
    }

    /// Where the pen goes after UTF-16 unit `index` of `units`: a
    /// character of the code page as `advance` has it; one it lacks by the
    /// TrueType font (a surrogate pair's whole advance on its first half),
    /// a '?' in the bitmap face, which draws it so.
    pub fn unit_advance(&self, units: &[u16], index: usize) -> i32 {
        let unit = units[index];
        let byte = crate::win32::unicode::ansi_byte(unit);
        if byte != b'?' || unit == u16::from(b'?') {
            return self.advance(byte);
        }
        let Some(font) = &self.font else {
            return self.advance(b'?');
        };
        let high = |u: u16| (0xD800..0xDC00).contains(&u);
        let low = |u: u16| (0xDC00..0xE000).contains(&u);
        if low(unit) && index > 0 && high(units[index - 1]) {
            return 0;
        }
        let code = match units.get(index + 1) {
            Some(&next) if high(unit) && low(next) => {
                0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(next) - 0xDC00)
            }
            _ => u32::from(unit),
        };
        font.char_advance(code)
    }

    /// Whether a bitmap face lacks a UTF-16 unit (the code page has no
    /// byte for it) and the TrueType font standing in for it draws it.
    pub fn lacks(&self, unit: u16) -> bool {
        !self.truetype && self.font.is_some() && unit != u16::from(b'?') && crate::win32::unicode::ansi_byte(unit) == b'?'
    }

    /// The width of units `from..to` of `units`, `from` at a line's left.
    pub fn units_width(&self, units: &[u16], from: usize, to: usize) -> i32 {
        (from..to.min(units.len())).fold(0, |x, index| x + self.advance_at(units, index, x))
    }

    /// `unit_advance` of a character `x` from its line's left: a tab goes
    /// to its next stop.
    pub fn advance_at(&self, units: &[u16], index: usize, x: i32) -> i32 {
        if units[index] != u16::from(b'\t') {
            return self.unit_advance(units, index);
        }
        let every = |interval: i32| interval - x.rem_euclid(interval);
        match self.tabs.as_slice() {
            [] => every((self.average * 8).max(1)),
            [one] => every((*one).max(1)),
            stops => stops.iter().find(|stop| **stop > x).map_or_else(|| self.advances[b' ' as usize], |stop| stop - x),
        }
    }

    /// `units` (a line, or a piece of one between tabs) as Uniscribe
    /// places it: None in a bitmap face, for text the font has no glyph
    /// for, right-to-left text, a line of more than 4096 units, or when
    /// no shaper is registered.
    pub fn placed(&self, units: &[u16]) -> Option<Placed> {
        use crate::win32::ttfont::{Linked, LinkedGlyph};
        let font = self.font.as_ref().filter(|_| self.truetype && !units.is_empty() && units.len() <= 4096)?;
        let (mut glyphs, mut starts) = (Vec::with_capacity(units.len()), Vec::with_capacity(units.len()));
        for (start, code) in crate::win32::fontlink::code_points(units) {
            let glyph = font.glyph(code);
            if glyph == 0 || code < 0x20 {
                return None;
            }
            glyphs.push(LinkedGlyph { font: 0, glyph, visible: true });
            starts.push(start);
        }
        let linked = Linked { fonts: vec![font.clone()], glyphs, starts };
        let how = crate::win32::lpk::Shaping { force: true, control: crate::win32::gdi::MERGE_NEUTRAL_ITEMS, ..Default::default() };
        let line = crate::win32::lpk::shape_with(&linked, units, &how)?;
        if line.edges.len() != units.len() || line.levels.iter().any(|level| level % 2 == 1) {
            return None;
        }
        let mut firsts = line.owners.clone();
        firsts.sort_unstable();
        firsts.dedup();
        if firsts.first() != Some(&0) || firsts.iter().any(|&first| first >= units.len()) {
            return None;
        }
        let clusters = firsts
            .iter()
            .enumerate()
            .map(|(i, &first)| {
                let end = firsts.get(i + 1).copied().unwrap_or(units.len());
                (
                    first,
                    end,
                    line.edges[first].0,
                    line.edges[end - 1].1,
                    end - first > 1 && line.edges[first] != line.edges[first + 1],
                )
            })
            .collect();
        Some(Placed { width: line.width(), edges: line.edges, clusters })
    }
}

/// A line of an edit control as Uniscribe lays it out in a TrueType font
/// (#884).
pub struct Placed {
    /// Each code unit's leading and trailing edge from the line's left.
    edges: Vec<(i32, i32)>,
    /// The clusters, left to right: `(first, end, left, right, divided)`.
    clusters: Vec<(usize, usize, i32, i32, bool)>,
    /// The line's width.
    pub width: i32,
}

impl Placed {
    /// Where the caret before unit `index` is, from the line's left.
    pub fn x(&self, index: usize) -> i32 {
        match index {
            0 => self.edges.first().map_or(0, |edge| edge.0),
            _ => self.edges.get(index - 1).map_or(self.width, |edge| edge.1),
        }
    }

    /// Unit `index`'s leading edge: where its highlight starts.
    pub fn leading(&self, index: usize) -> i32 {
        self.edges.get(index).map_or(self.width, |edge| edge.0)
    }

    /// The caret place nearest `x` (from the line's left), as
    /// ScriptStringXtoCP has it.
    pub fn hit(&self, x: i32) -> usize {
        for &(first, end, left, right, divided) in &self.clusters {
            let (width, parts) = (i64::from(right - left), if divided { (end - first) as i64 } else { 1 });
            if width <= 0 || x >= right {
                continue;
            }
            let at = i64::from((x - left).max(0));
            let part = (at * parts / width).min(parts - 1);
            let trailing = if divided || end - first == 1 {
                (at * parts - part * width) * 2 >= width
            } else {
                at * 2 > width
            };
            return match (divided, trailing) {
                (true, _) => first + part as usize + usize::from(trailing),
                (false, false) => first,
                (false, true) => end,
            };
        }
        self.edges.len()
    }
}

/// What a font is measured by: the LOGFONT its handle names and the fonts
/// the program added.
pub type EditFontKey = (crate::win32::gdi::LogFont, (u32, usize));

/// The fonts edit controls measured (#1117).
#[derive(Default)]
pub struct EditFonts {
    fonts: core::cell::RefCell<Vec<(EditFontKey, EditFont)>>,
    /// How many fonts were measured (what the tests count).
    measured: core::cell::Cell<u32>,
}

/// How many measured fonts are kept.
const EDIT_FONTS_KEPT: usize = 16;

impl EditFonts {
    pub fn get(&self, key: &EditFontKey) -> Option<EditFont> {
        self.fonts.borrow().iter().find(|(k, _)| k == key).map(|(_, font)| font.clone())
    }

    pub fn keep(&self, key: EditFontKey, font: EditFont) {
        self.measured.set(self.measured.get() + 1);
        let mut fonts = self.fonts.borrow_mut();
        fonts.retain(|(k, _)| k.1 == key.1);
        if fonts.len() >= EDIT_FONTS_KEPT {
            fonts.remove(0);
        }
        fonts.push((key, font));
    }

    /// How many fonts were measured so far.
    #[cfg(any(test, feature = "testing"))]
    pub fn measured(&self) -> u32 {
        self.measured.get()
    }
}

impl core::fmt::Debug for EditFonts {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("EditFonts")
            .field("kept", &self.fonts.borrow().len())
            .field("measured", &self.measured.get())
            .finish()
    }
}
