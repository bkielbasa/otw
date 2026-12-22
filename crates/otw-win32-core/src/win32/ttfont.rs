//! GDI's TrueType side: what a font selected into a DC is as a TrueType
//! font, for the functions that describe and draw TrueType glyphs —
//! GetFontData (the font's tables), GetGlyphOutline (metrics, bitmaps
//! and outlines of a glyph, through a matrix), GetCharWidthI,
//! GetCharABCWidthsI and GetCharABCWidthsFloat, GetOutlineTextMetrics,
//! GetKerningPairs, GetGlyphIndices, text extents by glyph index, and
//! ExtTextOut with ETO_GLYPH_INDEX (glyphs drawn smoothed, through the
//! world transform) — and the fonts a program adds itself
//! (AddFontResourceEx, AddFontMemResourceEx), which CreateFont then
//! finds and font enumeration lists.
//!
//! A LOGFONT selects a face of the fonts folder (`fonts`) or of the
//! program's own fonts by its family name (Windows' names stand for the
//! fonts OTW has, as for DirectWrite), weight and italic, else a face by
//! its pitch and family. Its size follows Windows: a negative height is
//! the em, a positive one the cell (the OS/2 Windows ascent and
//! descent); metrics are the font's design units scaled to it and
//! rounded, and advances come from the `hdmx` table where the font has
//! one for the size, else from the font's instructions (`tthint`). An
//! upright glyph is drawn from the outline those instructions fit to the
//! pixel grid, as Windows' rasteriser draws it: its ink lies where
//! Windows' does, inside the advance (#904); without smoothing
//! (NONANTIALIASED_QUALITY, GGO_BITMAP) by Windows' black-and-white scan
//! conversion (`ttscan`).
//!
//! Text by character in a font that is no raster font
//! (`names_truetype`: a family OTW has, a Windows name one stands for,
//! no name or a name no font has, which Windows maps by pitch and family)
//! is TrueType everywhere in GDI, so that what one function
//! measures is what another draws: TextOut, ExtTextOut, DrawText and
//! TabbedTextOut draw it with the face (smoothed, through the world
//! transform), and GetTextMetrics (otmTextMetrics), the text extents,
//! GetCharWidth(32) and GetCharABCWidths measure it there. A face without
//! the bold a LOGFONT asks for is emboldened (a pixel wider, as Windows
//! simulates it), and a font's VDMX table gives the em and cell of a
//! size. Raster fonts (System, MS Sans Serif and the rest, the stock
//! fonts') and MS Shell Dlg (DEFAULT_GUI_FONT's, `BITMAP_STAND_INS`)
//! keep OTW's bitmap face (`gfx`); wide text with characters it
//! lacks keeps it for the others and takes those one by one from
//! TrueType fonts (`gdi::mixed`), in ExtTextOutW, TextOutW, DrawTextW
//! and the extents alike. Text by character takes the characters the
//! face lacks from its linked fonts (`fontlink`, as Windows'
//! SystemLink); text by glyph index and
//! GetGlyphIndices stay with the face's own glyphs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Arc;

use crate::win32::{
    fonts::{self, Face, FaceData},
    gdi::{self, DcAttrs, LogFont, IDENTITY},
    fontlink, gdipath, lpk, unicode, ApiContext, ApiOutcome, GuestMemory,
};

pub const GDI_ERROR: u32 = u32::MAX;
pub const ETO_OPAQUE: u32 = 2;
pub const ETO_CLIPPED: u32 = 4;
pub const ETO_GLYPH_INDEX: u32 = 0x10;
pub const ETO_PDY: u32 = 0x2000;

const GASP_DOGRAY: u16 = 2;

const GGO_METRICS: u32 = 0;
const GGO_BITMAP: u32 = 1;
const GGO_NATIVE: u32 = 2;
const GGO_BEZIER: u32 = 3;
const GGO_GRAY2_BITMAP: u32 = 4;
const GGO_GRAY4_BITMAP: u32 = 5;
const GGO_GRAY8_BITMAP: u32 = 6;
const GGO_GLYPH_INDEX: u32 = 0x80;
const GGO_UNHINTED: u32 = 0x100;

const TT_POLYGON_TYPE: u32 = 24;
const TT_PRIM_LINE: u16 = 1;
const TT_PRIM_QSPLINE: u16 = 2;
const TT_PRIM_CSPLINE: u16 = 3;

/// FR_NOT_ENUM: an added font that enumeration does not list.
const FR_NOT_ENUM: u32 = 0x20;

/// The slant of a simulated italic (x per y).
const OBLIQUE: f32 = 0.25;

/// The fonts a program added.
#[derive(Clone, Default)]
pub struct State {
    private: Vec<Private>,
    next: u32,
}

impl State {
    /// Add faces as AddFontResourceEx does (a file's, by its name).
    pub fn add_file_faces(&mut self, name: &str, enumerable: bool, faces: Vec<(Face, Arc<FaceData>)>) {
        self.private.push(Private { handle: 0, name: Some(name.to_string()), enumerable, faces });
    }
}

impl core::fmt::Debug for State {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ttfont::State").field("private", &self.private.len()).finish()
    }
}

#[derive(Clone)]
struct Private {
    /// AddFontMemResourceEx's handle (0 for a file).
    handle: u32,
    /// AddFontResourceEx's file name, as given.
    name: Option<String>,
    enumerable: bool,
    faces: Vec<(Face, Arc<FaceData>)>,
}

/// The faces of a font file's bytes (each face of a collection, and each
/// named instance of a variable font, #392).
pub fn parse_faces(bytes: Vec<u8>) -> Vec<(Face, Arc<FaceData>)> {
    let data = Arc::new(bytes);
    let be32 = |at: usize| data.get(at..at + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])) as usize;
    let offsets: Vec<usize> = if data.starts_with(b"ttcf") { (0..be32(8).min(64)).map(|i| be32(12 + i * 4)).collect() } else { vec![0] };
    offsets
        .into_iter()
        .enumerate()
        .flat_map(|(index, offset)| {
            let data = data.clone();
            fonts::describe_all(&data, usize::MAX, offset, index as u32).into_iter().map(move |face| {
                let parsed = Arc::new(FaceData::parse(data.clone(), index as u32).at(&face.instance));
                (face, parsed)
            })
        })
        .collect()
}

// ── Selecting a font ─────────────────────────────────────────────────────

/// A font realised: the face a LOGFONT selects, at its size.
#[derive(Clone)]
pub struct Font {
    pub face: Face,
    pub data: Arc<FaceData>,
    /// The em, in logical units: a whole number, but for a cell height
    /// (a positive LOGFONT height) in a font that allows fractions of a
    /// pixel per em (`head` flag 3 clear: Selawik).
    pub ppem: f32,
    /// Logical units per font unit as 16.16, as Windows keeps the size:
    /// what TEXTMETRIC's values are scaled by. For a cell height it is
    /// that height over the font's cell, and the em (rounded from it)
    /// may be a little more or less than that.
    pub metric: i32,
    /// CLEARTYPE_NATURAL_QUALITY: advances are the design widths scaled,
    /// not the ones the font's instructions give.
    pub natural: bool,
    /// Horizontal stretch (a LOGFONT width).
    pub x_scale: f32,
    /// A LOGFONT width's own 16.16 scale along the page, device pixels
    /// per font unit: the width on the device (unrounded) over the
    /// design's average width (OS/2 xAvgCharWidth); 0 without a width.
    /// TEXTMETRIC's greatest width is the design box's at it, not at the
    /// em's scale stretched (#1283).
    pub width_metric: i32,
    /// Italic asked of a face without it: slanted.
    pub oblique: bool,
    /// The escapement, counterclockwise, in radians.
    pub angle: f32,
    pub antialias: bool,
    /// CLEARTYPE_QUALITY: its OPAQUE background a pixel wider at each
    /// end, as Windows' ClearType text (#1360).
    pub cleartype: bool,
    pub underline: bool,
    pub strike: bool,
    pub charset: u8,
    /// Bold asked of a face without it: drawn emboldened, each glyph a
    /// pixel wider (as Windows simulates it).
    pub bold: bool,
    /// The cell from the font's VDMX table for this size, as Windows
    /// takes it: ascent and descent in pixels.
    pub vdmx: Option<(i32, i32)>,
    /// The whole em of a cell height that a font with a VDMX table has no
    /// record for (`cell_em`): TEXTMETRIC's internal leading is what the
    /// cell has over it, not over the scale's em.
    pub fitted_em: Option<i32>,
    /// Device pixels a logical unit is along the page and up it, where
    /// the DC scales without turning (`on_dc`): the font is then made on
    /// the device at the LOGFONT's size there (`ppem`, `metric`, the
    /// widths and outlines are the device's) and what it answers in
    /// logical units is scaled back. 1.0 both in MM_TEXT.
    pub across: f32,
    pub up: f32,
    /// Stretched on the device as a logical unit is, not square
    /// (`realize_scaled_in`, `device_stretched`): `x_scale` is the
    /// stretch, and the advances are the design's at the 16.16 scale.
    pub stretched: bool,
    /// Turned or sheared on the device (`turned`, #1374): made there
    /// stretched, its cell and advances its own.
    pub turn: Turn,
    /// Windows' own widths and cell where it stands in for Segoe UI,
    /// Tahoma or Arial (`measured`, #1377).
    pub measured: Option<measured::Measured>,
}

/// Fonts that are TrueType on Windows but that OTW keeps on its bitmap
/// faces: MS Shell Dlg (DEFAULT_GUI_FONT's), Microsoft Sans Serif on
/// Windows, whose stand-in here (Tahoma) has other advances: toolbar
/// buttons in DEFAULT_GUI_FONT measured on Windows are as wide as the
/// bitmap face makes them and 2 to 3 pixels off in Tahoma
/// (`toolbar_size_tests`).
const BITMAP_STAND_INS: [&str; 1] = ["MS Shell Dlg"];

/// Whether GDI draws a LOGFONT as TrueType: every font but Windows' raster
/// fonts (`gdi::RASTER_FACES`: System, MS Sans Serif, Courier and the
/// rest, the stock fonts' faces, at the charsets Windows gives them at,
/// `LogFont::raster`; elsewhere a name no font has, #1394) and
/// `BITMAP_STAND_INS`, which keep OTW's
/// bitmap faces. As on Windows (measured:
/// scripts/windows-oracle/hfont1181.c, hfont1252.c, #1252) no name and a
/// name no font has are a TrueType font chosen by charset, pitch and
/// family (`mapped_family`; Arial by default), and the vector fonts
/// (Modern, Roman, Script) scale as TrueType fonts do; OTW draws them
/// with the TrueType face `Font::realize` finds. Text in such a font is
/// measured and drawn with that face everywhere in GDI. A name no font
/// has is so only where the fonts have the family it maps to or Arial's
/// stand-in (not in a fonts folder without them).
///
/// OTW's own text in a bitmap face (`FaceLine`, `gdi::mixed`) never
/// selects a LOGFONT by name: it draws with the `gfx::FontFace` itself.
pub fn names_truetype(db: &fonts::FontDb, state: &State, lf: &LogFont) -> bool {
    let name = unicode::ansi_to_string(&lf.face);
    if lf.raster() || BITMAP_STAND_INS.iter().any(|n| n.eq_ignore_ascii_case(name.trim())) {
        return false;
    }
    let mapped = vector_font(lf).map_or(mapped_family(lf.pitch, lf.charset), |(_, family)| family);
    known(db, state, &name) || [mapped, "Arial"].iter().any(|family| db.family_index(family).is_some())
}

/// Whether `name` is a font of `db`'s or the program's own by its family
/// or full name, or a Windows name one stands for.
fn known(db: &fonts::FontDb, state: &State, name: &str) -> bool {
    let name = fonts::substitute(name.trim());
    let named = |text: &str| !name.is_empty() && text.eq_ignore_ascii_case(name);
    state.private.iter().flat_map(|p| p.faces.iter()).any(|(f, _)| named(&f.win_family) || named(&f.family) || named(&f.full_name))
        || db.faces.iter().any(|f| named(&f.win_family) || named(&f.full_name))
        || (!name.is_empty() && db.family_index(name).is_some())
}

/// Windows' vector fonts and the TrueType family OTW draws each with.
/// They are themselves only at DEFAULT_CHARSET and OEM_CHARSET; at any
/// other charset (and under OUT_TT_ONLY_PRECIS, #1415) Windows maps them
/// as a name no font has (measured: windows-oracle/hfont1252.c, #1252).
const VECTOR_FONTS: [(&str, &str); 3] = [("Modern", "Arial"), ("Roman", "Times New Roman"), ("Script", "Arial")];

/// The vector font a LOGFONT is, with the family OTW draws it with.
fn vector_font(lf: &LogFont) -> Option<(&'static str, &'static str)> {
    let name = unicode::ansi_to_string(&lf.face);
    VECTOR_FONTS.into_iter().find(|(vector, _)| vector.eq_ignore_ascii_case(name.trim())).filter(|_| matches!(lf.charset, 1 | 255) && !lf.tt_only())
}

/// The font Windows' mapper gives a LOGFONT with no name or a name no
/// font has (measured: scripts/windows-oracle/hfont1252.c, #1252, on
/// Windows Server 2025): by its charset, then its pitch and family.
/// Fixed pitch, and FF_MODERN with no pitch, are a fixed-pitch font
/// (FF_MODERN with variable pitch too, but at ANSI and DEFAULT_CHARSET);
/// FF_ROMAN a serif one; anything else Arial's kind. SYMBOL_CHARSET is
/// Wingdings (Symbol for FF_ROMAN, Webdings for fixed pitch with no
/// family or FF_ROMAN); the Japanese, Korean and Chinese charsets their
/// fonts (PMingLiU for FF_ROMAN, NSimSun for it with fixed pitch). Not
/// followed: FF_SCRIPT and FF_DECORATIVE outside ANSI and DEFAULT_CHARSET
/// (fonts OTW has no stand-in for), JOHAB_CHARSET and THAI_CHARSET
/// (another font on Server 2022 than on 2025): they get the Latin font.
pub fn mapped_family(pitch: u8, charset: u8) -> &'static str {
    let family = pitch & 0xF0;
    let fixed = pitch & 3 == 1;
    let roman = family == 0x10;
    let modern = family == 0x30 && pitch & 3 == 0;
    let cjk = |proportional, mono| match (roman, fixed || modern) {
        (true, true) => "NSimSun",
        (true, false) => "PMingLiU",
        (false, true) => mono,
        (false, false) => proportional,
    };
    match charset {
        2 if roman && !fixed => "Symbol",
        2 if fixed && (family == 0 || roman) => "Webdings",
        2 => "Wingdings",
        128 => cjk("MS PGothic", "MS Gothic"),
        129 => cjk("Gulim", "GulimChe"),
        134 => cjk("SimSun", "NSimSun"),
        136 => cjk("PMingLiU", "MingLiU"),
        _ if fixed || modern || (family == 0x30 && !matches!(charset, 0 | 1)) => "Courier New",
        _ if roman => "Times New Roman",
        _ => "Arial",
    }
}

/// The face GetTextFace answers for a TrueType LOGFONT (`names_truetype`)
/// where it is not the LOGFONT's own name: the font Windows maps no name,
/// a name no font has and a vector font at another charset to
/// (`mapped_family`).
pub fn mapped_face(db: &fonts::FontDb, state: &State, lf: &LogFont) -> Option<&'static str> {
    if lf.raster() || vector_font(lf).is_some() {
        return None;
    }
    let name = unicode::ansi_to_string(&lf.face);
    let vector = VECTOR_FONTS.iter().any(|(v, _)| v.eq_ignore_ascii_case(name.trim()));
    if lf.raster_name() {
        return Some(lf.raster_elsewhere());
    }
    (vector || !known(db, state, &name)).then(|| mapped_family(lf.pitch, lf.charset))
}

/// The name a LOGFONT's face is looked for by: a vector font's TrueType
/// family; for a raster font's name at a charset Windows does not give
/// it at (`LogFont::raster`) the font Windows maps it to
/// (`LogFont::raster_elsewhere`, #1394); else its own.
fn looked_up_name<'a>(lf: &LogFont, name: &'a str) -> &'a str {
    match vector_font(lf) {
        Some((_, family)) => family,
        None if lf.raster_name() && !lf.raster() => lf.raster_elsewhere(),
        None => name.trim(),
    }
}

/// The face a LOGFONT's name, weight, italic, pitch and charset select
/// among `db`'s and the program's own fonts.
fn find_in(db: &fonts::FontDb, state: &State, name: &str, weight: i32, italic: bool, pitch: u8, charset: u8) -> Option<(Face, Arc<FaceData>)> {
    let cost = |f: &Face| {
        let style = i32::from((f.style != 0) != italic);
        style * 100_000 + (f.stretch as i32 - 5).abs() * 1000 + (f.weight as i32 - weight).abs()
    };
    // Names Windows maps to other fonts (FontSubstitutes, and the raster
    // fonts it has no TrueType form of here).
    let name = fonts::substitute(name);
    let named = |text: &str| !name.is_empty() && text.eq_ignore_ascii_case(name);
    if let Some((face, data)) = state
        .private
        .iter()
        .flat_map(|p| p.faces.iter())
        .filter(|(f, _)| named(&f.win_family) || named(&f.family) || named(&f.full_name))
        .min_by_key(|(f, _)| cost(f))
    {
        return Some((face.clone(), data.clone()));
    }
    let mut faces: Vec<usize> = (0..db.faces.len()).filter(|&i| named(&db.faces[i].win_family)).collect();
    if faces.is_empty() {
        faces = (0..db.faces.len()).filter(|&i| named(&db.faces[i].full_name)).collect();
    }
    if faces.is_empty() && !name.is_empty() {
        faces = db.family_index(name).map(|f| db.families[f].faces.clone()).unwrap_or_default();
    }
    if faces.is_empty() {
        // The font Windows' mapper gives a name no font has, by charset,
        // pitch and family (`mapped_family`).
        faces = [mapped_family(pitch, charset), "Arial"]
            .iter()
            .find_map(|name| db.family_index(name))
            .or(if db.families.is_empty() { None } else { Some(0) })
            .map(|f| db.families[f].faces.clone())
            .unwrap_or_default();
    }
    let best = faces.into_iter().min_by_key(|&i| cost(&db.faces[i]))?;
    Some((db.faces[best].clone(), db.face_data(best)))
}

fn be16(bytes: &[u8], at: usize) -> u16 {
    bytes.get(at..at + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]))
}

fn be32(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

impl Font {
    pub fn realize(state: &State, lf: &LogFont) -> Option<Font> {
        Self::realize_in(fonts::db(), state, lf)
    }

    /// The font a LOGFONT selects among `db`'s.
    pub fn realize_in(db: &fonts::FontDb, state: &State, lf: &LogFont) -> Option<Font> {
        Self::realize_scaled_in(db, state, lf, (1.0, 1.0), false)
    }

    /// The font a LOGFONT (as a DC has it, `gdi::LogFont::on_dc`) selects
    /// on a DC where a logical unit is `scale` device pixels along the
    /// page and up it, without turning. Windows makes it on the device
    /// (measured: scripts/windows-oracle/hfont1228.c and hfont1254.c,
    /// #1254): an em height is the em times the length up the page,
    /// rounded to a whole pixel; a cell height is that cell, unrounded,
    /// as the 16.16 scale it makes (lfHeight 16 where a logical unit is
    /// two thirds of a pixel is DejaVu Sans' cell of 10.67, 10 pixels
    /// high); a width is the width along the page, rounded. The font is
    /// square on the device, so where x and y scale apart its logical
    /// widths are not its heights' shape (DejaVu Sans of 16 where a
    /// logical unit is 2 by 3 pixels: the 48 pixel em, its average width
    /// 12 logical units). `stretched` (GM_ADVANCED, `device_stretched`):
    /// not square but stretched as a logical unit is, the em up the page
    /// and the stretch along it as a LOGFONT width makes it (`x_scale`),
    /// so its advances are the design's at the em along the page, rounded
    /// on the device, its glyphs the design's stretched (hfont1254.c
    /// round 1281, #1281: DejaVu Sans of 16 under a world transform of 1
    /// by 3 is the 48 pixel em a third as wide, "Hello, World" 97 long
    /// where the 16 pixel em fitted to the grid has 94).
    pub fn realize_scaled_in(db: &fonts::FontDb, state: &State, lf: &LogFont, scale: (f64, f64), stretched: bool) -> Option<Font> {
        let (across, up) = scale;
        let scaled = across != 1.0 || up != 1.0;
        let name = unicode::ansi_to_string(&lf.face);
        let weight = if lf.weight <= 0 { 400 } else { lf.weight };
        let looked_up = looked_up_name(lf, &name);
        let (face, data) = find_in(db, state, looked_up, weight, lf.italic, lf.pitch, lf.charset)?;
        let mut font = Font {
            face,
            data,
            ppem: 1.0,
            metric: 0,
            natural: lf.quality == 6,
            x_scale: 1.0,
            width_metric: 0,
            oblique: false,
            angle: (lf.escapement as f32 / 10.0).to_radians(),
            antialias: lf.quality != 3,
            cleartype: lf.quality == 5,
            underline: lf.underline,
            strike: lf.strike,
            charset: lf.charset,
            bold: false,
            vdmx: None,
            fitted_em: None,
            across: across as f32,
            up: up as f32,
            stretched: false,
            turn: Turn::Upright,
            measured: None,
        };
        font.oblique = lf.italic && font.face.style == 0;
        font.bold = weight > 550 && font.face.weight <= 550;
        let upem = font.upem();
        let (ascent, descent) = font.win_metrics();
        // As Windows (measured: scripts/windows-oracle/hfont1181.c, #1181):
        // no height is an em of 16 pixels (12 points at 96 dpi) in every
        // TrueType font, what lfHeight -16 selects; not a cell of 16.
        let height = if lf.height == 0 { -DEFAULT_EM } else { lf.height };
        // As Windows (measured: scripts/windows-oracle/fontadv.c, #888): a
        // cell height is a scale, 16.16, of that height over the font's
        // cell; the em is the font's units per em at that scale, rounded
        // to a whole number when the font asks for whole sizes (`head`
        // flag 3; a font with instructions does). TEXTMETRIC keeps the
        // scale, so its height is the cell asked for even where the
        // whole em is a little larger or smaller.
        let fixed = |numerator: f32, denominator: f32| (numerator as f64 * 65536.0 / (denominator as f64).max(1.0) + 0.5) as i32;
        // On a scaled DC: the height in device pixels, whole (what the
        // VDMX table is looked up with), and the cell asked for there.
        let pixels = |v: i32, by: f64| if by == 1.0 || v == 0 { v } else { crate::win32::gdi::half_up(f64::from(v.unsigned_abs()) * by).clamp(1, i32::MAX / 2) * v.signum() };
        let cell = f64::from(height) * up;
        let height = pixels(height, up);
        if height > 0 {
            font.metric = if scaled { (cell * 65536.0 / f64::from(ascent + descent).max(1.0) + 0.5) as i32 } else { fixed(height as f32, ascent + descent) };
            let em = upem * font.metric as f32 / 65536.0;
            let whole = font.table_u16(b"head", 16) & 8 != 0 || font.data.table(b"fpgm").is_some();
            font.ppem = if whole { em.round() } else { em }.clamp(1.0, 16384.0);
        } else {
            font.ppem = (-(height as f32)).clamp(1.0, 16384.0);
            font.metric = fixed(font.ppem, upem);
            if scaled {
                // The em on the device unrounded, as the 16.16 scale the
                // cell is measured at (lfHeight -7 where a logical unit is
                // half a pixel: DejaVu Sans' em of 3.5, its cell 3 and 1,
                // 8 logical units high; rounded to 4 it would be 10), its
                // glyphs at the whole em nearest it, halves up.
                font.metric = (-cell * 65536.0 / f64::from(upem).max(1.0) + 0.5) as i32;
                // (A font that allows fractions of a pixel per em keeps
                // it: Selawik's "Hello, World" at -7 where a logical
                // unit is half a pixel is 38 units long, at the em of
                // 3.5, not 42 at 4.)
                let whole = font.table_u16(b"head", 16) & 8 != 0 || font.data.table(b"fpgm").is_some();
                if !whole {
                    font.ppem = (-cell as f32).clamp(1.0, 16384.0);
                }
            }
        }
        // Where the font has a VDMX record for the size, Windows takes its
        // em and cell from there.
        // A stand-in for Segoe UI, Courier New or Times New Roman has theirs (#1083, #1432).
        let records = measured::cell_records(db, state, lf, &font.face);
        let record = if let Some(r) = &records { vdmx_pick(r.iter().copied(), height) } else { font.vdmx_record(height) };
        if let Some((ppem, high, low)) = record {
            font.ppem = ppem as f32;
            font.metric = fixed(font.ppem, upem);
            font.vdmx = Some((high, -low));
        } else if height > 0 && (records.is_some() || font.vdmx_group().is_some()) {
            // A cell the table has no record for: the cell is the design
            // one at the height's scale, the em the one that fits it (#1432: under a first record's).
            let em = cell_em(height, upem as i64, (ascent + descent) as i64).min(measured::under_first(records.as_deref(), height));
            font.ppem = em as f32;
            font.fitted_em = Some(em);
        }
        font.measured = measured::for_logfont(db, state, lf, &font);
        if let Some(m) = font.measured.as_ref().filter(|_| height < 0) {
            font.vdmx = Some(m.cell());
        }
        // An em under a pixel and a half is the 2 pixel em (#1282).
        let grown = font.at_least_two_pixels(cell);
        // (On a scaled DC the width along the page in device pixels,
        // unrounded: lfWidth 10 where a logical unit is two thirds of a
        // pixel is 6.67, an average width of 10 logical units.)
        if !font.set_width(f64::from(lf.width.unsigned_abs()) * across, grown) && stretched {
            font.x_scale = (across / up) as f32;
            font.stretched = true;
        }
        Some(font)
    }

    pub fn upem(&self) -> f32 {
        self.data.units_per_em as f32
    }

    fn scale(&self) -> f32 {
        self.ppem / self.upem()
    }

    /// A vertical measure in font units, in logical units.
    fn sy(&self, value: f32) -> i32 {
        (value * self.logical_scale() / self.up).round() as i32
    }

    fn sx(&self, value: f32) -> i32 {
        (value * self.logical_scale() * self.x_scale / self.across).round() as i32
    }

    /// Device pixels per font unit that the logical measures (`sx`, `sy`:
    /// OUTLINETEXTMETRIC's) are scaled by: on a scaled DC the 16.16 scale
    /// of the em asked for there, unrounded, as TEXTMETRIC's
    /// (`realize_scaled_in`); else the em's.
    fn logical_scale(&self) -> f32 {
        if self.scaled() {
            (f64::from(self.metric) / 65536.0) as f32
        } else {
            self.scale()
        }
    }

    /// Whether the font is made on the device of a scaled DC
    /// (`realize_scaled_in`): its sizes are the device's.
    pub fn scaled(&self) -> bool {
        self.across != 1.0 || self.up != 1.0
    }

    /// Device pixels along the page in logical units, halves up, as
    /// Windows scales a font's widths back (`gdi::half_up`).
    pub fn logical_x(&self, pixels: f32) -> i32 {
        if self.across == 1.0 {
            return pixels.round() as i32;
        }
        crate::win32::gdi::half_up(f64::from(pixels) / f64::from(self.across))
    }

    /// Device pixels up the page in logical units, halves up.
    pub fn logical_y(&self, pixels: f32) -> i32 {
        if self.up == 1.0 {
            return pixels.round() as i32;
        }
        crate::win32::gdi::half_up(f64::from(pixels) / f64::from(self.up))
    }

    /// A measure in font units at the size TEXTMETRIC is scaled by
    /// (`metric`), rounded.
    fn metric_units(&self, value: f32) -> i32 {
        ((value as i64 * self.metric as i64 + 0x8000) >> 16) as i32
    }

    /// The same for a width, stretched as the font is.
    fn metric_width(&self, value: f32) -> i32 {
        if self.x_scale == 1.0 {
            self.metric_units(value)
        } else {
            (value * self.metric as f32 / 65536.0 * self.x_scale).round() as i32
        }
    }

    fn table_u16(&self, tag: &[u8; 4], at: usize) -> u16 {
        self.data.table(tag).map_or(0, |t| be16(t, at))
    }

    fn os2(&self, at: usize) -> u16 {
        self.table_u16(b"OS/2", at)
    }

    fn has_os2(&self) -> bool {
        self.data.table(b"OS/2").is_some()
    }

    /// The OS/2 Windows ascent and descent (else the hhea ones).
    fn win_metrics(&self) -> (f32, f32) {
        let (ascent, descent) = (self.os2(74) as f32, self.os2(76) as f32);
        if self.has_os2() && ascent + descent > 0.0 {
            (ascent, descent)
        } else {
            (self.table_u16(b"hhea", 4) as i16 as f32, -(self.table_u16(b"hhea", 6) as i16 as f32))
        }
    }

    /// Font units (x right, y up) to logical units (y up): the size, the
    /// stretch, the slant and (`rotate`) the escapement, as (xx, yx, xy,
    /// yy). On a scaled DC the device font's size in logical units.
    pub fn matrix(&self, rotate: bool) -> [f32; 4] {
        self.matrix_by(rotate, self.across, self.up)
    }

    /// `matrix` to device pixels: the font at its size on the device.
    pub fn device_matrix(&self, rotate: bool) -> [f32; 4] {
        self.matrix_by(rotate, 1.0, 1.0)
    }

    fn matrix_by(&self, rotate: bool, across: f32, up: f32) -> [f32; 4] {
        let s = self.scale();
        let m = [s * self.x_scale / across, 0.0, if self.oblique { OBLIQUE * s / across } else { 0.0 }, s / up];
        if rotate && self.angle != 0.0 {
            let (sin, cos) = self.angle.sin_cos();
            mul([cos, sin, -sin, cos], m)
        } else {
            m
        }
    }

    /// The glyph's advance in whole logical units, as GDI gives it (a
    /// simulated bold one a unit wider): the `hdmx` table's for the size,
    /// else the one the font's instructions leave (`tthint`: a hinted
    /// font's `T` at 16 pixels may be 9 where its design width scaled is
    /// 9.77), else the design width scaled and rounded — as for a font
    /// without instructions and a stretched one (#888).
    /// CLEARTYPE_NATURAL_QUALITY has widths of its own
    /// (`FaceData::natural_advance`, #903). On a scaled DC the device
    /// font's advance scaled back, halves up (GetCharWidth32, #1254).
    pub fn advance(&self, glyph: u16) -> i32 {
        let pixels = self.device_advance(glyph);
        if self.turn == Turn::Any {
            return self.logical_advances(&[self.device_sixteenths(glyph)])[0];
        }
        if self.across == 1.0 {
            return pixels;
        }
        self.logical_x(pixels as f32)
    }

    /// The glyph's advance in logical units, unrounded: where the device
    /// font places the next glyph (on a scaled DC its whole pixels
    /// there).
    pub fn advance_exact(&self, glyph: u16) -> f32 {
        self.device_sixteenths(glyph) as f32 / 16.0 / self.across
    }

    /// Advances in sixteenths of a device pixel (`device_sixteenths`) as
    /// logical ones whose sums are the device sums scaled back, halves up:
    /// GetTextExtentPoint32 scales a line's width back as a whole (DejaVu
    /// Sans of 16 where two device pixels are a logical unit: "Hello,
    /// World" 98, the 32 pixel em's 196 halved; hfont1228.c, #1254).
    pub fn logical_advances(&self, sixteenths: &[i32]) -> Vec<i32> {
        if self.across == 1.0 && self.turn != Turn::Any {
            return sixteenths.iter().map(|s| s / 16).collect();
        }
        let (mut sum, mut before) = (0i64, 0);
        sixteenths
            .iter()
            .map(|&p| {
                sum += i64::from(p);
                let at = crate::win32::gdi::half_up(sum as f64 / 16.0 / f64::from(self.across));
                let step = at - before;
                before = at;
                step
            })
            .collect()
    }

    /// The glyph's advance on the device, in whole pixels.
    pub fn device_advance(&self, glyph: u16) -> i32 {
        let bold = i32::from(self.bold);
        // (Flipped, `device_flip`, a font is stretched with no stretch:
        // never fitted.)
        if self.x_scale == 1.0 && !self.stretched {
            if let Some(width) = self.measured.as_ref().filter(|_| self.turn == Turn::Upright).and_then(|m| m.advance(glyph)) {
                return width;
            }
            if self.natural {
                // At a whole number of pixels per em, also where the
                // other qualities measure a font at a fraction of one
                // (Selawik's cell heights).
                return self.data.natural_advance((self.ppem + 0.5).floor(), glyph) + bold;
            }
            if !self.oblique {
                if let Some(width) = self.hdmx(glyph) {
                    return width + bold;
                }
            }
            if self.ppem == self.ppem.round() {
                if let Some(width) = self.data.hinted_advance(self.ppem as i32, glyph) {
                    return width + bold;
                }
            }
        }
        // (Stretched on the device, at the em asked for there unrounded:
        // DejaVu Sans of a cell of 16 under a world transform of 2 by 1 is
        // the em of 13.74 twice as wide, "Hello, World" 85 long, where the
        // whole em of 14 would make it 86; #1281.)
        let scale = if self.stretched { (f64::from(self.metric) / 65536.0) as f32 } else { self.scale() };
        (self.data.horizontal(glyph).0 as f32 * scale * self.x_scale).round() as i32 + bold
    }

    /// The glyph as the font's instructions fit it to the pixel grid at
    /// this size: the outline Windows draws for an upright, unstretched
    /// font (None: the font has no instructions, turns them off at this
    /// size, is slanted, stretched or turned here, or measures as
    /// CLEARTYPE_NATURAL_QUALITY). The missing glyph a font leaves empty
    /// is OTW's box (`outline_or_box`), not this. `gray`: the outline
    /// fitted for standard smoothing, which Windows draws smoothed text
    /// from (`tthint::Size::new`); GetGlyphOutline(GGO_NATIVE) and the
    /// black-and-white bitmap are of the other.
    pub fn fitted_as(&self, glyph: u16, gray: bool) -> Option<Arc<crate::win32::tthint::Outline>> {
        if self.x_scale != 1.0 || self.stretched || self.oblique || self.natural || self.angle != 0.0 || self.ppem != self.ppem.round() {
            return None;
        }
        // (Every size is fitted, smoothed or not, whatever the `gasp`
        // table says of grid-fitting: DejaVu Sans at 8 pixels has
        // Windows' boxes so, as the widths are the fitted ones, #888.)
        self.data.hinted_outline(self.ppem as i32, glyph, if gray { crate::win32::tthint::Mode::Gray } else { crate::win32::tthint::Mode::BlackAndWhite }).filter(|outline| glyph != 0 || !outline.points.is_empty())
    }

    /// An upright, unstretched glyph the font's instructions do not fit (a
    /// font without them: Selawik) in 64ths of a pixel, as Windows'
    /// rasteriser scales it: at the em rounded to a whole pixel even where
    /// the cell height asked for makes it a fraction (Selawik at a cell of
    /// 16 is 12.03 pixels per em for its widths, 12 for its outline), each
    /// point to the nearest 64th, halves up, a composite's component by
    /// component (`FaceData::outline_in_64ths`; #966,
    /// scripts/windows-oracle/selawik966.py). None: drawn through the
    /// font's matrix instead.
    pub fn whole_em_outline(&self, glyph: u16) -> Option<Vec<Vec<(i32, i32, bool)>>> {
        if self.x_scale != 1.0 || self.stretched || self.oblique || self.natural {
            return None;
        }
        let contours = self.data.outline_in_64ths(glyph, (self.ppem + 0.5).floor() as i32);
        if contours.is_empty() {
            return None;
        }
        Some(contours.into_iter().map(|c| c.into_iter().map(|(x, y, on)| (x as i32, y as i32, on)).collect()).collect())
    }

    /// `fitted_as` for how this font draws: smoothed or not.
    pub fn fitted(&self, glyph: u16) -> Option<Arc<crate::win32::tthint::Outline>> {
        self.fitted_as(glyph, self.parts() > 1)
    }

    /// The font's `gasp` table for this size: the behaviour of the first
    /// range that reaches it (GASP_DOGRAY for a font without the table).
    pub fn gasp(&self) -> u16 {
        let Some(table) = self.data.table(b"gasp") else { return GASP_DOGRAY };
        let ppem = self.ppem.round() as u32;
        (0..be16(table, 2) as usize).map(|i| (be16(table, 4 + i * 4), be16(table, 6 + i * 4))).find(|range| ppem <= range.0 as u32).map_or(GASP_DOGRAY, |range| range.1)
    }

    /// The parts a pixel's side has where this font's glyphs are drawn:
    /// 1 without smoothing, 4 with standard smoothing (17 levels). A
    /// font is smoothed only at the sizes its `gasp` table says:
    /// Liberation Sans from 9 to 17 pixels per em is drawn black and
    /// white in ANTIALIASED_QUALITY too, as Arial is.
    pub fn parts(&self) -> i32 {
        if self.antialias && self.gasp() & GASP_DOGRAY != 0 {
            4
        } else {
            1
        }
    }

    /// The pixels of an upright glyph as Windows' rasteriser makes them
    /// (`ttscan`), with `parts` parts to a pixel's side (1: black and
    /// white; 2, 4, 8: smoothed, as GGO_GRAY2/4/8_BITMAP): from the
    /// outline the font's instructions fit, else from the design outline
    /// at the size, with the dropout rule of a font without programs; a
    /// face made bold a pixel wider; cut off at the font's ascent and
    /// descent (`cell`), as Windows cuts it. None: the font is turned
    /// here, or the glyph has no outline.
    pub fn pixels(&self, glyph: u16, parts: i32, cell: (i32, i32)) -> Option<crate::win32::ttscan::Levels> {
        if self.angle != 0.0 {
            return None;
        }
        let (contours, rule) = match self.fitted_as(glyph, parts > 1) {
            Some(outline) => (outline.contours(), outline.dropout),
            None => {
                // A font without programs' dropout rule.
                let rule = Some(0);
                if let Some(contours) = self.whole_em_outline(glyph) {
                    let levels = crate::win32::ttscan::smooth(&contours, rule, parts)?;
                    let levels = if self.bold { levels.bolder() } else { levels };
                    return Some(levels.clipped(-cell.1, cell.0));
                }
                let m = self.device_matrix(false);
                let unit = |v: f32| (v * 64.0).round() as i32;
                let contours = outline_or_box(self, glyph)
                    .into_iter()
                    .map(|contour| {
                        contour
                            .into_iter()
                            .map(|(x, y, on)| {
                                let (u, v) = apply(m, x, y);
                                (unit(u), unit(v), on)
                            })
                            .collect()
                    })
                    .collect();
                (contours, rule)
            }
        };
        let levels = crate::win32::ttscan::smooth(&contours, rule, parts)?;
        let levels = if self.bold { levels.bolder() } else { levels };
        Some(levels.clipped(-cell.1, cell.0))
    }

    /// The font's VDMX table and where its group for a 1:1 device starts.
    fn vdmx_group(&self) -> Option<(&[u8], usize)> {
        let table = self.data.table(b"VDMX")?;
        let ratios = be16(table, 4) as usize;
        let group = (0..ratios).find_map(|r| {
            let at = 6 + r * 4;
            let (x, start, end) = (*table.get(at + 1)?, *table.get(at + 2)?, *table.get(at + 3)?);
            let fits = (x == 0 && start == 0 && end == 0) || (start <= x && x <= end);
            fits.then(|| be16(table, 6 + ratios * 4 + r * 2) as usize)
        })?;
        Some((table, group))
    }

    /// The VDMX record (for a 1:1 device) of a LOGFONT height
    /// (`vdmx_pick`), as (em, yMax, yMin) in pixels.
    pub fn vdmx_record(&self, height: i32) -> Option<(i32, i32, i32)> {
        let (table, group) = self.vdmx_group()?;
        let records = (be16(table, group) as usize).min(table.len().saturating_sub(group + 4) / 6);
        let entries = (0..records).map(|k| {
            let at = group + 4 + k * 6;
            (be16(table, at) as i32, be16(table, at + 2) as i16 as i32, be16(table, at + 4) as i16 as i32)
        });
        vdmx_pick(entries, height)
    }

    /// The device advance of the `hdmx` record for this size.
    fn hdmx(&self, glyph: u16) -> Option<i32> {
        if self.ppem > 255.0 {
            return None;
        }
        self.data.hdmx_advance(self.ppem as u8 as i32, glyph)
    }

    pub fn glyph(&self, code: u32) -> u16 {
        let glyph = self.data.glyph_index(code);
        if glyph == 0 && self.face.symbol && code < 0x100 {
            return self.data.glyph_index(0xF000 + code);
        }
        glyph
    }

    /// The least left and right side bearings of the font's glyphs in
    /// pixels (hhea's minLeftSideBearing and minRightSideBearing), as
    /// gdi32's GetCharWidthInfo says them: Arial's at 16 pixels -11 and
    /// -11, at 24 -16 and -17, at 40 -27 and -28 (#862: Windows Server
    /// 2022 and 2025, run 50367855888). An edit control's margins come
    /// from them.
    pub fn min_side_bearings(&self) -> (i32, i32) {
        let hhea = |at| self.table_u16(b"hhea", at) as i16 as f32;
        (self.sx(hhea(12)), self.sx(hhea(14)))
    }

    /// A glyph's metrics through `extra` (a matrix applied after the
    /// font's own, y up), with its outline in logical units (y up, from
    /// the glyph's origin): as the font draws it, smoothed or not. On a
    /// scaled DC in device pixels, the device font's: GetGlyphOutline
    /// answers so there (DejaVu Sans with no height where two device
    /// pixels are a logical unit: 'W' 16 by 12, advancing 17, as MM_TEXT's
    /// 16 pixel em; hfont1254.c, #1254).
    pub fn glyph_metrics(&self, glyph: u16, extra: Option<[f32; 4]>, rotate: bool) -> GlyphMetrics {
        self.glyph_metrics_as(glyph, extra, rotate, self.parts(), true)
    }

    /// `glyph_metrics` of the glyph with `parts` parts to a pixel's side
    /// (`pixels`: 1 is the black-and-white bitmap, whose box is the
    /// pixels with their centres in the outline's extent; smoothed, the
    /// pixels that have a part's centre there). `fit`: from the outline
    /// the font's instructions fit to the grid, where it is upright;
    /// GGO_UNHINTED asks for the design outline, whose box is the pixels
    /// it touches, as a turned or stretched glyph's is.
    pub fn glyph_metrics_as(&self, glyph: u16, extra: Option<[f32; 4]>, rotate: bool, parts: i32, fit: bool) -> GlyphMetrics {
        let extra = extra.filter(|e| *e != [1.0, 0.0, 0.0, 1.0]);
        let upright = extra.is_none() && (!rotate || self.angle == 0.0);
        let fitted = if fit && upright { self.fitted_as(glyph, parts > 1) } else { None };
        let base = self.device_matrix(rotate);
        let full = extra.map_or(base, |e| mul(e, base));
        // In 1/64 units, as rasterisers place points.
        let snap = |v: f32| (v * 64.0).round() / 64.0;
        let whole = if fitted.is_none() && upright && fit { self.whole_em_outline(glyph) } else { None };
        let mut contours: Vec<Vec<(f32, f32, bool)>> = match (&fitted, whole) {
            (Some(outline), _) => fitted_contours(outline),
            (None, Some(whole)) => whole.into_iter().map(|c| c.into_iter().map(|(x, y, on)| (x as f32 / 64.0, y as f32 / 64.0, on)).collect()).collect(),
            (None, None) => self
                .data
                .outline(glyph)
                .into_iter()
                .map(|c| {
                    c.into_iter()
                        .map(|(x, y, on)| {
                            let (tx, ty) = apply(full, x, y);
                            (snap(tx), snap(ty), on)
                        })
                        .collect()
                })
                .collect(),
        };
        if self.bold {
            contours = embolden(contours, (1.0, 0.0));
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y, _) in contours.iter().flatten() {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        let empty = x0 > x1;
        let (left, right, bottom, top) = if empty { (0, 0, 0, 0) } else { (x0.floor() as i32, x1.ceil() as i32, y0.floor() as i32, y1.ceil() as i32) };
        let units = self.data.horizontal(glyph).0 as f32;
        let increment = if upright {
            (self.device_advance(glyph), 0)
        } else {
            let (vx, vy) = apply(full, units, 0.0);
            (vx.round() as i32, -(vy.round() as i32))
        };
        // Upright: the rasteriser's own pixels.
        let levels = if fit && upright && !empty {
            self.pixels(glyph, parts, self.device_cell())
        } else {
            None
        };
        let (black, origin) = match &levels {
            Some(levels) => ((levels.width.max(1) as u32, levels.height.max(1) as u32), (levels.left, levels.top)),
            None => (((right - left).max(1) as u32, (top - bottom).max(1) as u32), (left, top)),
        };
        GlyphMetrics { black, origin, increment, empty, contours, levels }
    }

    /// ABC widths of a glyph. On a scaled DC the device glyph's edges
    /// scaled back, halves up: A its left edge, B its right edge less A,
    /// and C what the advance (`advance`) leaves (DejaVu Sans of 16 where
    /// two device pixels are a logical unit: 'W' 1 15 0, of the 32 pixel
    /// em's 1 30 1 and advance of 32; hfont1254.c, #1254). Not the width
    /// scaled back on its own: 'W' of DejaVu Sans at 24 doubled is 1 39 1
    /// advancing 41 on the device, 1 19 1 on Windows (the right edge 40
    /// halved, less 1), not 1 20 0; at -16 tripled 1 45 1 advancing 47,
    /// 0 15 1 (#1283: so in each of the 2028 lines of hfont1254.c's
    /// rounds 1254 and 1281 that scale along the page).
    pub fn abc(&self, glyph: u16) -> (i32, u32, i32) {
        let m = self.glyph_metrics(glyph, None, false);
        if self.across == 1.0 {
            let a = m.origin.0;
            return (a, m.black.0, m.increment.0 - a - m.black.0 as i32);
        }
        abc_scaled_back(m.origin.0, m.black.0, self.advance(glyph), self.across)
    }

    /// The name table's string with this ID.
    fn name(&self, id: u16) -> Option<String> {
        let &table = self.data.tables.get(b"name")?;
        fonts::name_string(&self.data.data, table, id)
    }

    /// OUTLINETEXTMETRIC (W or A), for a 32- or 64-bit process, with
    /// its strings after it.
    pub fn outline_text_metrics(&self, wide: bool, x64: bool) -> Vec<u8> {
        let tm = self.text_metrics();
        let mut out = Vec::with_capacity(320);
        let put = |out: &mut Vec<u8>, v: i32| out.extend_from_slice(&v.to_le_bytes());
        put(&mut out, 0); // otmSize, below
        out.extend(if wide { tm.bytes_w() } else { tm.bytes_a() });
        out.push(0); // otmFiller
        let panose: Vec<u8> = (0..10).map(|i| self.data.table(b"OS/2").and_then(|t| t.get(32 + i).copied()).unwrap_or(0)).collect();
        out.extend(panose);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        let os2 = |at| self.os2(at) as i16 as f32;
        let hhea = |at| self.table_u16(b"hhea", at) as i16 as f32;
        let head = |at| self.table_u16(b"head", at) as i16 as f32;
        let post = self.data.table(b"post");
        let italic_angle = post.map_or(0.0, |t| be32(t, 4) as i32 as f32 / 65536.0);
        let mut selection = self.os2(62) as i32;
        if self.oblique {
            selection |= 1;
        }
        let cap = if self.has_os2() && self.os2(0) >= 2 { os2(88) } else { self.face.cap_height as f32 };
        let x_height = if self.has_os2() && self.os2(0) >= 2 { os2(86) } else { self.face.x_height as f32 };
        for v in [
            selection,
            self.os2(8) as i32,
            hhea(18) as i32,
            hhea(20) as i32,
            (italic_angle * 10.0).round() as i32,
            self.upem() as i32,
            self.sy(os2(68)),
            self.sy(os2(70)),
            self.sy(os2(72)),
            self.sy(cap),
            self.sy(x_height),
            self.sx(head(36)),
            self.sy(head(42)),
            self.sx(head(40)),
            self.sy(head(38)),
            self.sy(hhea(4)),
            self.sy(hhea(6)),
            self.sy(hhea(8)),
            self.table_u16(b"head", 46) as i32,
            self.sx(os2(10)),
            self.sy(os2(12)),
            self.sx(os2(14)),
            self.sy(os2(16)),
            self.sx(os2(18)),
            self.sy(os2(20)),
            self.sx(os2(22)),
            self.sy(os2(24)),
            self.sy(os2(26)),
            self.sy(os2(28)),
            self.sy(post.map_or(0.0, |t| be16(t, 10) as i16 as f32)),
            self.sy(post.map_or(0.0, |t| be16(t, 8) as i16 as f32)),
        ] {
            put(&mut out, v);
        }
        let pointer = if x64 { 8 } else { 4 };
        while out.len() % pointer != 0 {
            out.push(0);
        }
        let pointers = out.len();
        out.resize(pointers + 4 * pointer, 0);
        let face = &self.face;
        let unique = self.name(3).unwrap_or_else(|| face.full_name.clone());
        for (k, text) in [&face.win_family, &face.full_name, &face.win_subfamily, &unique].into_iter().enumerate() {
            let at = out.len() as u32;
            out[pointers + k * pointer..pointers + k * pointer + 4].copy_from_slice(&at.to_le_bytes());
            if wide {
                out.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
            } else {
                out.extend(unicode::string_to_cp(text));
                out.push(0);
            }
        }
        let size = out.len() as u32;
        out[..4].copy_from_slice(&size.to_le_bytes());
        out
    }

    /// Kerning pairs of the `kern` table, by character (UTF-16, or the
    /// ANSI code page's), scaled.
    pub fn kerning_pairs(&self, wide: bool) -> Vec<(u16, u16, i32)> {
        let Some(kern) = self.data.table(b"kern") else { return Vec::new() };
        let mut pairs: Vec<(u16, u16, i16)> = Vec::new();
        if be16(kern, 0) != 0 {
            return Vec::new(); // Apple's version 1 table
        }
        let mut at = 4;
        for _ in 0..be16(kern, 2) {
            let (length, coverage) = (be16(kern, at + 2) as usize, be16(kern, at + 4));
            // Format 0, horizontal, not minimum or cross-stream values.
            if coverage >> 8 == 0 && coverage & 7 == 1 {
                let count = be16(kern, at + 6) as usize;
                for k in 0..count {
                    let p = at + 14 + k * 6;
                    pairs.push((be16(kern, p), be16(kern, p + 2), be16(kern, p + 4) as i16));
                }
            }
            if length == 0 {
                break;
            }
            at += length;
        }
        // Each glyph's characters.
        let mut characters: std::collections::BTreeMap<u16, Vec<u16>> = std::collections::BTreeMap::new();
        if wide {
            for (&code, &glyph) in self.data.characters() {
                if code <= 0xFFFF {
                    characters.entry(glyph).or_default().push(code as u16);
                }
            }
        } else {
            for byte in 0..=255u8 {
                let code = unicode::ansi_to_wide(&[byte])[0];
                let glyph = self.glyph(code as u32);
                if glyph != 0 {
                    characters.entry(glyph).or_default().push(byte as u16);
                }
            }
        }
        for list in characters.values_mut() {
            list.sort_unstable();
        }
        let mut out = Vec::new();
        for (left, right, value) in pairs {
            let (Some(firsts), Some(seconds)) = (characters.get(&left), characters.get(&right)) else { continue };
            let amount = self.sx(value as f32);
            for &a in firsts {
                for &b in seconds {
                    out.push((a, b, amount));
                }
            }
        }
        out
    }
}

/// The em, in pixels, LOGFONT's lfHeight 0 stands for in a TrueType font:
/// 12 points at 96 dpi. Measured (scripts/windows-oracle/hfont1181.c,
/// #1181): TEXTMETRIC at 0 is the one at -16 for every TrueType face asked
/// for, OTW's and Windows' own. (A raster font's is its cell of 16.)
pub const DEFAULT_EM: i32 = 16;

/// A simulated bold outline: the outline and itself moved by `shift` (a
/// pixel along the baseline), filled together (non-zero), as Windows
/// overstrikes a face that has no bold.
pub fn embolden(contours: Vec<Vec<(f32, f32, bool)>>, shift: (f32, f32)) -> Vec<Vec<(f32, f32, bool)>> {
    let moved: Vec<Vec<(f32, f32, bool)>> = contours.iter().map(|c| c.iter().map(|&(x, y, on)| (x + shift.0, y + shift.1, on)).collect()).collect();
    contours.into_iter().chain(moved).collect()
}

/// `a` after `b`, 2×2 matrices as (xx, yx, xy, yy).
pub fn mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1], a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3]]
}

pub fn apply(m: [f32; 4], x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y, m[1] * x + m[3] * y)
}

type Curves = Vec<(u16, Vec<(f32, f32)>)>;

/// A TrueType contour as GGO_NATIVE's curves: runs of lines, and
/// B-splines of off-curve points each ending on the curve. The line back
/// to the start is implied; a final spline ends at the start.
fn quadratic_curves(contour: &[(f32, f32, bool)]) -> ((f32, f32), Curves) {
    let n = contour.len();
    let first = contour.iter().position(|p| p.2);
    let (start, begin, rest) = match first {
        Some(i) => ((contour[i].0, contour[i].1), i + 1, n - 1),
        None => (((contour[n - 1].0 + contour[0].0) / 2.0, (contour[n - 1].1 + contour[0].1) / 2.0), 0, n),
    };
    let mut curves: Curves = Vec::new();
    let mut controls: Vec<(f32, f32)> = Vec::new();
    for k in 0..rest {
        let p = contour[(begin + k) % n];
        let at = (p.0, p.1);
        if p.2 {
            if controls.is_empty() {
                match curves.last_mut() {
                    Some((TT_PRIM_LINE, points)) => points.push(at),
                    _ => curves.push((TT_PRIM_LINE, vec![at])),
                }
            } else {
                controls.push(at);
                curves.push((TT_PRIM_QSPLINE, std::mem::take(&mut controls)));
            }
        } else {
            controls.push(at);
        }
    }
    if !controls.is_empty() {
        controls.push(start);
        curves.push((TT_PRIM_QSPLINE, controls));
    }
    (start, curves)
}

/// A piece of a glyph's outline, in the units `at` places it in (DirectWrite's DIPs, y down; GDI's
/// device units).
#[derive(Clone, Debug, PartialEq)]
pub enum Segment {
    Line((f32, f32)),
    /// A cubic Bézier: two control points and the end.
    Bezier((f32, f32), (f32, f32), (f32, f32)),
}

/// A closed figure: where it starts, and its segments.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub start: (f32, f32),
    pub segments: Vec<Segment>,
}

/// TrueType contours (points in font units with an on-curve flag;
/// between two off-curve points an on-curve one is implied) as figures of
/// lines and cubic Béziers, placed by `at` (font units to DIPs).
pub fn outline_figures(contours: &[Vec<(f32, f32, bool)>], at: impl Fn(f32, f32) -> (f32, f32)) -> Vec<Figure> {
    let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    // A quadratic Bézier from `from` through control `c` to `end`, as a
    // cubic one.
    let cubic = |from: (f32, f32), c: (f32, f32), end: (f32, f32)| {
        let c1 = (from.0 + 2.0 / 3.0 * (c.0 - from.0), from.1 + 2.0 / 3.0 * (c.1 - from.1));
        let c2 = (end.0 + 2.0 / 3.0 * (c.0 - end.0), end.1 + 2.0 / 3.0 * (c.1 - end.1));
        Segment::Bezier(c1, c2, end)
    };
    let mut figures = Vec::new();
    for contour in contours.iter().filter(|c| !c.is_empty()) {
        let points: Vec<((f32, f32), bool)> = contour.iter().map(|&(x, y, on)| (at(x, y), on)).collect();
        let n = points.len();
        // Start on an on-curve point (implied, between the last and the
        // first, if every point is off the curve).
        let first = points.iter().position(|p| p.1);
        let (start, begin) = match first {
            Some(i) => (points[i].0, i + 1),
            None => (mid(points[n - 1].0, points[0].0), 0),
        };
        let mut segments = Vec::new();
        let mut current = start;
        let mut control: Option<(f32, f32)> = None;
        // Every point after the start, then back to the start.
        let rest = if first.is_some() { n - 1 } else { n };
        let walk = (0..rest).map(|k| points[(begin + k) % n]).chain(core::iter::once((start, true)));
        for (point, on) in walk {
            match (control, on) {
                (None, true) => {
                    if point != current {
                        segments.push(Segment::Line(point));
                    }
                    current = point;
                }
                (None, false) => control = Some(point),
                (Some(c), true) => {
                    segments.push(cubic(current, c, point));
                    current = point;
                    control = None;
                }
                (Some(c), false) => {
                    let end = mid(c, point);
                    segments.push(cubic(current, c, end));
                    current = end;
                    control = Some(point);
                }
            }
        }
        figures.push(Figure { start, segments });
    }
    figures
}

/// A TrueType contour as GGO_BEZIER's curves: runs of lines and of cubic
/// Béziers (three points each). The line back to the start is implied.
fn cubic_curves(contour: &[(f32, f32, bool)]) -> ((f32, f32), Curves) {
    let figures = outline_figures(&[contour.to_vec()], |x, y| (x, y));
    let Some(figure) = figures.into_iter().next() else { return ((0.0, 0.0), Vec::new()) };
    let mut curves: Curves = Vec::new();
    let count = figure.segments.len();
    for (k, segment) in figure.segments.into_iter().enumerate() {
        match segment {
            Segment::Line(p) => {
                if k + 1 == count && p == figure.start {
                    continue;
                }
                match curves.last_mut() {
                    Some((TT_PRIM_LINE, points)) => points.push(p),
                    _ => curves.push((TT_PRIM_LINE, vec![p])),
                }
            }
            Segment::Bezier(a, b, c) => match curves.last_mut() {
                Some((TT_PRIM_CSPLINE, points)) => points.extend([a, b, c]),
                _ => curves.push((TT_PRIM_CSPLINE, vec![a, b, c])),
            },
        }
    }
    (figure.start, curves)
}

// ── Fonts of a DC ────────────────────────────────────────────────────────

/// The TrueType font selected into a DC, and the DC's attributes.
pub fn dc_font(ctx: &ApiContext, hdc: u32) -> Option<(Font, DcAttrs)> {
    let shared = ctx.shared.borrow();
    let dc = shared.gdi.dcs.get(&hdc)?;
    let mut attrs = dc.attrs.clone();
    if attrs.mirrored() {
        // (The width it is mirrored in now, #805.)
        attrs.layout_width = gdi::mirror::width(&shared, dc);
    }
    let lf = shared.gdi.dc_font(&attrs);
    // (Turned or sheared, made on the device stretched: #1374.)
    let turned = turned::device_turn(&attrs, lf.escapement);
    let (scale, stretched) = turned.map_or_else(|| (device_scale(&attrs), device_stretched(&attrs) || gdi::mirror::mirrors_text(&attrs)), |(scale, _)| (scale, true));
    let mut font = Font::realize_scaled_in(fonts::db(), &shared.ttfont, &lf, scale, stretched)?;
    font.turn = turned.map_or(Turn::Upright, |(_, turn)| turn);
    Some((font, attrs))
}

/// GetCharABCWidths on a scaled DC (`Font::abc`): a device glyph whose
/// box starts `left` pixels from its origin and is `black` wide, with its
/// advance already in logical units, where a logical unit is `across`
/// device pixels along the page. Its left and right edges are scaled back
/// each, halves up (`gdi::half_up`); B is the distance between them, C
/// what the advance leaves.
pub(crate) fn abc_scaled_back(left: i32, black: u32, advance: i32, across: f32) -> (i32, u32, i32) {
    let back = |pixels: i32| crate::win32::gdi::half_up(f64::from(pixels) / f64::from(across));
    let a = back(left);
    let b = (back(left + black as i32) - a).max(0);
    (a, b as u32, advance - a - b)
}

/// How many device pixels a logical unit is along the page and up it, on
/// a DC that scales without turning or shearing: a TrueType font is made
/// there (`Font::realize_scaled_in`, #1254). (1, 1) in MM_TEXT, and
/// where the DC turns or shears, whose fonts OTW still makes in logical
/// units.
pub fn device_scale(attrs: &DcAttrs) -> (f64, f64) {
    let [xx, yx, xy, yy] = gdipath::linear(attrs).map(f64::from);
    let one = |v: f64| if v.is_finite() && v > 0.0 && (v - 1.0).abs() > 1e-6 { v } else { 1.0 };
    if yx.abs() > 1e-6 || xy.abs() > 1e-6 {
        return (1.0, 1.0);
    }
    (one(xx.abs()), one(yy.abs()))
}

/// Whether the font made on the device (`device_scale`) is stretched
/// there as the DC stretches a logical unit, not square: in GM_ADVANCED,
/// by the world transform and the mapping alike (DejaVu Sans of 16 under
/// a world transform of 2 by 1, and with none on a mapping of 2 by 1:
/// its average width 8, as in MM_TEXT, where GM_COMPATIBLE's mapping of
/// 2 by 1 has 4; hfont1254.c round 1281, #1281).
/// A flipping DC's font is not square either (`device_flip`): never
/// fitted to the grid, its advances the design widths at the em asked for
/// on the device, unrounded (DejaVu Sans with no height under a world
/// transform of 2 by -2: "Hello, World" 49 long, the design widths at 16
/// pixels halved, where 2 by 2 has the fitted 47; lfHeight -12 in
/// MM_LOMETRIC under a world flip of y: the design at 4.54 pixels;
/// hfont1254.c rounds 1281 and 1354, #1354).
pub fn device_stretched(attrs: &DcAttrs) -> bool {
    let (across, up) = device_scale(attrs);
    let (mirrored, flipped) = device_flip(attrs);
    attrs.advanced && (!gdi::mapping::square(across, up) || mirrored || flipped)
}

/// Whether GM_ADVANCED draws the text mirrored (x) and upside down (y):
/// as the world transform and an isotropic or anisotropic mapping flip
/// each, together undoing each other; the fixed mapping modes' y up the
/// page (MM_LOMETRIC to MM_TWIPS) does not flip it, a world flip of y on
/// them does. Each is drawn as it would be upright, mirrored about the
/// point it is drawn at, and GetGlyphOutline answers the glyph so
/// mirrored; the logical measures are the upright font's (hfont1254.c
/// round 1354, #1354: an anisotropic mapping of 96 by -96 over 254 flips
/// where MM_LOMETRIC does not). GM_COMPATIBLE never flips; a world
/// transform that turns or shears is drawn through it (false, false).
pub fn device_flip(attrs: &DcAttrs) -> (bool, bool) {
    if !attrs.advanced {
        return (false, false);
    }
    let w = &attrs.world;
    if w[1] != 0.0 || w[2] != 0.0 {
        return (false, false);
    }
    // (MM_ISOTROPIC, MM_ANISOTROPIC.)
    let set = matches!(attrs.map_mode, 7 | 8);
    let negative = |world: f32, window: i32, viewport: i32| (world < 0.0) != (set && (window < 0) != (viewport < 0));
    (negative(w[0], attrs.window_ext.0, attrs.viewport_ext.0), negative(w[3], attrs.window_ext.1, attrs.viewport_ext.1))
}

/// The world transform's linear part in glyph space (y up).
fn world_up(attrs: &DcAttrs) -> Option<[f32; 4]> {
    (attrs.advanced && attrs.world != IDENTITY).then(|| {
        let w = &attrs.world;
        [w[0], -w[1], -w[2], w[3]]
    })
}

/// How much of the text colour a smoothed pixel of `level` (of `full`)
/// takes (0 to 255). TextOut with standard smoothing does not blend a
/// pixel by its level but darkens it by about
/// `1 - (1 - level/16)^(1/2.3)`, and a pixel one part of sixteen covers
/// stays the background (#966; Windows Server 2025, run 50474580775,
/// scripts/windows-oracle/fontink.c's `x 4` pixels of 846 glyphs of
/// DejaVu Sans, Liberation Sans and Carlito against their GGO_GRAY4
/// levels, black on white: each level is the one darkness, 0 15 22 30 38
/// 47 56 66 77 88 101 115 131 151 178 255 for levels 1 to 16). Other
/// part counts keep the plain share.
pub fn smoothed_alpha(level: u8, full: u8) -> u8 {
    const SIXTEENTHS: [u8; 17] = [0, 0, 15, 22, 30, 38, 47, 56, 66, 77, 88, 101, 115, 131, 151, 178, 255];
    match full {
        16 => SIXTEENTHS[usize::from(level.min(16))],
        0 => 0,
        full => ((u32::from(level) * 255 + u32::from(full) / 2) / u32::from(full)) as u8,
    }
}

/// A run of glyphs laid out on a DC: their outlines in device units (y
/// down, from the DC's origin) and the logical position after them.
pub struct Run {
    pub contours: Vec<Vec<(f32, f32, bool)>>,
    pub end: Option<(i32, i32)>,
    /// The cell (device units) when nothing transforms it: left, top,
    /// right, bottom and the baseline.
    pub cell: Option<(i32, i32, i32, i32, i32)>,
    pub font: Font,
    /// The pixels of an upright run (device units) and how much of each
    /// the text covers (1 to 255): each glyph's as Windows' rasteriser
    /// makes them (`Font::pixels`), at its place.
    pub pixels: Option<Vec<(i32, i32, u8)>>,
    /// Drawn upside down (`device_flip`): the cell's underline and
    /// strikeout lie above its baseline.
    pub flipped: bool,
    /// The device columns (left, one past the right) of the glyphs'
    /// black boxes where it is drawn upright: an OPAQUE background covers
    /// them too where they overhang the cell (#1360).
    pub black: Option<(i32, i32)>,
}

/// A glyph of linked text: the font it comes from (an index into
/// `Linked::fonts`, 0 the DC's own), the glyph, and whether it is drawn
/// at all (a joiner or variation selector no font has is not).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkedGlyph {
    pub font: usize,
    pub glyph: u16,
    pub visible: bool,
}

/// Text by character as glyphs of the DC's font and of the fonts linked
/// to it.
pub struct Linked {
    pub fonts: Vec<Font>,
    pub glyphs: Vec<LinkedGlyph>,
    /// The code unit each glyph starts at.
    pub starts: Vec<usize>,
}

/// A linked font for `base`: the LOGFONT's weight and italic in family
/// `name`, at the base font's em; None when there is no such family.
fn linked_font(db: &fonts::FontDb, state: &State, lf: &LogFont, base: &Font, name: &str) -> Option<Font> {
    let mut lf = lf.clone();
    lf.face = name.as_bytes().to_vec();
    let mut font = Font::realize_in(db, state, &lf)?;
    let named = |text: &str| text.eq_ignore_ascii_case(name);
    if !(named(&font.face.family) || named(&font.face.win_family)) {
        return None;
    }
    font.ppem = base.ppem;
    font.metric = (base.ppem as f64 * 65536.0 / font.upem().max(1.0) as f64 + 0.5) as i32;
    font.x_scale = base.x_scale;
    font.width_metric = 0;
    (font.across, font.up, font.stretched) = (base.across, base.up, base.stretched);
    font.vdmx = None;
    font.fitted_em = None;
    Some(font)
}

/// UTF-16 text as glyphs: each character from `base` when it has it,
/// else from the first of its linked fonts that has (`fontlink`), else
/// `base`'s missing glyph.
pub fn link_text(db: &fonts::FontDb, state: &State, lf: &LogFont, base: &Font, units: &[u16]) -> Linked {
    link_text_as(db, state, lf, base, units, false)
}

/// `link_text`; with `stand_in` the base font stands in for another face
/// (a bitmap face's characters past it, `gdi::mixed`) and gives only what
/// it would give as a linked font (`fontlink::covers`: not DejaVu Sans'
/// emoji, which are Noto Emoji's), unless no linked font has the
/// character.
pub fn link_text_as(db: &fonts::FontDb, state: &State, lf: &LogFont, base: &Font, units: &[u16], stand_in: bool) -> Linked {
    let names = fontlink::links(&base.face.family, base.face.symbol);
    // Each linked family's font, realised when first needed.
    let mut realized: Vec<Option<Option<usize>>> = vec![None; names.len()];
    let mut fonts = vec![base.clone()];
    let mut glyphs: Vec<LinkedGlyph> = Vec::with_capacity(units.len());
    let mut starts = Vec::with_capacity(units.len());
    for (start, code) in fontlink::code_points(units) {
        starts.push(start);
        let own = base.glyph(code);
        if own != 0 && (!stand_in || fontlink::covers(&base.face.family, &base.data, code)) {
            glyphs.push(LinkedGlyph { font: 0, glyph: own, visible: true });
            continue;
        }
        if fontlink::invisible(code) {
            // With the text before it; not drawn when that font lacks it.
            let previous = glyphs.last().map_or(0, |g| g.font);
            let glyph = fonts[previous].data.glyph_index(code);
            glyphs.push(LinkedGlyph { font: previous, glyph, visible: glyph != 0 });
            continue;
        }
        let mut found = None;
        for (k, name) in names.iter().enumerate() {
            let index = *realized[k].get_or_insert_with(|| {
                linked_font(db, state, lf, base, name).map(|font| {
                    fonts.push(font);
                    fonts.len() - 1
                })
            });
            if let Some(index) = index {
                if fontlink::covers(name, &fonts[index].data, code) {
                    found = Some((index, fonts[index].data.glyph_index(code)));
                    break;
                }
            }
        }
        let (font, glyph) = found.unwrap_or((0, own));
        glyphs.push(LinkedGlyph { font, glyph, visible: true });
    }
    Linked { fonts, glyphs, starts }
}

/// The DC's font linked for `units`. The linked families a character
/// needs are read and parsed first (once, for every process) without the
/// process's lock: Droid Sans Fallback is megabytes.
pub fn link_on_dc(ctx: &ApiContext, attrs: &DcAttrs, base: &Font, units: &[u16]) -> Linked {
    let lf = ctx.shared.borrow().gdi.dc_font(attrs);
    link_with(ctx, &lf, base, units, false)
}

/// `units` as glyphs of `base` (realised from `lf`) and of the fonts
/// linked to it, the linked families read first without the process's
/// lock (`link_on_dc`).
pub fn link_with(ctx: &ApiContext, lf: &LogFont, base: &Font, units: &[u16], stand_in: bool) -> Linked {
    let db = fonts::db();
    let own = |c: u32| base.glyph(c) != 0 && (!stand_in || fontlink::covers(&base.face.family, &base.data, c));
    let missing: Vec<u32> = fontlink::code_points(units).into_iter().map(|(_, c)| c).filter(|&c| !fontlink::invisible(c) && !own(c)).collect();
    if !missing.is_empty() {
        let (weight, style) = (if lf.weight <= 0 { 400 } else { lf.weight as u32 }, if lf.italic { 2 } else { 0 });
        let mut left = missing;
        for name in fontlink::links(&base.face.family, base.face.symbol) {
            let Some(face) = db.family_index(name).and_then(|f| db.best_match(f, weight, 5, style)) else { continue };
            let data = db.cached_face_data(face).unwrap_or_else(|| crate::win32::slow::blocking(ctx, || db.face_data(face)));
            left.retain(|&c| !fontlink::covers(name, &data, c));
            if left.is_empty() {
                break;
            }
        }
    }
    let shared = ctx.shared.borrow();
    link_text_as(db, &shared.ttfont, lf, base, units, stand_in)
}

/// Per-glyph advances from per-code-unit ones (ExtTextOut's lpDx): a
/// glyph of two code units (a surrogate pair) takes both.
pub fn glyph_dx(dx: &[i32], starts: &[usize], units: usize, pdy: bool) -> Vec<i32> {
    let mut out = Vec::with_capacity(starts.len() * if pdy { 2 } else { 1 });
    for (k, &start) in starts.iter().enumerate() {
        let end = starts.get(k + 1).copied().unwrap_or(units);
        if pdy {
            let (mut x, mut y) = (0, 0);
            for u in start..end {
                x += dx.get(u * 2).copied().unwrap_or(0);
                y += dx.get(u * 2 + 1).copied().unwrap_or(0);
            }
            out.extend([x, y]);
        } else {
            out.push((start..end).map(|u| dx.get(u).copied().unwrap_or(0)).sum());
        }
    }
    out
}

/// Text (characters or glyph indices, ExtTextOut's `options` say) laid
/// out as ExtTextOut would draw it on this DC: characters with the fonts
/// linked to the DC's, a line with a complex script shaped as the
/// language pack shapes it (`lpk`).
#[allow(clippy::too_many_arguments)]
pub fn run_contours(ctx: &ApiContext, hdc: u32, attrs: &DcAttrs, x: i32, y: i32, text: &[u16], options: u32, dx: Option<&[i32]>) -> Option<Run> {
    let (font, _) = dc_font(ctx, hdc)?;
    let pdy = options & ETO_PDY != 0;
    if options & ETO_GLYPH_INDEX != 0 {
        return Some(layout(&font, attrs, x, y, text, dx, pdy));
    }
    let linked = link_on_dc(ctx, attrs, &font, text);
    if let Some(line) = shaped_line(&linked, attrs, text, options, dx) {
        return Some(layout_shaped(&line, attrs, x, y));
    }
    let dx = dx.map(|dx| glyph_dx(dx, &linked.starts, text.len(), pdy));
    Some(layout_linked(&linked.fonts, attrs, x, y, &linked.glyphs, dx.as_deref(), pdy))
}

/// Linked text shaped as the language pack shapes it, when it has a
/// complex script and ExtTextOut's options (and the DC's alignment) let
/// it be (`lpk::direction`). With ETO_PDY lpDx's pairs give the
/// clusters their widths (the x of each) and move the pen up after each
/// cluster by the sum of its characters' y (`Line::set_rises`).
pub fn shaped_line(linked: &Linked, attrs: &DcAttrs, text: &[u16], options: u32, dx: Option<&[i32]>) -> Option<lpk::Line> {
    // (Plain text on a mirrored DC is `gdi::rtlrun`'s, not ordered here
    // too: #843, #817.)
    let rtl = gdi::rtlrun::reading(attrs.mirrored(), lpk::direction(options, attrs.text_align)?, text);
    if options & ETO_PDY != 0 {
        if let Some(pairs) = dx {
            let xs: Vec<i32> = pairs.iter().step_by(2).copied().collect();
            let ys: Vec<i32> = pairs.iter().skip(1).step_by(2).copied().collect();
            let mut line = lpk::shape(linked, text, rtl, Some(&xs))?;
            line.set_rises(&ys);
            return Some(line);
        }
    }
    lpk::shape(linked, text, rtl, dx)
}

/// A shaped line laid out on a DC as ScriptStringOut draws it: its
/// glyphs at their advances, each moved by its GOFFSET.
pub fn layout_shaped(line: &lpk::Line, attrs: &DcAttrs, x: i32, y: i32) -> Run {
    let ((sx, sy), dx) = line.pdy();
    layout_linked(&line.fonts, attrs, x + sx, y + sy, &line.glyphs, Some(&dx), true)
}

pub fn layout(font: &Font, attrs: &DcAttrs, x: i32, y: i32, glyphs: &[u16], dx: Option<&[i32]>, pdy: bool) -> Run {
    let glyphs: Vec<LinkedGlyph> = glyphs.iter().map(|&glyph| LinkedGlyph { font: 0, glyph, visible: true }).collect();
    layout_linked(core::slice::from_ref(font), attrs, x, y, &glyphs, dx, pdy)
}

/// Glyphs of several fonts laid out on one baseline, the first font's
/// (the DC's): its cell, ascent and descent place the run.
pub fn layout_linked(fonts: &[Font], dc_attrs: &DcAttrs, x: i32, y: i32, glyphs: &[LinkedGlyph], dx: Option<&[i32]>, pdy: bool) -> Run {
    layout_placed(fonts, dc_attrs, x, y, glyphs, dx, pdy, false)
}

/// (`flips`: drawn upright for a DC that flips, its lpDx so placed: `gdi::dx_places`.)
#[allow(clippy::too_many_arguments)]
fn layout_placed(fonts: &[Font], dc_attrs: &DcAttrs, x: i32, y: i32, glyphs: &[LinkedGlyph], dx: Option<&[i32]>, pdy: bool, flips: bool) -> Run {
    // A mirrored DC's text is laid out left to right where its run lies
    // mirrored (#805): on the DC unmirrored, from the point moved there.
    let (frame, x, y) = dc_attrs.text_frame(x, y);
    let attrs = &frame;
    let font = &fonts[0];
    let (mirrored, flipped) = device_flip(attrs);
    // (And GM_ADVANCED's mirrored DC: `mirror::mirrors_text`; GM_COMPATIBLE's flips upright, unmirrored: `mirror::flips_upright`.)
    let mirrored = mirrored != gdi::mirror::mirrors_text(dc_attrs);
    if (mirrored || flipped || gdi::mirror::flips_upright(attrs, font.scaled())) && font.angle == 0.0 {
        // Drawn as on the DC that does not flip, then mirrored about the
        // device point it is drawn at (hfont1254.c round 1354, #1354:
        // the pictures of "Hello" under world transforms of (2, -1) and
        // (-2, 1) are (2, 1)'s mirrored about the origin to the pixel).
        let at = if attrs.text_align & 1 != 0 { attrs.pos } else { (x, y) };
        let (cx, cy) = gdipath::to_device(attrs, at.0 as f32, at.1 as f32);
        let (cx, cy) = (cx.round() as i32, cy.round() as i32);
        let [xx, _, _, yy] = gdipath::linear(attrs);
        // (That point the logical origin of a DC scaling as this one
        // does, unflipped.)
        let mut upright = frame.clone();
        (upright.map_mode, upright.advanced) = (1, true);
        (upright.window_org, upright.viewport_org, upright.window_ext, upright.viewport_ext, upright.pos) = ((0, 0), (cx, cy), (1, 1), (1, 1), (0, 0));
        upright.world = [xx.abs(), 0.0, 0.0, yy.abs(), 0.0, 0.0];
        let mut run = layout_placed(fonts, &upright, 0, 0, glyphs, dx, pdy, true);
        // (TA_CENTER where it flips: half an odd run rounded down, a pixel right of upright's, #1386; mirrored, it is.)
        let n = match run.cell { Some((l, _, r, _, _)) if !mirrored && attrs.text_align & 6 == 6 => (r - l) & 1, _ => 0 };
        let (mx, my) = (|v: f32| if mirrored { 2.0 * cx as f32 - v } else { v + n as f32 }, |v: f32| if flipped { 2.0 * cy as f32 - v } else { v });
        for point in run.contours.iter_mut().flatten() {
            (point.0, point.1) = (mx(point.0), my(point.1));
        }
        if let Some(pixels) = run.pixels.as_mut() {
            for p in pixels.iter_mut() {
                (p.0, p.1) = (if mirrored { 2 * cx - 1 - p.0 } else { p.0 + n }, if flipped { 2 * cy - 1 - p.1 } else { p.1 });
            }
        }
        run.cell = run.cell.map(|(l, t, r, b, baseline)| {
            let (l, r) = if mirrored { (2 * cx - r, 2 * cx - l) } else { (l + n, r + n) };
            let (t, b, baseline) = if flipped { (2 * cy - b, 2 * cy - t, 2 * cy - baseline) } else { (t, b, baseline) };
            (l, t, r, b, baseline)
        });
        run.black = run.black.map(|(l, r)| if mirrored { (2 * cx - r, 2 * cx - l) } else { (l + n, r + n) });
        run.flipped = flipped;
        // (TA_UPDATECP: `gdi::cp`; turned, moved from the DC's own position as far.)
        let end = run.end.and(gdi::cp::truetype_end(dc_attrs, fonts, glyphs, dx, pdy));
        run.end = end.or(run.end.map(|(ex, ey)| (dc_attrs.pos.0 + ex, dc_attrs.pos.1 + ey)));
        return run;
    }
    let advances: Vec<(f32, f32)> = glyphs
        .iter()
        .enumerate()
        .map(|(i, g)| match dx {
            Some(dx) if pdy => (dx.get(i * 2).copied().unwrap_or(0) as f32, dx.get(i * 2 + 1).copied().unwrap_or(0) as f32),
            Some(dx) => (dx.get(i).copied().unwrap_or(0) as f32, 0.0),
            None if !g.visible => (0.0, 0.0),
            // SetTextCharacterExtra's space after each character.
            // (On a scaled DC the device font's advances, unrounded in
            // logical units: the glyphs at their device places.)
            None => (fonts[g.font].advance_exact(g.glyph) + attrs.char_extra as f32, 0.0),
        })
        .collect();
    let total: f32 = advances.iter().map(|a| a.0).sum();
    let (sin, cos) = font.angle.sin_cos();
    // Along the baseline and down from it, in logical units (y down).
    let along = (cos, -sin);
    let down = (sin, cos);
    let align = attrs.text_align;
    let update = align & 1 != 0;
    let (mut ox, mut oy) = if update { (attrs.pos.0 as f32, attrs.pos.1 as f32) } else { (x as f32, y as f32) };
    let lin = gdipath::linear(attrs);
    // A font made on a scaled DC's device (`Font::realize_scaled_in`) is
    // drawn there as MM_TEXT draws it, upright where y is flipped too
    // (but where GM_ADVANCED flips it, above):
    // its device glyphs at their device places, the cell its device
    // cell (Windows draws DejaVu Sans with no height where two device
    // pixels are a logical unit as its 16 pixel em in MM_TEXT, to the
    // pixel; hfont1254.c, #1254).
    let on_device = font.scaled() && font.angle == 0.0 && lin[0] > 0.0 && lin[1] == 0.0 && lin[2] == 0.0;
    let plain = (lin == [1.0, 0.0, 0.0, 1.0] || on_device) && font.angle == 0.0;
    let shift = gdi::mirror::run_shift(align, total, plain.then_some(lin[0]), dc_attrs.mirrored());
    // (lpDx where a logical unit is not a whole pixel along it, #1391.)
    let places = dx.filter(|_| on_device && !pdy && !update && align & 6 != 6 && !dc_attrs.mirrored()).map(|dx| gdi::dx_places(dx, f64::from(lin[0]), align & 6 == 2, flips || lin[3] < 0.0));
    let point = gdipath::to_device(attrs, ox, oy).0.round() as i32;
    (ox, oy) = (ox + along.0 * shift, oy + along.1 * shift);
    let (ascent, descent) = font.device_cell();
    // (Device pixels down the page a logical unit down it is: for a font
    // made on the device but drawn through the transform, its cell's
    // pixels up the page.)
    let pixel = if on_device { lin[3] } else { font.up };
    let drop = match align & 24 {
        24 => 0.0,
        8 => -(descent as f32) / pixel,
        _ => ascent as f32 / pixel,
    };
    ox += down.0 * drop;
    oy += down.1 * drop;
    let matrices: Vec<[f32; 4]> = fonts.iter().map(|f| f.matrix(true)).collect();
    let mut contours = Vec::new();
    let mut pixels = plain.then(Vec::new);
    let mut black = None;
    let cells: Vec<(i32, i32)> = fonts.iter().map(Font::device_cell).collect();
    let (mut pen_x, mut pen_y) = (0.0f32, 0.0f32);
    for (i, (g, advance)) in glyphs.iter().zip(&advances).enumerate() {
        if !g.visible {
            pen_x += advance.0;
            pen_y += advance.1;
            continue;
        }
        let m = matrices[g.font];
        let lx = ox + along.0 * pen_x + down.0 * -pen_y;
        let ly = oy + along.1 * pen_x + down.1 * -pen_y;
        let (mut gx, mut gy) = gdipath::to_device(attrs, lx, ly);
        if plain {
            gx = places.as_ref().and_then(|p| p.glyphs.get(i)).map_or(gx.round(), |&at| (point + at) as f32);
            gy = gy.round();
        }
        // Upright and unscaled: the outline the font's instructions fit
        // to the grid.
        let fitted = if plain { fonts[g.font].fitted(g.glyph) } else { None };
        let glyph: Vec<Vec<(f32, f32, bool)>> = match &fitted {
            Some(outline) => fitted_contours(outline).into_iter().map(|contour| contour.into_iter().map(|(u, v, on)| (gx + u, gy - v, on)).collect()).collect(),
            None => outline_or_box(&fonts[g.font], g.glyph)
                .into_iter()
                .map(|contour| {
                    contour
                        .into_iter()
                        .map(|(u, v, on)| {
                            let (mx, my) = apply(m, u, v);
                            let (dx, dy) = apply(lin, mx, -my);
                            (gx + dx, gy + dy, on)
                        })
                        .collect()
                })
                .collect(),
        };
        if let Some(pixels) = pixels.as_mut() {
            let font = &fonts[g.font];
            if let Some(levels) = font.pixels(g.glyph, font.parts(), cells[g.font]) {
                if levels.width > 0 {
                    let (l, r) = (gx as i32 + levels.left, gx as i32 + levels.left + levels.width as i32 + places.as_ref().and_then(|p| p.lifts.get(i)).copied().unwrap_or(0));
                    black = Some(black.map_or((l, r), |(bl, br): (i32, i32)| (bl.min(l), br.max(r))));
                }
                let full = levels.full;
                pixels.extend(levels.pixels().map(|(px, py, level)| (gx as i32 + px, gy as i32 + py, smoothed_alpha(level, full))).filter(|p| p.2 != 0));
            }
        }
        if fonts[g.font].bold {
            // A logical unit along the baseline, on the device (a
            // device pixel for a font made there).
            contours.extend(embolden(glyph, if on_device { (1.0, 0.0) } else { apply(lin, along.0, along.1) }));
        } else {
            contours.extend(glyph);
        }
        pen_x += advance.0;
        pen_y += advance.1;
    }
    let end = update.then(|| gdi::cp::truetype_end(dc_attrs, fonts, glyphs, dx, pdy)).flatten().or_else(|| update.then(|| {
        // (`gdi::updated_pos`: TA_RIGHT leaves it at the text's start.)
        let moved = match dc_attrs.text_align & 6 {
            0 => total,
            2 => -total,
            _ => 0.0,
        };
        ((dc_attrs.pos.0 as f32 + moved).round() as i32, dc_attrs.pos.1)
    }));
    let cell = plain.then(|| {
        let (left, baseline) = gdipath::to_device(attrs, ox, oy);
        let (left, baseline) = (left.round() as i32, baseline.round() as i32);
        let total = if on_device { total * lin[0] } else { total };
        (left, baseline - ascent, left + total.round() as i32, baseline + descent, baseline)
    });
    let cell = cell.map(|c| places.as_ref().map_or(c, |p| (point + p.start, c.1, point + p.end, c.3, c.4)));
    Run { contours, end, cell, font: font.clone(), pixels, flipped: false, black }
}

/// ExtTextOut (or TextOut) with the DC's TrueType font: glyph indices
/// (ETO_GLYPH_INDEX), or characters with the fonts linked to it; smoothed
/// unless the font asked for NONANTIALIASED_QUALITY. `args` are
/// ExtTextOut's.
pub fn text_out_glyphs(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let (hdc, x, y, options, rect_va, text_va, length, dx_va) = (args[0], args[1] as i32, args[2] as i32, args[3], args[4], args[5], args[6].min(8192), args[7]);
    let glyphs: Vec<u16> = read_u16s(memory, text_va, length);
    text_out_read(ctx, memory, hdc, x, y, options, rect_va, &glyphs, dx_va)
}

/// ExtTextOutA's text by character with the DC's TrueType font: the
/// code page's characters (one byte each), and their lpDx.
pub fn text_out_ansi(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let (hdc, x, y, options, rect_va, text_va, length, dx_va) = (args[0], args[1] as i32, args[2] as i32, args[3], args[4], args[5], args[6].min(8192), args[7]);
    let bytes = memory.read_bytes(text_va, length as usize).unwrap_or_default();
    text_out_read(ctx, memory, hdc, x, y, options, rect_va, &unicode::ansi_to_wide(&bytes), dx_va)
}

#[allow(clippy::too_many_arguments)]
fn text_out_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect_va: u32, units: &[u16], dx_va: u32) -> u32 {
    let Some((_, attrs)) = dc_font(ctx, hdc) else { return 0 };
    let pdy = options & ETO_PDY != 0;
    let dx: Option<Vec<i32>> = (dx_va != 0).then(|| {
        let n = units.len() * if pdy { 2 } else { 1 };
        memory.read_bytes(dx_va, n * 4).unwrap_or_default().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
    });
    let rect = gdi::read_rect(memory, rect_va);
    text_out(ctx, memory, hdc, &attrs, x, y, options, rect, units, dx.as_deref())
}

/// Text (characters, or glyph indices with ETO_GLYPH_INDEX) drawn with
/// the DC's TrueType font as ExtTextOut draws it, `attrs` the DC's (its
/// alignment, colours, background mode and transform).
#[allow(clippy::too_many_arguments)]
pub fn text_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, attrs: &DcAttrs, x: i32, y: i32, options: u32, rect: Option<crate::win32::gfx::Rect>, glyphs: &[u16], dx: Option<&[i32]>) -> u32 {
    let indices = options & ETO_GLYPH_INDEX != 0;
    let Some(run) = run_contours(ctx, hdc, attrs, x, y, glyphs, options, dx) else { return 0 };
    if std::env::var_os("OTW_TRACE_GDI").is_some() {
        let what = if indices { format!("glyphs {glyphs:?}") } else { format!("text {:?}", String::from_utf16_lossy(glyphs)) };
        eprintln!("[gdi] ExtTextOut {what} hdc={hdc:#x} at ({x},{y}) opts={options:#x} face={:?} ppem={}", run.font.face.full_name, run.font.ppem);
    }
    draw_run(ctx, memory, hdc, options, rect, &run)
}

/// A run laid out on a DC (`layout_linked`) drawn as ExtTextOut draws
/// it: ETO_OPAQUE's rectangle and an OPAQUE background's cell, the
/// glyphs clipped to the rectangle with ETO_CLIPPED, smoothed in the
/// DC's text colour, underline and strikeout; the current position
/// moved with TA_UPDATECP. Uniscribe draws its glyph runs so (#718).
pub fn draw_run(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, options: u32, rect: Option<crate::win32::gfx::Rect>, run: &Run) -> u32 {
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        let (ox, oy) = dctx.origin;
        if let Some(r) = rect.filter(|_| options & ETO_OPAQUE != 0) {
            let device = dctx.rect_rounded(r.left, r.top, r.right, r.bottom);
            target.fill_rect(device, &crate::win32::gfx::Fill::Solid(dctx.bk_color()), crate::win32::gfx::R2_COPYPEN, (0, 0), dctx.mono);
        }
        // (OPAQUE fills the cell with ETO_OPAQUE's rectangle too: where
        // the text leaves the rectangle, so does its background.)
        if dctx.attrs.bk_mode == 2 {
            if let Some((l, t, r, b)) = gdi::background(run, &dctx.attrs) {
                // ETO_CLIPPED clips it with the glyphs (DrawText's
                // DT_LEFT box on a mirrored DC ends at its rectangle).
                let mut cell = crate::win32::gfx::Rect::new(l + ox, t + oy, r + ox, b + oy);
                if let Some(r) = rect.filter(|_| options & ETO_CLIPPED != 0) {
                    let to = dctx.rect_rounded(r.left, r.top, r.right, r.bottom);
                    cell = crate::win32::gfx::Rect::new(cell.left.max(to.left), cell.top.max(to.top), cell.right.min(to.right), cell.bottom.min(to.bottom));
                }
                if cell.left < cell.right && cell.top < cell.bottom {
                    target.fill_rect(cell, &crate::win32::gfx::Fill::Solid(dctx.bk_color()), crate::win32::gfx::R2_COPYPEN, (0, 0), dctx.mono);
                }
            }
        }
        let clip = match rect.filter(|_| options & ETO_CLIPPED != 0) {
            Some(r) => target.clip.intersect_rect(&dctx.rect_rounded(r.left, r.top, r.right, r.bottom)),
            None => target.clip.clone(),
        };
        let color = dctx.text_color();
        let mut blend = |x: i32, y: i32, alpha: u8| {
            if alpha == 0 || !clip.contains(x, y) {
                return;
            }
            let value = if !run.font.antialias || alpha == 255 {
                if !run.font.antialias && alpha < 128 {
                    return;
                }
                color
            } else {
                let Some(under) = target.surface.get(x, y) else { return };
                let a = alpha as u32;
                let mix = |shift: u32| ((((color >> shift) & 0xFF) * a + ((under >> shift) & 0xFF) * (255 - a) + 127) / 255) << shift;
                mix(16) | mix(8) | mix(0)
            };
            target.surface.put(x, y, value);
        };
        // The glyphs, from the surface's corner: their pixels, or what
        // their outlines cover.
        match &run.pixels {
            Some(pixels) => pixels.iter().for_each(|&(x, y, alpha)| blend(x + ox, y + oy, alpha)),
            None => each_coverage(&run.contours, |x, y, alpha| blend(x + ox, y + oy, alpha)),
        }
        // Underline and strikeout, along an upright run.
        if let Some((l, _, r, _, baseline)) = run.cell {
            let font = &run.font;
            let post = font.data.table(b"post");
            let mut lines = Vec::new();
            // (In device pixels: the font's size there.)
            let sy = |v: f32| (v * font.scale()).round() as i32;
            if font.underline {
                let position = post.map_or(-(font.upem() / 10.0), |t| be16(t, 8) as i16 as f32);
                let size = post.map_or(font.upem() / 20.0, |t| be16(t, 10) as i16 as f32);
                lines.push((-sy(position), sy(size).max(1)));
            }
            if font.strike {
                lines.push((-sy(font.os2(28) as i16 as f32), sy(font.os2(26) as i16 as f32).max(1)));
            }
            for (offset, size) in lines {
                // (Upside down, `device_flip`: the upright rows mirrored
                // about the baseline's pixel edge, above it.)
                let top = if run.flipped { baseline - offset - size } else { baseline + offset };
                for y in top..top + size {
                    for x in l..r {
                        blend(x + ox, y + oy, 255);
                    }
                }
            }
        }
    });
    if let Some(end) = run.end {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.pos = end;
        }
    }
    1
}

/// Each pixel the outlines (device units, y down) cover, with how much
/// of it (0 to 255).
pub fn each_coverage(contours: &[Vec<(f32, f32, bool)>], mut pixel: impl FnMut(i32, i32, u8)) {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y, _) in contours.iter().flatten() {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    if !(x0 <= x1 && x1 - x0 < 8192.0 && y1 - y0 < 4096.0) {
        return;
    }
    let (left, top) = (x0.floor() as i32, y0.floor() as i32);
    let (w, h) = ((x1.ceil() as i32 - left + 1) as usize, (y1.ceil() as i32 - top + 1) as usize);
    let shifted: Vec<Vec<(f32, f32, bool)>> = contours.iter().map(|c| c.iter().map(|&(x, y, on)| (x - left as f32, y - top as f32, on)).collect()).collect();
    let coverage = crate::win32::fonts::coverage(&shifted, w, h);
    for row in 0..h {
        for col in 0..w {
            pixel(left + col as i32, top + row as i32, coverage[row * w + col]);
        }
    }
}

/// A grid-fitted outline's contours in pixels (y up, from the glyph's
/// origin).
pub fn fitted_contours(outline: &crate::win32::tthint::Outline) -> Vec<Vec<(f32, f32, bool)>> {
    outline.contours().into_iter().map(|contour| contour.into_iter().map(|(x, y, on)| (x as f32 / 64.0, y as f32 / 64.0, on)).collect()).collect()
}

/// A glyph's outline in font units (y up). The missing glyph (0), drawn
/// for a character no font has, is a box where the font leaves it empty
/// (Selawik's, Segoe UI's stand-in, is): Windows draws Segoe UI's as a
/// box, never as nothing or '?' (#708).
pub fn outline_or_box(font: &Font, glyph: u16) -> Vec<Vec<(f32, f32, bool)>> {
    let contours = font.data.outline(glyph);
    if glyph != 0 || !contours.is_empty() {
        return contours;
    }
    let upem = font.upem();
    let advance = match f32::from(font.data.horizontal(0).0) {
        a if a > 0.0 => a,
        _ => upem / 2.0,
    };
    let (left, right, bottom, top) = (advance * 0.12, advance * 0.88, 0.0, upem * 0.7);
    // A line of at least a pixel.
    let stroke = (upem / 16.0).max(upem / font.ppem.max(1.0));
    let (l, r, b, t) = (left + stroke, right - stroke, bottom + stroke, top - stroke);
    // Outside clockwise, the hole the other way.
    vec![
        vec![(left, bottom, true), (left, top, true), (right, top, true), (right, bottom, true)],
        vec![(l, b, true), (r, b, true), (r, t, true), (l, t, true)],
    ]
}

/// A glyph's outline on the device, upright and unscaled by any
/// transform: its origin on the baseline at (x, baseline), emboldened as
/// the font asks.
pub fn glyph_at(font: &Font, glyph: u16, x: f32, baseline: f32) -> Vec<Vec<(f32, f32, bool)>> {
    let m = font.matrix(true);
    let contours: Vec<Vec<(f32, f32, bool)>> = match font.fitted(glyph) {
        Some(outline) => fitted_contours(&outline).into_iter().map(|contour| contour.into_iter().map(|(u, v, on)| (x + u, baseline - v, on)).collect()).collect(),
        None => outline_or_box(font, glyph)
            .into_iter()
            .map(|contour| {
                contour
                    .into_iter()
                    .map(|(u, v, on)| {
                        let (mx, my) = apply(m, u, v);
                        (x + mx, baseline - my, on)
                    })
                    .collect()
            })
            .collect(),
    };
    if font.bold {
        embolden(contours, (1.0, 0.0))
    } else {
        contours
    }
}

// ── The API ──────────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "AddFontResourceA" | "AddFontResourceW" | "RemoveFontResourceA" | "RemoveFontResourceW" | "RemoveFontMemResourceEx" | "GetFontLanguageInfo" => 1,
        "GetOutlineTextMetricsA" | "GetOutlineTextMetricsW" | "GetKerningPairsA" | "GetKerningPairsW" | "GetKerningPairs" | "AddFontResourceExA"
        | "AddFontResourceExW" | "RemoveFontResourceExA" | "RemoveFontResourceExW" => 3,
        "GetCharABCWidthsFloatA" | "GetCharABCWidthsFloatW" | "GetCharWidthFloatA" | "GetCharWidthFloatW" | "AddFontMemResourceEx"
        | "GetTextExtentPointI" => 4,
        "GetFontData" | "GetCharWidthI" | "GetCharABCWidthsI" | "GetGlyphIndicesA" | "GetGlyphIndicesW" => 5,
        "GetGlyphOutlineA" | "GetGlyphOutlineW" | "GetGlyphOutline" | "GetTextExtentExPointI" => 7,
        _ => return None,
    })
}

fn read_u16s(memory: &mut dyn GuestMemory, va: u32, count: u32) -> Vec<u16> {
    memory.read_bytes(va, count.min(1 << 16) as usize * 2).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

/// The glyphs a call names: `count` indices at `va`, or from `first` on.
fn glyph_list(memory: &mut dyn GuestMemory, first: u32, count: u32, va: u32) -> Vec<u16> {
    if va != 0 {
        read_u16s(memory, va, count)
    } else {
        (0..count.min(1 << 16)).map(|i| (first + i) as u16).collect()
    }
}

/// A character code of an A or W function as Unicode.
fn code_point(code: u32, wide: bool) -> u32 {
    if wide || code > 0xFF {
        code
    } else {
        unicode::ansi_to_wide(&[code as u8])[0] as u32
    }
}

fn text_arg(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> String {
    if va == 0 {
        String::new()
    } else if wide {
        String::from_utf16_lossy(&unicode::read_wstr(memory, va))
    } else {
        unicode::ansi_to_string(&crate::win32::read_ansi(memory, va, 520))
    }
}

/// Add a font file's faces (AddFontResourceEx).
fn add_file(ctx: &ApiContext, name: &str, flags: u32) -> u32 {
    let mut candidates = vec![name.to_string()];
    if !name.contains('\\') && !name.contains('/') && !name.contains(':') {
        candidates.push(format!("C:\\WINDOWS\\FONTS\\{name}"));
    }
    let Some(bytes) = candidates.iter().find_map(|c| crate::win32::crt::host_path_in(ctx, unicode::string_to_ansi(c).as_slice()).and_then(|p| std::fs::read(p).ok())) else {
        return 0;
    };
    let faces = parse_faces(bytes);
    let count = faces.len() as u32;
    if count > 0 {
        ctx.shared.borrow_mut().ttfont.add_file_faces(name, flags & FR_NOT_ENUM == 0, faces);
    }
    count
}

/// TrueType families for EnumFontFamilies beyond its own list: the
/// enumerable fonts the program added, and (asked for by its lower-case
/// name) any family OTW has.
pub fn more_families(ctx: &ApiContext, filter: Option<&[u8]>) -> Vec<Vec<u8>> {
    let shared = ctx.shared.borrow();
    let mut out: Vec<Vec<u8>> = Vec::new();
    for private in shared.ttfont.private.iter().filter(|p| p.enumerable) {
        for (face, _) in &private.faces {
            let name = unicode::string_to_ansi(&face.win_family);
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    if let Some(filter) = filter {
        let wanted = unicode::ansi_to_string(filter);
        let db = fonts::db();
        let found = db
            .faces
            .iter()
            .map(|f| &f.win_family)
            .find(|n| n.eq_ignore_ascii_case(&wanted))
            .or_else(|| db.family_index(&wanted).map(|f| &db.families[f].name));
        if let Some(name) = found {
            out.push(unicode::string_to_ansi(name));
        }
    }
    out
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let wide = !name.ends_with('A');
    let value = match name {
        "AddFontResourceA" | "AddFontResourceW" | "AddFontResourceExA" | "AddFontResourceExW" => {
            let file = text_arg(memory, args[0], wide);
            let flags = if name.contains("Ex") { args[1] } else { 0 };
            add_file(ctx, &file, flags)
        }
        "RemoveFontResourceA" | "RemoveFontResourceW" | "RemoveFontResourceExA" | "RemoveFontResourceExW" => {
            let file = text_arg(memory, args[0], wide);
            let mut shared = ctx.shared.borrow_mut();
            let before = shared.ttfont.private.len();
            shared.ttfont.private.retain(|p| !p.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(&file)));
            u32::from(shared.ttfont.private.len() < before)
        }
        "AddFontMemResourceEx" => {
            let (va, size, installed) = (args[0], args[1], args[3]);
            let bytes = if va == 0 || size == 0 || size > 64 << 20 { None } else { memory.read_bytes(va, size as usize) };
            let faces = bytes.map(parse_faces).unwrap_or_default();
            if faces.is_empty() || installed == 0 {
                0
            } else {
                let _ = memory.write_u32(installed, faces.len() as u32);
                let mut shared = ctx.shared.borrow_mut();
                shared.ttfont.next += 1;
                let handle = 0x7F00_0000 | shared.ttfont.next;
                // Not enumerable, as on Windows.
                shared.ttfont.private.push(Private { handle, name: None, enumerable: false, faces });
                handle
            }
        }
        "RemoveFontMemResourceEx" => {
            let mut shared = ctx.shared.borrow_mut();
            let before = shared.ttfont.private.len();
            shared.ttfont.private.retain(|p| args[0] == 0 || p.handle != args[0]);
            u32::from(args[0] != 0 && shared.ttfont.private.len() < before)
        }
        "GetFontLanguageInfo" => match dc_font(ctx, args[0]).filter(|_| is_truetype(ctx, args[0])) {
            Some((font, attrs)) => {
                let charset = ctx.shared.borrow().gdi.font(attrs.font).charset;
                font_language_info(font.data.table(b"kern").is_some(), charset)
            }
            // A raster font: nothing (the System font on Windows: 0).
            None => 0,
        },
        _ => {
            let Some((font, attrs)) = dc_font(ctx, args[0]) else {
                return Some(ApiOutcome::new(if name.starts_with("GetGlyphOutline") || name == "GetFontData" { GDI_ERROR } else { 0 }, count));
            };
            let bitmap = (!is_truetype(ctx, args[0])).then(|| ctx.shared.borrow().gdi.dc_font(&attrs));
            match (&bitmap, name) {
                (Some(face), "GetCharWidthI" | "GetCharABCWidthsI") => bitmap_widths(ctx, memory, args, face, name == "GetCharABCWidthsI"),
                _ => font_call(memory, name, args, &font, &attrs, wide, bitmap.as_ref()),
            }
        }
    };
    Some(ApiOutcome::new(value, count))
}

/// GetFontLanguageInfo of a TrueType font, as measured on Windows 10.0.26100
/// (#829, scripts/windows-oracle/uspprobe.c): FLI_GLYPHS, GCP_USEKERNING
/// when the font has a `kern` table (Tahoma, DejaVu Sans and Liberation
/// Sans: 0x40008; Carlito, Caladea and MS Shell Dlg, which kern in GPOS or
/// not at all: 0x40000), and for a font asked for in HEBREW_CHARSET or
/// ARABIC_CHARSET the language pack's GCP_REORDER, GCP_GLYPHSHAPE,
/// GCP_LIGATE, GCP_DIACRITIC and GCP_KASHIDA too (Tahoma in
/// HEBREW_CHARSET: 0x4053A).
pub fn font_language_info(kern_table: bool, charset: u8) -> u32 {
    const FLI_GLYPHS: u32 = 0x0004_0000;
    const GCP_USEKERNING: u32 = 0x0008;
    const COMPLEX: u32 = 0x0002 | 0x0010 | 0x0020 | 0x0100 | 0x0400;
    let mut info = FLI_GLYPHS;
    if kern_table {
        info |= GCP_USEKERNING;
    }
    if matches!(charset, 177 | 178) {
        info |= COMPLEX | GCP_USEKERNING;
    }
    info
}

/// Copy `bytes` to a buffer of `size` at `va` the GetGlyphOutline way:
/// no buffer asks the size; a short one fails.
fn copy_out(memory: &mut dyn GuestMemory, va: u32, size: u32, bytes: &[u8]) -> u32 {
    if va == 0 || size == 0 {
        bytes.len() as u32
    } else if (size as usize) < bytes.len() {
        GDI_ERROR
    } else {
        let _ = memory.write_bytes(va, bytes);
        bytes.len() as u32
    }
}

fn font_call(memory: &mut dyn GuestMemory, name: &str, args: &[u32], font: &Font, attrs: &DcAttrs, wide: bool, bitmap: Option<&LogFont>) -> u32 {
    match name {
        "GetFontData" => {
            let (table, offset, va, size) = (args[1], args[2] as usize, args[3], args[4]);
            let data = &font.data.data;
            let bytes: &[u8] = match table {
                0 | 0x6663_7474 => data,
                tag => match font.data.table(&tag.to_le_bytes()) {
                    Some(t) => t,
                    None => return GDI_ERROR,
                },
            };
            if offset > bytes.len() {
                return GDI_ERROR;
            }
            let rest = &bytes[offset..];
            if va == 0 || size == 0 {
                return rest.len() as u32;
            }
            let n = rest.len().min(size as usize);
            let _ = memory.write_bytes(va, &rest[..n]);
            n as u32
        }
        "GetGlyphOutlineA" | "GetGlyphOutlineW" | "GetGlyphOutline" => {
            let (code, format, gm_va, size, va, mat_va) = (args[1], args[2], args[3], args[4], args[5], args[6]);
            if mat_va == 0 || gm_va == 0 {
                return GDI_ERROR;
            }
            let Some(mat) = memory.read_bytes(mat_va, 16) else { return GDI_ERROR };
            let fixed = |i: usize| i32::from_le_bytes([mat[i * 4], mat[i * 4 + 1], mat[i * 4 + 2], mat[i * 4 + 3]]) as f32 / 65536.0;
            let mat2 = [fixed(0), fixed(1), fixed(2), fixed(3)];
            // (A font made on a scaled DC's device has the world
            // transform's scale in its size already, and one that only
            // scales or flips is made there: its flips mirror the glyph
            // after the MAT2, `device_flip`.)
            let flip = device_flip(attrs);
            let flips = flip.0 || flip.1;
            let identity = mat2 == [1.0, 0.0, 0.0, 1.0];
            let extra = match world_up(attrs) {
                _ if font.turn != Turn::Upright => mul(mat2, font.turned_extra(attrs)),
                Some(world) if !font.scaled() && !flips && (world[1] != 0.0 || world[2] != 0.0) => mul(mat2, world),
                _ if flips && !identity => mul(mat2, [if flip.0 { -1.0 } else { 1.0 }, 0.0, 0.0, if flip.1 { -1.0 } else { 1.0 }]),
                _ => mat2,
            };
            let glyph = if format & GGO_GLYPH_INDEX != 0 { code as u16 } else { font.glyph(code_point(code, wide)) };
            let kind = format & !(GGO_GLYPH_INDEX | GGO_UNHINTED);
            // GGO_BITMAP's box is the black-and-white bitmap's and the
            // outline (GGO_NATIVE, GGO_BEZIER) the one fitted for it; a
            // grey bitmap's box is its own; GGO_METRICS' the font's.
            let parts = match kind {
                GGO_BITMAP | GGO_NATIVE | GGO_BEZIER => 1,
                GGO_GRAY2_BITMAP => 2,
                GGO_GRAY4_BITMAP => 4,
                GGO_GRAY8_BITMAP => 8,
                _ => font.parts(),
            };
            let metrics = font.glyph_metrics_as(glyph, Some(extra), true, parts, format & GGO_UNHINTED == 0);
            // (The upright glyph's box and pixels mirrored: 'W' of DejaVu
            // Sans at -16 under a world transform of (2, -1) is (2, 1)'s
            // 30 by 12 from (1, 12) mirrored to (1, 0); under (-2, 1) from
            // (-31, 12), advancing -32; hfont1254.c, #1354.)
            let metrics = if flips && identity { metrics.mirrored(flip.0, flip.1) } else { metrics };
            let result = match kind {
                GGO_METRICS => 1,
                // The size first, without drawing: the program's MAT2 and
                // lfWidth scale the black box to any size (#350). A box
                // past a surface's pixels is GDI_ERROR.
                GGO_BITMAP | GGO_GRAY2_BITMAP..=GGO_GRAY8_BITMAP => {
                    let need = metrics.bitmap_size(kind);
                    let (w, h) = metrics.black;
                    if !crate::win32::gfx::surface_fits(w.min(i32::MAX as u32) as i32, h.min(i32::MAX as u32) as i32) || need > u32::MAX as usize {
                        GDI_ERROR
                    } else if va == 0 || size == 0 {
                        need as u32
                    } else if (size as usize) < need {
                        GDI_ERROR
                    } else {
                        copy_out(memory, va, size, &metrics.bitmap(kind))
                    }
                }
                GGO_NATIVE | GGO_BEZIER => copy_out(memory, va, size, &metrics.native(kind == GGO_BEZIER)),
                _ => return GDI_ERROR,
            };
            if result != GDI_ERROR {
                let _ = memory.write_bytes(gm_va, &metrics.bytes());
            }
            result
        }
        "GetCharWidthI" => {
            let glyphs = glyph_list(memory, args[1], args[2], args[3]);
            let out: Vec<u8> = glyphs.iter().flat_map(|&g| font.advance(g).to_le_bytes()).collect();
            u32::from(args[4] != 0 && memory.write_bytes(args[4], &out).is_some())
        }
        "GetCharABCWidthsI" => {
            let glyphs = glyph_list(memory, args[1], args[2], args[3]);
            let mut out = Vec::with_capacity(glyphs.len() * 12);
            for &g in &glyphs {
                let (a, b, c) = font.abc(g);
                out.extend_from_slice(&a.to_le_bytes());
                out.extend_from_slice(&b.to_le_bytes());
                out.extend_from_slice(&c.to_le_bytes());
            }
            u32::from(args[4] != 0 && memory.write_bytes(args[4], &out).is_some())
        }
        "GetCharABCWidthsFloatA" | "GetCharABCWidthsFloatW" | "GetCharWidthFloatA" | "GetCharWidthFloatW" => {
            let (first, last, va) = (args[1], args[2], args[3]);
            if last < first || va == 0 || last - first > 0xFFFF {
                return 0;
            }
            let mut out = Vec::new();
            for code in first..=last {
                let glyph = font.glyph(code_point(code, wide));
                if name.starts_with("GetCharWidth") {
                    out.extend_from_slice(&(font.advance(glyph) as f32).to_le_bytes());
                } else {
                    let (a, b, c) = font.abc(glyph);
                    for v in [a as f32, b as f32, c as f32] {
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
            }
            u32::from(memory.write_bytes(va, &out).is_some())
        }
        "GetOutlineTextMetricsA" | "GetOutlineTextMetricsW" => {
            let bytes = font.outline_text_metrics(wide, memory.ptr_size() == 8);
            let (size, va) = (args[1], args[2]);
            if va == 0 {
                bytes.len() as u32
            } else {
                let n = bytes.len().min(size as usize);
                let _ = memory.write_bytes(va, &bytes[..n]);
                n as u32
            }
        }
        "GetKerningPairsA" | "GetKerningPairsW" | "GetKerningPairs" => {
            let pairs = font.kerning_pairs(wide);
            let (wanted, va) = (args[1], args[2]);
            if va == 0 || wanted == 0 {
                return pairs.len() as u32;
            }
            let n = pairs.len().min(wanted as usize);
            let mut out = Vec::with_capacity(n * 8);
            for &(a, b, amount) in &pairs[..n] {
                out.extend_from_slice(&a.to_le_bytes());
                out.extend_from_slice(&b.to_le_bytes());
                out.extend_from_slice(&amount.to_le_bytes());
            }
            let _ = memory.write_bytes(va, &out);
            n as u32
        }
        "GetGlyphIndicesA" | "GetGlyphIndicesW" => {
            let (text, count, out_va, flags) = (args[1], args[2].min(1 << 16), args[3], args[4]);
            let codes: Vec<u32> = if wide {
                read_u16s(memory, text, count).into_iter().map(u32::from).collect()
            } else {
                unicode::ansi_to_wide(&memory.read_bytes(text, count as usize).unwrap_or_default()).into_iter().map(u32::from).collect()
            };
            // A bitmap face's glyphs are its bytes (Windows, #852, run
            // 50334625634, System font: "abc" 97 98 99, and with
            // GGI_MARK_NONEXISTING_GLYPHS "a zhe b" 97 65535 98).
            let out: Vec<u8> = codes
                .iter()
                .flat_map(|&c| {
                    let g = match bitmap {
                        Some(face) => bitmap_glyph_index(face, c, flags & 1 != 0),
                        None => font.glyph(c),
                    };
                    // GGI_MARK_NONEXISTING_GLYPHS.
                    (if g == 0 && flags & 1 != 0 { 0xFFFF } else { g }).to_le_bytes()
                })
                .collect();
            if out_va == 0 || memory.write_bytes(out_va, &out).is_none() {
                GDI_ERROR
            } else {
                codes.len() as u32
            }
        }
        "GetTextExtentPointI" | "GetTextExtentExPointI" => {
            let (glyph_va, n) = (args[1], args[2]);
            let glyphs = read_u16s(memory, glyph_va, n);
            let tm = font.text_metrics();
            let mut width = 0;
            let mut extents = Vec::new();
            let (max, fit_va, dx_va, size_va) = if name == "GetTextExtentPointI" { (i32::MAX, 0, 0, args[3]) } else { (args[3] as i32, args[4], args[5], args[6]) };
            let mut fit = 0u32;
            let pixels: Vec<i32> = glyphs.iter().map(|&g| font.device_sixteenths(g)).collect();
            for advance in font.logical_advances(&pixels) {
                width += advance;
                extents.push(width);
                if width <= max || fit_va == 0 {
                    fit += 1;
                }
            }
            if fit_va != 0 {
                let _ = memory.write_u32(fit_va, fit);
            }
            if dx_va != 0 {
                let out: Vec<u8> = extents.iter().flat_map(|v| v.to_le_bytes()).collect();
                let _ = memory.write_bytes(dx_va, &out);
            }
            if size_va == 0 {
                return 0;
            }
            let _ = memory.write_u32(size_va, width as u32);
            let _ = memory.write_u32(size_va + 4, if glyphs.is_empty() { 0 } else { tm.height } as u32);
            1
        }
        _ => 0,
    }
}

/// Whether wide text is past what GDI's bitmap faces draw (Latin-1):
/// such text is drawn and measured with the TrueType font.
pub fn beyond_bitmap(units: &[u16]) -> bool {
    units.iter().any(|&u| u > 0xFF)
}

/// Whether wide text on a bitmap face's DC goes the wide way
/// (`gdi::mixed`): it is past the face (`beyond_bitmap`), or its
/// paragraph is right to left (`rtl`: ETO_RTLREADING, the DC's
/// TA_RTLREADING, DT_RTLREADING) and may be ordered differently
/// (`lpk::rtl_paragraph_reorders`; #817: Windows draws "abc." as ".abc"
/// on the System font too, run 50312675457).
pub fn bitmap_goes_wide(units: &[u16], rtl: bool) -> bool {
    beyond_bitmap(units) || (rtl && lpk::rtl_paragraph_reorders(units))
}

/// Whether the language pack orders `units` on the DC as a
/// right-to-left paragraph: `flag` (ETO_RTLREADING, DT_RTLREADING) or
/// the DC's TA_RTLREADING, and not plain text on a mirrored DC, whose
/// paragraph is `gdi::rtlrun`'s (#843).
fn dc_reads_rtl(ctx: &ApiContext, hdc: u32, flag: bool, units: &[u16]) -> bool {
    let shared = ctx.shared.borrow();
    let Some(dc) = shared.gdi.dcs.get(&hdc) else { return false };
    gdi::rtlrun::reading(dc.attrs.mirrored(), flag || dc.attrs.text_align & lpk::TA_RTLREADING != 0, units)
}

/// DrawText's DT_RTLREADING (`format`) as the language pack sees it for
/// `units` on the DC. The DC's TA_RTLREADING is not DrawText's.
fn dc_reads_rtl_draw_text(ctx: &ApiContext, hdc: u32, format: u32, units: &[u16]) -> bool {
    let mirrored = ctx.shared.borrow().gdi.dcs.get(&hdc).is_some_and(|dc| dc.attrs.mirrored());
    gdi::rtlrun::reading(mirrored, format & 0x2_0000 != 0, units)
}

/// Whether the DC's font names a TrueType family (`names_truetype`):
/// GDI measures and draws its text by character as TrueType.
pub fn is_truetype(ctx: &ApiContext, hdc: u32) -> bool {
    let shared = ctx.shared.borrow();
    let Some(dc) = shared.gdi.dcs.get(&hdc) else { return false };
    names_truetype(fonts::db(), &shared.ttfont, &shared.gdi.font(dc.attrs.font))
}

/// GetGlyphIndices on a bitmap face: the character's byte in the code
/// page (`gdi::mixed::bitmap_glyph`), for a character the face lacks
/// GDI's default character, the low byte of its default glyph (on
/// Windows, #1442: U+2591 129 in MS Sans Serif, 32 and 31 in Terminal's
/// 12 and 18 pixel strikes), or with GGI_MARK_NONEXISTING_GLYPHS 0xFFFF.
pub fn bitmap_glyph_index(font: &LogFont, code: u32, mark: bool) -> u16 {
    gdi::mixed::bitmap_glyph(font, code).filter(|&g| g <= u16::from(gdi::mixed::bitmap_last(font))).unwrap_or(if mark { 0xFFFF } else { gdi::mixed::bitmap_default(font) & 0xFF })
}

/// GetCharWidthI and GetCharABCWidthsI on a bitmap face: each glyph's
/// character's advance in the face as realized on the DC, no overhangs
/// (on Windows A and C were 0 throughout, and a glyph of 256 or more
/// is the default character's width, #1442).
fn bitmap_widths(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], font: &LogFont, abc: bool) -> u32 {
    let Some(face) = gdi::mixed::raster_on_dc(ctx, args[0]) else { return 0 };
    let chars: Vec<u16> = glyph_list(memory, args[1], args[2], args[3]).into_iter().map(|g| gdi::mixed::bitmap_drawn_char(font, g)).collect();
    let widths = gdi::mixed::each_advance_in(ctx, &face, &chars);
    let out: Vec<u8> = widths.iter().flat_map(|&w| if abc { vec![0, w, 0] } else { vec![w] }).flat_map(i32::to_le_bytes).collect();
    u32::from(args[4] != 0 && memory.write_bytes(args[4], &out).is_some())
}

/// The DC's TrueType font when its LOGFONT names a TrueType family.
pub fn truetype_dc(ctx: &ApiContext, hdc: u32) -> Option<(Font, DcAttrs)> {
    if !is_truetype(ctx, hdc) {
        return None;
    }
    dc_font(ctx, hdc)
}

/// Text by character as the DC's font and the fonts linked to it lay it
/// out: each code unit's advance (with SetTextCharacterExtra's space; the
/// second of a surrogate pair adds nothing, as GetTextExtentExPoint
/// reports them).
/// A line with a complex script (`lpk`) takes its clusters' logical
/// widths, as the language pack measures it.
pub fn unit_advances(linked: &Linked, attrs: &DcAttrs, text: &[u16]) -> Vec<i32> {
    let units = text.len();
    if let Some(line) = shaped_line(linked, attrs, text, 0, None) {
        return line.widths;
    }
    let mut advances = vec![0; units];
    // (On a scaled DC the device font's, scaled back as the line goes:
    // `Font::logical_advances`.)
    let pixels: Vec<i32> = linked.glyphs.iter().map(|g| if g.visible { linked.fonts[g.font].device_sixteenths(g.glyph) } else { 0 }).collect();
    let logical = linked.fonts[0].logical_advances(&pixels);
    for ((g, &start), advance) in linked.glyphs.iter().zip(&linked.starts).zip(logical) {
        advances[start] = if g.visible { advance + attrs.char_extra } else { 0 };
    }
    advances
}

/// The width of a line of text in a GDI font, as TextOutW draws it on a
/// DC with that font: in its TrueType font and the fonts linked to it,
/// or in its bitmap face (with TrueType for what that lacks,
/// `gdi::mixed`). A control's labels are measured so.
pub fn font_text_width(ctx: &ApiContext, handle: u32, units: &[u16]) -> i32 {
    let (lf, font) = {
        let shared = ctx.shared.borrow();
        (shared.gdi.font(handle), handle_font(&shared, handle))
    };
    if let Some(font) = font {
        let linked = link_with(ctx, &lf, &font, units, false);
        return unit_advances(&linked, &DcAttrs::default(), units).iter().sum();
    }
    let face = lf.face();
    if beyond_bitmap(units) {
        return gdi::mixed::layout(ctx, face, &lf, 0, units).width();
    }
    face.text_width(&unicode::wide_to_ansi(units))
}

/// A line of a control's UTF-16 text in one of OTW's bitmap faces, laid
/// out before the control paints (laying it out reads the font state a
/// painter holds borrowed): the face's bytes when it has every character,
/// else the face with what it lacks linked per character (`gdi::mixed`),
/// as TextOutW draws it (#717).
pub enum FaceLine {
    Bytes(Vec<u8>),
    Mixed(gdi::mixed::Mixed),
}

impl FaceLine {
    /// `units` in `face`.
    pub fn new(ctx: &ApiContext, face: &crate::win32::gfx::FontFace, units: &[u16]) -> Self {
        if !beyond_bitmap(units) {
            return Self::Bytes(unicode::wide_to_ansi(units));
        }
        Self::Mixed(gdi::mixed::layout(ctx, face, &Self::logfont(face), 0, units))
    }

    /// `new` by code holding the process's state (a window's frame,
    /// painted under its lock: its caption, #727).
    pub fn new_in(shared: &crate::win32::SharedState, face: &crate::win32::gfx::FontFace, units: &[u16]) -> Self {
        if !beyond_bitmap(units) {
            return Self::Bytes(unicode::wide_to_ansi(units));
        }
        Self::Mixed(gdi::mixed::layout_in(shared, face, &Self::logfont(face), 0, units))
    }

    fn logfont(face: &crate::win32::gfx::FontFace) -> LogFont {
        LogFont { height: face.height, width: 0, escapement: 0, weight: if face.bold { 700 } else { 400 }, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: Vec::new() }
    }

    /// Its width in `face` (what it was laid out in).
    pub fn width(&self, face: &crate::win32::gfx::FontFace) -> i32 {
        match self {
            Self::Bytes(bytes) => face.text_width(bytes),
            Self::Mixed(mixed) => mixed.width(),
        }
    }
}

/// The width of a control's UTF-16 text in TrueType `font` (its
/// handle `handle`): each character's advance when the font has them all
/// (no shared state read), else with the fonts linked to it, as
/// GetTextExtentPoint32W measures it (#717).
pub fn truetype_text_width(ctx: &ApiContext, handle: u32, font: &Font, units: &[u16]) -> i32 {
    let points = fontlink::code_points(units);
    if points.iter().all(|&(_, code)| font.glyph(code) != 0) {
        return points.iter().map(|&(_, code)| font.char_advance(code)).sum();
    }
    font_text_width(ctx, handle, units)
}

/// The TrueType font a GDI font handle's LOGFONT names
/// (`names_truetype`), for a control drawing in it; None when the font
/// keeps OTW's bitmap faces.
pub fn handle_font(shared: &crate::win32::SharedState, handle: u32) -> Option<Font> {
    let lf = shared.gdi.font(handle);
    if !names_truetype(fonts::db(), &shared.ttfont, &lf) {
        return None;
    }
    Font::realize(&shared.ttfont, &lf)
}

impl Font {
    /// A character's advance, as GetTextExtentPoint32 adds it up.
    pub fn char_advance(&self, code: u32) -> i32 {
        self.advance(self.glyph(code))
    }

    /// The width of text in the process's code page, as
    /// GetTextExtentPoint32A measures it in this font.
    pub fn ansi_width(&self, bytes: &[u8]) -> i32 {
        unicode::ansi_to_wide(bytes).iter().map(|&u| self.char_advance(u as u32)).sum()
    }
}

/// Text drawn in the TrueType font selected into a DC, its top-left at
/// (x, y), in a colour (COLORREF) on a transparent background: a control
/// drawing its text as ExtTextOut would. The DC's colour, background mode
/// and alignment are as they were afterwards.
pub fn draw_text_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], color: u32) {
    draw_text_in(ctx, memory, hdc, x, y, units, color, None);
}

/// `draw_text_at`, clipped to a rectangle (ExtTextOut's ETO_CLIPPED) when
/// one is given: a control's text cut at its cell, a column of a list.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], color: u32, clip: Option<crate::win32::gfx::Rect>) {
    let saved = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(dc) = shared.gdi.dcs.get_mut(&hdc) else { return };
        let saved = (dc.attrs.text_color, dc.attrs.bk_mode, dc.attrs.text_align);
        dc.attrs.text_color = color;
        dc.attrs.bk_mode = 1;
        dc.attrs.text_align = 0;
        (saved, dc.attrs.clone())
    };
    let ((color, mode, align), attrs) = saved;
    // (On a mirrored DC at the exact mirror image, as DrawText puts a
    // control's text there: #828.)
    let x = x + gdi::mirror::draw_text_shift(&attrs);
    if is_truetype(ctx, hdc) {
        let options = if clip.is_some() { ETO_CLIPPED } else { 0 };
        text_out(ctx, memory, hdc, &attrs, x, y, options, clip, units, None);
    } else {
        // A bitmap face, with TrueType for what it lacks (`gdi::mixed`).
        gdi::text_line(ctx, memory, hdc, x, y, units, clip);
    }
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.text_color = color;
        dc.attrs.bk_mode = mode;
        dc.attrs.text_align = align;
    }
}

/// The advances of text by character in the DC's font and the fonts
/// linked to it, and the font's height; None without a TrueType font.
pub fn linked_advances(ctx: &ApiContext, hdc: u32, units: &[u16]) -> Option<(Vec<i32>, i32)> {
    let (font, attrs) = dc_font(ctx, hdc)?;
    let linked = link_on_dc(ctx, &attrs, &font, units);
    Some((unit_advances(&linked, &attrs, units), font.text_metrics().height))
}

/// Each code unit's advance and the cell height of text as TextOut
/// draws it on the DC: in its TrueType font and the fonts linked to it,
/// or (wide text past what the bitmap faces have) in its bitmap face with
/// TrueType for the rest (`gdi::mixed`); None for text the bitmap face
/// draws alone, which `gdi` measures.
pub fn wide_advances(ctx: &ApiContext, hdc: u32, units: &[u16], wide: bool) -> Option<(Vec<i32>, i32)> {
    if is_truetype(ctx, hdc) {
        return linked_advances(ctx, hdc, units);
    }
    if !wide || !beyond_bitmap(units) {
        return None;
    }
    gdi::mixed::advances_on_dc(ctx, hdc, units)
}

/// `wide_advances` as GDI's own text extents measure a line: in a raster
/// font, a line GDI does not link has the default character's advance
/// for each character the face lacks (`gdi::mixed::gdi_links`, #1290).
fn gdi_wide_advances(ctx: &ApiContext, hdc: u32, units: &[u16], wide: bool) -> Option<(Vec<i32>, i32)> {
    if wide && beyond_bitmap(units) && !is_truetype(ctx, hdc) {
        return gdi::mixed::gdi_advances_on_dc(ctx, hdc, units);
    }
    wide_advances(ctx, hdc, units, wide)
}

/// The width of wide text on a DC, as GetTextExtentPoint32W measures it
/// and TextOutW draws it.
pub fn wide_text_width(ctx: &ApiContext, hdc: u32, units: &[u16]) -> i32 {
    match wide_advances(ctx, hdc, units, true) {
        Some((advances, _)) => advances.iter().sum(),
        None => gdi::text_extent(ctx, hdc, &unicode::wide_to_ansi(units)).0,
    }
}

fn i32s(memory: &mut dyn GuestMemory, va: u32, count: usize) -> Vec<i32> {
    memory.read_bytes(va, count * 4).unwrap_or_default().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

/// A string argument of an A or W text function as UTF-16.
fn text_units(memory: &mut dyn GuestMemory, va: u32, length: u32, wide: bool) -> Vec<u16> {
    if wide {
        read_u16s(memory, va, length.min(8192))
    } else {
        unicode::ansi_to_wide(&memory.read_bytes(va, length.min(8192) as usize).unwrap_or_default())
    }
}

/// Each character of `first..=last` (of an A or W function) alone: its
/// glyph in the DC's font or a font linked to it.
fn char_range(ctx: &ApiContext, font: &Font, attrs: &DcAttrs, first: u32, last: u32, wide: bool) -> (Linked, Vec<usize>) {
    let mut units = Vec::new();
    let mut at = Vec::new();
    for code in first..=last {
        at.push(units.len());
        let code = code_point(code, wide);
        match char::from_u32(code) {
            Some(c) => units.extend(c.encode_utf16(&mut [0; 2]).iter()),
            None => units.push(code as u16),
        }
    }
    let linked = link_on_dc(ctx, attrs, font, &units);
    // The glyph each character starts with.
    let glyph_of: Vec<usize> = at.iter().map(|&u| linked.starts.iter().position(|&s| s >= u).unwrap_or(0)).collect();
    (linked, glyph_of)
}

/// Text in a font naming a TrueType family (`truetype_dc`) — TextOut,
/// ExtTextOut, the text extents, GetTextMetrics, GetCharWidth(32) and
/// GetCharABCWidths, A and W — goes here, so that what is measured is
/// what is drawn; so do text by glyph index, and wide text GDI's bitmap
/// faces cannot draw (`beyond_bitmap`) in any font. The rest stays with
/// the bitmap faces.
pub fn intercept(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let wide = name.ends_with('W');
    match name {
        "ExtTextOutW" | "ExtTextOutA" if args.len() >= 8 => {
            let glyphs = args[3] & ETO_GLYPH_INDEX != 0;
            // A bitmap face's glyphs are bytes, drawn as their characters
            // (`gdi::mixed::bitmap_drawn_char`; on Windows ScriptTextOut's
            // pixels in every face, #1442), unshaped.
            if glyphs && !is_truetype(ctx, args[0]) {
                if let Some(face) = gdi::mixed::raster_on_dc(ctx, args[0]) {
                    let units: Vec<u16> = read_u16s(memory, args[5], args[6].min(8192)).into_iter().map(|g| gdi::mixed::bitmap_drawn_char(&face.font, g)).collect();
                    let pdy = args[3] & ETO_PDY != 0;
                    let dx = (args[7] != 0).then(|| i32s(memory, args[7], units.len() * if pdy { 2 } else { 1 }));
                    let rect = gdi::read_rect(memory, args[4]);
                    let options = (args[3] & !ETO_GLYPH_INDEX) | lpk::ETO_IGNORELANGUAGE;
                    return Some(ApiOutcome::new(gdi::mixed::gdi_text_out(ctx, memory, args[0], args[1] as i32, args[2] as i32, options, rect, &units, dx.as_deref()), 8));
                }
            }
            if !glyphs && !is_truetype(ctx, args[0]) {
                let units = read_u16s(memory, args[5], args[6].min(8192));
                let rtl = args[3] & (lpk::ETO_IGNORELANGUAGE | ETO_PDY) == 0 && dc_reads_rtl(ctx, args[0], args[3] & lpk::ETO_RTLREADING != 0, &units);
                if !wide || !bitmap_goes_wide(&units, rtl) {
                    return None;
                }
                // The bitmap face, and TrueType for what it lacks.
                // ETO_PDY's pairs: the x of each, and how far up the pen
                // moves after it (`mixed::laid_with_dx`).
                let pdy = args[3] & ETO_PDY != 0;
                let dx = (args[7] != 0).then(|| i32s(memory, args[7], units.len() * if pdy { 2 } else { 1 }));
                let rect = gdi::read_rect(memory, args[4]);
                return Some(ApiOutcome::new(gdi::mixed::gdi_text_out(ctx, memory, args[0], args[1] as i32, args[2] as i32, args[3], rect, &units, dx.as_deref()), 8));
            }
            dc_font(ctx, args[0])?;
            let value = if wide || glyphs { text_out_glyphs(ctx, memory, args) } else { text_out_ansi(ctx, memory, args) };
            Some(ApiOutcome::new(value, 8))
        }
        "TextOutW" | "TextOutA" if args.len() >= 5 => {
            if !is_truetype(ctx, args[0]) {
                let units = read_u16s(memory, args[3], args[4].min(8192));
                if !wide || !bitmap_goes_wide(&units, dc_reads_rtl(ctx, args[0], false, &units)) {
                    return None;
                }
                return Some(ApiOutcome::new(gdi::mixed::gdi_text_out(ctx, memory, args[0], args[1] as i32, args[2] as i32, 0, None, &units, None), 5));
            }
            dc_font(ctx, args[0])?;
            let ext = [args[0], args[1], args[2], 0, 0, args[3], args[4], 0];
            let value = if wide { text_out_glyphs(ctx, memory, &ext) } else { text_out_ansi(ctx, memory, &ext) };
            Some(ApiOutcome::new(value, 5))
        }
        // (dc, text, length, &size)
        "GetTextExtentPoint32W" | "GetTextExtentPointW" | "GetTextExtentPoint32A" | "GetTextExtentPointA" if args.len() >= 4 => {
            let units = text_units(memory, args[1], args[2], wide);
            let (advances, height) = gdi_wide_advances(ctx, args[0], &units, wide).map(|(a, h)| (a, if units.is_empty() { 0 } else { h }))?;
            let width: i32 = advances.iter().sum();
            let ok = args[3] != 0 && memory.write_u32(args[3], width as u32).is_some() && memory.write_u32(args[3] + 4, height as u32).is_some();
            Some(ApiOutcome::new(u32::from(ok), 4))
        }
        // (dc, text, length, max width, &fit, extents, &size)
        "GetTextExtentExPointW" | "GetTextExtentExPointA" if args.len() >= 7 => {
            let units = text_units(memory, args[1], args[2], wide);
            let (advances, height) = gdi_wide_advances(ctx, args[0], &units, wide).map(|(a, h)| (a, if units.is_empty() { 0 } else { h }))?;
            let mut extents = Vec::with_capacity(advances.len());
            let mut width = 0;
            for a in &advances {
                width += a;
                extents.push(width);
            }
            // With lpnFit the extents are written for the characters
            // that fit alone (Windows, #829, run 50315332375: with
            // nMaxExtent 0 it fits none and leaves alpDx as it was).
            let mut written = extents.len();
            if args[4] != 0 {
                let fit = extents.iter().take_while(|&&e| e <= args[3] as i32).count();
                let _ = memory.write_u32(args[4], fit as u32);
                written = fit;
            }
            if args[5] != 0 {
                let bytes: Vec<u8> = extents[..written].iter().flat_map(|e| e.to_le_bytes()).collect();
                let _ = memory.write_bytes(args[5], &bytes);
            }
            if args[6] != 0 {
                let _ = memory.write_u32(args[6], width as u32);
                let _ = memory.write_u32(args[6] + 4, height as u32);
            }
            Some(ApiOutcome::new(1, 7))
        }
        // (dc, &textmetric): OUTLINETEXTMETRIC's otmTextMetrics.
        "GetTextMetricsW" | "GetTextMetricsA" if args.len() >= 2 => {
            let (font, _) = truetype_dc(ctx, args[0])?;
            let tm = font.text_metrics();
            let bytes = if wide { tm.bytes_w() } else { tm.bytes_a() };
            Some(ApiOutcome::new(u32::from(args[1] != 0 && memory.write_bytes(args[1], &bytes).is_some()), 2))
        }
        // (dc, first, last, widths): each character's advance as text by
        // character draws it.
        "GetCharWidthW" | "GetCharWidthA" | "GetCharWidth32W" | "GetCharWidth32A" if args.len() >= 4 => {
            if wide && !is_truetype(ctx, args[0]) {
                return bitmap_char_widths(ctx, memory, args);
            }
            let (font, attrs) = truetype_dc(ctx, args[0])?;
            let (first, last, va) = (args[1], args[2], args[3]);
            if last < first || va == 0 || last - first > 0xFFFF {
                return Some(ApiOutcome::new(0, 4));
            }
            let (linked, glyph_of) = char_range(ctx, &font, &attrs, first, last, wide);
            let out: Vec<u8> = glyph_of
                .iter()
                .flat_map(|&k| {
                    let g = linked.glyphs[k];
                    (if g.visible { linked.fonts[g.font].advance(g.glyph) } else { 0 }).to_le_bytes()
                })
                .collect();
            Some(ApiOutcome::new(u32::from(memory.write_bytes(va, &out).is_some()), 4))
        }
        // (dc, first, last, ABC*)
        "GetCharABCWidthsW" | "GetCharABCWidthsA" if args.len() >= 4 => {
            let (font, attrs) = truetype_dc(ctx, args[0])?;
            let (first, last, va) = (args[1], args[2], args[3]);
            if last < first || va == 0 || last - first > 0xFFFF {
                return Some(ApiOutcome::new(0, 4));
            }
            let (linked, glyph_of) = char_range(ctx, &font, &attrs, first, last, wide);
            let mut out = Vec::with_capacity(glyph_of.len() * 12);
            for &k in &glyph_of {
                let g = linked.glyphs[k];
                let (a, b, c) = linked.fonts[g.font].abc(g.glyph);
                out.extend_from_slice(&a.to_le_bytes());
                out.extend_from_slice(&b.to_le_bytes());
                out.extend_from_slice(&c.to_le_bytes());
            }
            Some(ApiOutcome::new(u32::from(memory.write_bytes(va, &out).is_some()), 4))
        }
        _ => None,
    }
}

/// GetCharWidthW and GetCharWidth32W (dc, first, last, widths) in a
/// bitmap face: a character the face has its byte's advance; in one of
/// Windows' raster fonts any other the default character's
/// (`gdi::mixed::DEFAULT_BYTE`), whether a line would link it or not
/// (Windows, raster1290.c and hfont1270.c, #1290: in MS Sans Serif's
/// cell of 16 Greek, Cyrillic, CJK, U+2605 and U+FFFD are all 4; U+2022
/// is its byte 0x95's); in a stand-in for a TrueType font (MS Shell Dlg)
/// the advance TextOutW draws it at, from the fonts linked to the face.
fn bitmap_char_widths(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> Option<ApiOutcome> {
    let face = {
        let shared = ctx.shared.borrow();
        let attrs = shared.gdi.dcs.get(&args[0])?.attrs.clone();
        shared.gdi.dc_raster(&attrs)
    };
    let (first, last, va) = (args[1], args[2], args[3]);
    if last < first || va == 0 || last - first > 0xFFFF {
        return Some(ApiOutcome::new(0, 4));
    }
    // (A stand-in's characters past the face laid out at once, unshaped:
    // each one's advance where it starts.)
    let mut linked = Vec::new();
    let mut units = Vec::new();
    if !face.font.raster() {
        for code in (first..=last).filter(|&c| gdi::mixed::bitmap_byte(c).is_none()) {
            linked.push((code, units.len()));
            match char::from_u32(code) {
                Some(c) => units.extend_from_slice(c.encode_utf16(&mut [0; 2])),
                None => units.push(code as u16),
            }
        }
    }
    let advances = if units.is_empty() { Vec::new() } else { gdi::mixed::layout_on_dc_as(ctx, args[0], &units, false).map(|(m, _)| m.unit_advances()).unwrap_or_default() };
    let width = |code: u32| match gdi::mixed::bitmap_byte(code) {
        Some(byte) => face.advance(byte),
        None => match linked.binary_search_by_key(&code, |&(c, _)| c) {
            Ok(k) => advances.get(linked[k].1).copied().unwrap_or(0),
            Err(_) => face.advance(gdi::mixed::DEFAULT_BYTE),
        },
    };
    let out: Vec<u8> = (first..=last).flat_map(|code| width(code).to_le_bytes()).collect();
    Some(ApiOutcome::new(u32::from(memory.write_bytes(va, &out).is_some()), 4))
}

/// USER's text functions in a font naming a TrueType family: DrawTextW
/// and DrawTextExW by character (not through the code page, so linked
/// fonts draw what the face lacks).
pub fn intercept_user(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    match name {
        // (dc, text, length, rect, format[, params])
        "DrawTextW" | "DrawTextExW" if args.len() >= 5 => {
            if crate::win32::emfdc::is_recording(ctx, args[0]) {
                return None;
            }
            let length = args[2] as i32;
            let units = if length < 0 { unicode::read_wstr(memory, args[1]) } else { read_u16s(memory, args[1], length as u32) };
            // A bitmap face draws its own text through the code page.
            if !is_truetype(ctx, args[0]) && !units.is_empty() && !bitmap_goes_wide(&units, dc_reads_rtl_draw_text(ctx, args[0], args[4], &units)) {
                return None;
            }
            let height = if args[1] == 0 && length == 0 { 0 } else { gdi::draw_text_wide(ctx, memory, args[0], &units, args[3], args[4]) };
            Some(ApiOutcome::new(height as u32, if name == "DrawTextExW" { 6 } else { 5 }))
        }
        // TabbedTextOutW(dc, x, y, text, length, tab count, tabs, origin),
        // GetTabbedTextExtentW(dc, text, length, tab count, tabs): each
        // piece between tabs drawn and measured in the DC's TrueType font
        // and the fonts linked to it, or its bitmap face with TrueType for
        // what it lacks, not through the code page (#719). A TrueType
        // font's piece is DrawTextW's line, kerned and with the font's
        // ligatures, not TextOutW's (#866, LABELS guest, run 50367668728:
        // "AVATAR To office" in DejaVu Sans 16 inks 127 pixels and both
        // functions return 128, DT_CALCRECT's width, where TextOutW inks
        // 135 and GetTextExtentPoint32W gives 136).
        "TabbedTextOutW" | "GetTabbedTextExtentW" if args.len() >= if name == "TabbedTextOutW" { 8 } else { 5 } => {
            let out = name == "TabbedTextOutW";
            let hdc = args[0];
            // A metafile DC records its runs through the A function.
            if crate::win32::emfdc::is_recording(ctx, hdc) {
                return None;
            }
            let (text_va, length, count, tabs_va) = if out { (args[3], args[4], args[5], args[6]) } else { (args[1], args[2], args[3], args[4]) };
            let units = read_u16s(memory, text_va, (length as i32).clamp(0, 8192) as u32);
            let tabs = crate::win32::user::tab_stops(memory, count, tabs_va);
            let at = out.then(|| (args[1] as i32, args[2] as i32));
            Some(ApiOutcome::new(if !out && text_va == 0 { 0 } else { tabbed_text(ctx, memory, hdc, &units, &tabs, at) }, if out { 8 } else { 5 }))
        }
        _ => None,
    }
}

/// TabbedTextOut's and GetTabbedTextExtent's work on UTF-16 text (the W
/// functions', and the A functions' in a TrueType font): each piece
/// between tabs measured, placed by the tab stops (`user::tab_offsets`)
/// and, with a place `at`, drawn there; the line's width and height as
/// the functions return them.
pub fn tabbed_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, units: &[u16], tabs: &[i32], at: Option<(i32, i32)>) -> u32 {
    let pieces: Vec<&[u16]> = units.split(|&u| u == u16::from(b'\t')).collect();
    let widths: Vec<i32> = pieces.iter().map(|piece| if is_truetype(ctx, hdc) { gdi::draw_text_line_width(ctx, hdc, piece) } else { wide_text_width(ctx, hdc, piece) }).collect();
    let (offsets, width) = crate::win32::user::tab_offsets(&widths, tabs, crate::win32::user::tab_default(ctx, hdc));
    let (_, height) = gdi::text_extent(ctx, hdc, b"X");
    if let Some((x, y)) = at {
        for (offset, piece) in offsets.iter().zip(&pieces) {
            if !gdi::draw_text_line_as_set(ctx, memory, hdc, x + offset, y, piece, None) {
                gdi::text_line(ctx, memory, hdc, x + offset, y, piece, None);
            }
        }
    }
    crate::win32::user::make_long(width, height)
}

mod metrics;
pub(crate) use metrics::vdmx_pick;
pub use metrics::{GlyphMetrics, TextMetrics};
mod measured;
mod segoe_ui;
mod small;
use small::cell_em;
mod turned;
pub use turned::Turn;

#[cfg(test)]
mod advance_tests;
#[cfg(test)]
mod height_tests;
#[cfg(test)]
mod segoe_tests;
#[cfg(test)]
mod ink_tests;
#[cfg(test)]
mod mapping_tests;
#[cfg(test)]
mod raster_charset_tests;
#[cfg(test)]
mod tests;
