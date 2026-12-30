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
//! GetCharWidth(32) and GetCharABCWidths measure it there. A LOGFONT's
//! weight picks the family's face as GDI does (the nearest not heavier
//! than asked), and a face two hundred or more lighter than asked (but
//! a bold one) is emboldened as Windows does it (`bold`: a pixel wider,
//! its outline widened), and a font's VDMX table gives the em and cell of a
//! size. Raster fonts (System, MS Sans Serif and the rest, the stock
//! fonts' but DEFAULT_GUI_FONT's)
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
/// `gasp`'s GASP_SYMMETRIC_SMOOTHING: ClearType smooths up the page too.
const GASP_SYMMETRIC_SMOOTHING: u16 = 8;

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
    /// Counts the fonts added and removed (`generation`).
    changes: u32,
}

impl State {
    /// Add faces as AddFontResourceEx does (a file's, by its name).
    pub fn add_file_faces(&mut self, name: &str, enumerable: bool, faces: Vec<(Face, Arc<FaceData>)>) {
        self.private.push(Private { handle: 0, name: Some(name.to_string()), enumerable, faces });
        self.changes += 1;
    }

    /// Which set of added fonts this is: it is different after a font was
    /// added or removed, when a LOGFONT may select another face. What a
    /// font measured once is kept for (`EditFont::of`, #1117).
    pub fn generation(&self) -> (u32, usize) {
        // (And after one was installed or removed for everyone, #2445.)
        (self.changes.wrapping_add(fonts::generation() << 16), self.private.len())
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
/// named instance of a variable font, #392): none when they fail the
/// checks an installed font passes (`fonts::limits::sound`, #2475).
pub fn parse_faces(bytes: Vec<u8>) -> Vec<(Face, Arc<FaceData>)> {
    let data = Arc::new(bytes);
    fonts::limits::faces(&data, usize::MAX)
        .into_iter()
        .map(|face| {
            let parsed = Arc::new(FaceData::parse(data.clone(), face.index).at(&face.instance));
            (face, parsed)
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
    /// takes it, a measured stand-in's or a width's of about a quarter
    /// of a pixel or less (`small`, #1440): ascent and descent in pixels.
    pub vdmx: Option<(i32, i32)>,
    /// So thin (a LOGFONT width's 16.16 scale of 16 or less, `small`,
    /// #1440) that every advance is 0 and nothing is drawn (`layout`).
    pub thin: bool,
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
    /// Windows' own cell, average and greatest width in font units, where
    /// it stands in for Microsoft Sans Serif (`measured`, #1261).
    pub design: Option<measured::Design>,
    /// Drawn fitted by OTW (`autofit`): a face without programs standing
    /// in for a hinted one (Selawik for Segoe UI), at UI sizes.
    pub fit: bool,
    /// Drawn by its subpixels (`subpixel`): DEFAULT_QUALITY or
    /// CLEARTYPE_QUALITY in Selawik, as Windows draws it (a face with
    /// programs keeps standard smoothing here).
    pub subpixel: bool,
}

/// Whether GDI draws a LOGFONT as TrueType: every font but Windows' raster
/// fonts (`gdi::RASTER_FACES`: System, MS Sans Serif, Courier and the
/// rest, the stock fonts' faces, at the charsets Windows gives them at,
/// `LogFont::raster`; elsewhere a name no font has, #1394), which keep
/// OTW's bitmap faces. MS Shell Dlg (DEFAULT_GUI_FONT's) is Microsoft Sans
/// Serif, Liberation Sans with its advances and cells (`measured`, #1261).
/// As on Windows (measured:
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
    if lf.raster() {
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
    // A weight takes the nearest face not heavier than asked, else the
    // lightest heavier one: GDI gives Selawik at 600 its regular face made
    // bold, though Selawik Bold (700) is nearer (#1763, fontink.c round
    // `cleartype1766`, run 51411068667: 100..600 the regular face, 700..900
    // the bold one; a family of one face takes it at any weight).
    // Microsoft Sans Serif is one face on Windows, which slants and
    // emboldens it: its stand-in's regular one (#1261).
    let (weight, italic) = if measured::one_face(fonts::substitute(name)) { (400, false) } else { (weight, italic) };
    let cost = |f: &Face| {
        let style = i32::from((f.style != 0) != italic);
        let heavier = f.weight as i32 - weight;
        style * 100_000 + (f.stretch as i32 - 5).abs() * 1000 + if heavier > 0 { 500 + heavier } else { -heavier }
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
            .or_else(|| db.any_family())
            .map(|f| db.families[f].faces.clone())
            .unwrap_or_default();
    }
    let best = faces.into_iter().min_by_key(|&i| cost(&db.faces[i]))?;
    Some((db.faces[best].clone(), db.face_data(best)))
}

/// The widest a glyph's advance is, in pixels: a line of the 65,536
/// characters a program measures at once still adds up in 32 bits
/// (#2473).
const WIDEST: i32 = 32_000;

/// A length worked out from a font's numbers as a whole one, small
/// enough (134 million either way) that a few of them add up.
pub(crate) fn measure(v: f32) -> i32 {
    v.round().clamp(-134_217_728.0, 134_217_728.0) as i32
}

/// The same of a length in 65536ths, halves up.
fn fixed_measure(v: i64) -> i32 {
    ((v + 0x8000) >> 16).clamp(-(1 << 27), 1 << 27) as i32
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
            thin: false,
            fitted_em: None,
            across: across as f32,
            up: up as f32,
            stretched: false,
            turn: Turn::Upright,
            measured: None,
            design: None,
            fit: false,
            subpixel: false,
        };
        let unhinted = [b"fpgm", b"prep"].iter().all(|tag| font.data.table(tag).map_or(true, |t| t.is_empty()));
        font.fit = unhinted && segoe_ui::stands_in(fonts::substitute(name.trim()), &font.face);
        // ClearType in DEFAULT_QUALITY and CLEARTYPE_QUALITY (#1766,
        // #1775), and in DRAFT_QUALITY and PROOF_QUALITY (wxWidgets'
        // message text), which draw the same pixels (proof2994.c, #2994):
        // every face with programs and, of those without, Selawik
        // and Wine's Tahoma, as measured (`subpixel`); the symbol fonts
        // and Noto Emoji, not measured, keep standard smoothing.
        font.subpixel = matches!(lf.quality, 0 | 1 | 2 | 5) && (!unhinted || matches!(font.face.family.as_str(), "Selawik" | "Tahoma"));
        font.oblique = lf.italic && font.face.style == 0;
        // Made bold two hundred or more lighter than asked, but a bold
        // face (700) never: Selawik at 600 and Selawik Light at 500,
        // Selawik Semibold at 800, not Selawik Bold at 900 (#1763,
        // `cleartype1766`: tmWeight 700 and the widths a pixel wider).
        font.bold = (font.face.weight as i32) < 700 && weight >= font.face.weight as i32 + 200;
        font.design = measured::design(db, state, lf, &font.face);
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
        // A stand-in for Segoe UI, Courier New, Times New Roman or Microsoft
        // Sans Serif has theirs (#1083, #1432, #1261).
        let records = measured::cell_records(db, state, lf, &font.face);
        let record = if let Some(r) = &records {
            let picked = vdmx_pick(r.iter().copied(), height);
            // MS Shell Dlg has not every em.
            picked.and_then(|(ppem, _, _)| r.iter().copied().find(|e| e.0 == measured::shell_dlg_em(&name, ppem)))
        } else {
            font.vdmx_record(height)
        };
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
        if let Some(cell) = font.measured.as_ref().filter(|_| height < 0).and_then(|m| m.cell()) {
            font.vdmx = Some(cell);
        }
        // An em under a pixel and a half is the 2 pixel em (#1282).
        let grown = font.at_least_two_pixels(cell);
        if grown != small::Grown::No {
            font.measured = measured::for_logfont(db, state, lf, &font);
        }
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
        measure(value * self.logical_scale() / self.up)
    }

    fn sx(&self, value: f32) -> i32 {
        measure(value * self.logical_scale() * self.x_scale / self.across)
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

    /// How device measures come back to logical units on the DC the font
    /// is made for (`gdi::mapping::Back`).
    pub fn to_logical(&self) -> gdi::mapping::Back {
        gdi::mapping::Back::new(self.across, self.up)
    }

    /// Device pixels along the page in logical units, as Windows scales
    /// a font's widths back (`gdi::mapping::Back::x`).
    pub fn logical_x(&self, pixels: f32) -> i32 {
        if self.across == 1.0 {
            return pixels.round() as i32;
        }
        self.to_logical().x(f64::from(pixels))
    }

    /// Device pixels up the page in logical units (an extent's).
    pub fn logical_y(&self, pixels: f32) -> i32 {
        if self.up == 1.0 {
            return pixels.round() as i32;
        }
        self.to_logical().y(f64::from(pixels))
    }

    /// A measure in font units at the size TEXTMETRIC is scaled by
    /// (`metric`), rounded.
    fn metric_units(&self, value: f32) -> i32 {
        fixed_measure(value as i64 * self.metric as i64)
    }

    /// The same for a width, stretched as the font is.
    fn metric_width(&self, value: f32) -> i32 {
        if self.x_scale == 1.0 {
            self.metric_units(value)
        } else {
            measure(value * self.metric as f32 / 65536.0 * self.x_scale)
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

    /// The average width (OS/2's), in font units.
    fn average_units(&self) -> i16 {
        self.design.map_or_else(|| self.os2(2) as i16, |design| design.average)
    }

    /// The OS/2 Windows ascent and descent (else the hhea ones).
    fn win_metrics(&self) -> (f32, f32) {
        if let Some(design) = self.design {
            return design.cell;
        }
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
                let at = self.to_logical().x(sum as f64 / 16.0);
                let step = at - before;
                before = at;
                step
            })
            .collect()
    }

    /// The glyph's advance on the device, in whole pixels (at most
    /// `WIDEST` either way, whatever the font says).
    pub fn device_advance(&self, glyph: u16) -> i32 {
        self.advance_in_pixels(glyph).clamp(-WIDEST, WIDEST)
    }

    fn advance_in_pixels(&self, glyph: u16) -> i32 {
        if self.thin {
            return 0;
        }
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
        measure(self.data.horizontal(glyph).0 as f32 * scale * self.x_scale) + bold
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
        // (Further out than 65,536 pixels, what `ttscan` is given
        // several times as large: the matrix's.)
        let far = |v: f32| v.abs() > 4_194_304.0;
        if contours.is_empty() || contours.iter().flatten().any(|p| far(p.0) || far(p.1)) {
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
        self.pixels_as(glyph, parts, cell, false)
    }

    /// `pixels` as text draws them: OTW's fit of a face it fits
    /// (`autofit`), which GetGlyphOutline's boxes and bitmaps are not of.
    pub fn drawn_pixels(&self, glyph: u16, parts: i32, cell: (i32, i32)) -> Option<crate::win32::ttscan::Levels> {
        self.pixels_as(glyph, parts, cell, true)
    }

    /// The em OTW fits a glyph at (`autofit`), where it does.
    fn fit_em(&self) -> Option<i32> {
        let ppem = (self.ppem + 0.5).floor() as i32;
        (self.fit && autofit::SIZES.contains(&ppem)).then_some(ppem)
    }

    fn pixels_as(&self, glyph: u16, parts: i32, cell: (i32, i32), fit: bool) -> Option<crate::win32::ttscan::Levels> {
        if self.angle != 0.0 {
            return None;
        }
        // Rasterised once (#1780, `glyph_cache`).
        let kind = glyph_cache::Kind::Pixels { parts, fit: fit && self.fit_em().is_some() };
        match self.drawn_key(glyph, kind, cell) {
            Some(key) => glyph_cache::get_or(&self.data.drawn, key, || self.pixels_made(glyph, parts, cell, fit)),
            None => self.pixels_made(glyph, parts, cell, fit),
        }
    }

    /// What a glyph's pixels are kept by in its face (`glyph_cache`);
    /// None: this font's are not kept.
    fn drawn_key(&self, glyph: u16, kind: glyph_cache::Kind, cell: (i32, i32)) -> Option<glyph_cache::Key> {
        glyph_cache::cacheable(self.angle, self.x_scale, self.stretched, self.oblique, self.natural).then_some(glyph_cache::Key {
            glyph,
            ppem: self.ppem.to_bits(),
            kind,
            bold: self.bold,
            cell,
            fitted_face: self.fit,
        })
    }

    /// `pixels_as`, rasterised now.
    fn pixels_made(&self, glyph: u16, parts: i32, cell: (i32, i32), fit: bool) -> Option<crate::win32::ttscan::Levels> {
        let (contours, rule) = match self.fitted_as(glyph, parts > 1) {
            Some(outline) => (outline.contours(), outline.dropout),
            None => {
                // A font without programs' dropout rule.
                let rule = Some(0);
                if let Some(contours) = self.whole_em_outline(glyph) {
                    let contours = match self.fit_em().filter(|_| fit) {
                        Some(ppem) => {
                            let unit = |v: f64| (v * 64.0).round() as i32;
                            autofit::fitted(&self.data, glyph, ppem, false, &contours).iter().map(|c| c.iter().map(|&(x, y, on)| (unit(x), unit(y), on)).collect()).collect()
                        }
                        None => contours,
                    };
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

    /// ClearType's levels of an upright glyph as text draws it
    /// (`subpixel`): subpixel columns from the glyph's origin, three a
    /// pixel; cut off at `cell` as `pixels`. None: not drawn by subpixels.
    pub fn subpixels(&self, glyph: u16, cell: (i32, i32)) -> Option<crate::win32::ttscan::Levels> {
        self.subpixels_as(glyph, cell, self.subpixel_rows(), subpixel::BIAS)
    }

    /// The samples up a row ClearType takes of this font (#1775,
    /// `subpixel`): `subpixel::ROWS` (smoothed up the page) for a face
    /// without programs, which no program fits to the rows (Selawik,
    /// Wine's Tahoma), and where the `gasp` table asks for symmetric
    /// smoothing (Carlito, Caladea, Gelasio, Inconsolata); one, the row's
    /// centre, for the other hinted faces (DejaVu, Liberation).
    pub fn subpixel_rows(&self) -> i32 {
        let hinted = self.data.table(b"fpgm").is_some_and(|t| !t.is_empty()) || self.data.table(b"prep").is_some_and(|t| !t.is_empty());
        if !hinted || self.gasp() & GASP_SYMMETRIC_SMOOTHING != 0 {
            subpixel::ROWS
        } else {
            1
        }
    }

    /// The outline ClearType draws a hinted glyph from (#1775,
    /// `subpixel`): the font's programs run for ClearType (`tthint::Mode::
    /// ClearType`, its widths the black-and-white ones), but in a
    /// Liberation face (the stand-ins for Arial, Times New Roman and
    /// Courier New) the one fitted for standard smoothing, which Windows'
    /// pixels of those files are (cleartype1775: 77 to 85 pixels in a
    /// hundred against 50 to 57; why is not known, #1203's fit of a glyph
    /// into its black-and-white advance being the likeliest). None as
    /// `fitted_as`.
    fn cleartype_fitted(&self, glyph: u16) -> Option<Arc<crate::win32::tthint::Outline>> {
        if self.face.family.starts_with("Liberation ") {
            return self.fitted_as(glyph, true);
        }
        if self.x_scale != 1.0 || self.stretched || self.oblique || self.natural || self.angle != 0.0 || self.ppem != self.ppem.round() {
            return None;
        }
        let mode = crate::win32::tthint::Mode::ClearType { widths: true, gdi: true };
        self.data.hinted_outline(self.ppem as i32, glyph, mode).filter(|outline| glyph != 0 || !outline.points.is_empty())
    }

    /// `subpixels` sampling `rows` times a row.
    pub(crate) fn subpixels_as(&self, glyph: u16, cell: (i32, i32), rows: i32, bias: i32) -> Option<crate::win32::ttscan::Levels> {
        if !self.subpixel || self.angle != 0.0 {
            return None;
        }
        // Rasterised once (#1780, `glyph_cache`).
        match self.drawn_key(glyph, glyph_cache::Kind::Subpixels { rows, bias }, cell) {
            Some(key) => glyph_cache::get_or(&self.data.drawn, key, || self.subpixels_made(glyph, cell, rows, bias)),
            None => self.subpixels_made(glyph, cell, rows, bias),
        }
    }

    /// `subpixels_as`, rasterised now.
    fn subpixels_made(&self, glyph: u16, cell: (i32, i32), rows: i32, bias: i32) -> Option<crate::win32::ttscan::Levels> {
        // A hinted glyph: its fitted outline, x six times as fine, with the
        // dropout rule its programs ask for.
        if let Some(outline) = self.cleartype_fitted(glyph) {
            let contours: Vec<Vec<(i32, i32, bool)>> = outline.contours().iter().map(|c| c.iter().map(|&(x, y, on)| (x * 6, y, on)).collect()).collect();
            let levels = subpixel::levels_rounded(&contours, outline.dropout, rows, bias)?;
            let levels = if self.bold { subpixel::bolder(&levels) } else { levels };
            return Some(levels.clipped(-cell.1, cell.0));
        }
        let contours = self.whole_em_outline(glyph)?;
        // x in 64ths of a sixth of a pixel, a sample column.
        let contours: Vec<Vec<(i32, i32, bool)>> = match self.fit_em() {
            Some(ppem) => autofit::fitted(&self.data, glyph, ppem, true, &contours).iter().map(|c| c.iter().map(|&(x, y, on)| ((x * 384.0).round() as i32, (y * 64.0).round() as i32, on)).collect()).collect(),
            None => contours.iter().map(|c| c.iter().map(|&(x, y, on)| (x * 6, y, on)).collect()).collect(),
        };
        let levels = subpixel::levels_rounded(&contours, Some(0), rows, bias)?;
        let levels = if self.bold { subpixel::bolder(&levels) } else { levels };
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
        if let Some(bearings) = self.measured.as_ref().and_then(|m| m.min_side_bearings()) {
            return bearings;
        }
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
        // (A CFF glyph's box is its black-and-white bitmap's, `cff`.)
        self.glyph_metrics_as(glyph, extra, rotate, if self.data.is_cff() { 1 } else { self.parts() }, true)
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
            // (Upright, widened as Windows widens it, `bold`.)
            contours = if upright { bold::emboldened_pixels(&contours) } else { embolden(contours, (1.0, 0.0)) };
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y, _) in contours.iter().flatten() {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        let empty = x0 > x1;
        let (left, right, bottom, top) = if empty { (0, 0, 0, 0) } else { (measure(x0.floor()), measure(x1.ceil()), measure(y0.floor()), measure(y1.ceil())) };
        let units = self.data.horizontal(glyph).0 as f32;
        let increment = if upright {
            (self.device_advance(glyph), 0)
        } else {
            let (vx, vy) = apply(full, units, 0.0);
            (measure(vx), -measure(vy))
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
            if self.data.is_cff() { 0 } else { self.sy(hhea(8)) }, // (`cff`)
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
        // (A CFF face's otmpFaceName is its PostScript name: `cff`.)
        let face_name = if self.data.is_cff() { &face.postscript } else { &face.full_name };
        for (k, text) in [&face.win_family, face_name, &face.win_subfamily, &unique].into_iter().enumerate() {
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
        let Some(kern) = self.data.table(b"kern").filter(|_| self.has_kern_table()) else { return Vec::new() };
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
                // (Only pairs the table has, and subtables that claim the
                // same ones no more than 65,536 in all.)
                for p in (0..count).map(|k| at + 14 + k * 6).take_while(|p| p + 6 <= kern.len()) {
                    if pairs.len() >= 1 << 16 {
                        break;
                    }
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
            // (A font that maps thousands of characters to one glyph:
            // a million pairs of them, no more.)
            if out.len() + firsts.len() * seconds.len() > 1 << 20 {
                break;
            }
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
/// to the start is implied; a final spline ends at the start. A run past
/// the 65,535 points a TTPOLYCURVE's WORD counts is cut (a spline at the
/// on-curve point implied between two off-curve points, #2507).
fn quadratic_curves(contour: &[(f32, f32, bool)]) -> ((f32, f32), Curves) {
    let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let n = contour.len();
    let first = contour.iter().position(|p| p.2);
    let (start, begin, rest) = match first {
        Some(i) => ((contour[i].0, contour[i].1), i + 1, n - 1),
        None => (mid((contour[n - 1].0, contour[n - 1].1), (contour[0].0, contour[0].1)), 0, n),
    };
    let mut curves: Curves = Vec::new();
    let mut controls: Vec<(f32, f32)> = Vec::new();
    for k in 0..rest {
        let p = contour[(begin + k) % n];
        let at = (p.0, p.1);
        if p.2 {
            if controls.is_empty() {
                match curves.last_mut() {
                    Some((TT_PRIM_LINE, points)) if points.len() < 0xFFFF => points.push(at),
                    _ => curves.push((TT_PRIM_LINE, vec![at])),
                }
            } else {
                controls.push(at);
                curves.push((TT_PRIM_QSPLINE, std::mem::take(&mut controls)));
            }
        } else {
            if let Some(&last) = controls.last().filter(|_| controls.len() == 0xFFFE) {
                controls.push(mid(last, at));
                curves.push((TT_PRIM_QSPLINE, std::mem::take(&mut controls)));
            }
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
                    Some((TT_PRIM_LINE, points)) if points.len() < 0xFFFF => points.push(p),
                    _ => curves.push((TT_PRIM_LINE, vec![p])),
                }
            }
            Segment::Bezier(a, b, c) => match curves.last_mut() {
                // (65,535 is 21,845 threes: a TTPOLYCURVE's WORD, #2507.)
                Some((TT_PRIM_CSPLINE, points)) if points.len() < 0xFFFF => points.extend([a, b, c]),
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
/// each, as an extent (`gdi::mapping::Back::x`); B is the distance between them, C
/// what the advance leaves.
pub(crate) fn abc_scaled_back(left: i32, black: u32, advance: i32, across: f32) -> (i32, u32, i32) {
    let back = |pixels: i32| gdi::mapping::Back::new(across, across).x(f64::from(pixels));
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

/// How much of a darker text colour a smoothed pixel of `level` (of
/// `full`) takes (0 to 255; a lighter one: `text_alpha`). TextOut with
/// standard smoothing does not blend a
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

/// A smoothed pixel's share of its glyph (0 to 255), as `draw_run`
/// takes it: `level` of `full`, rounded (a sixteenth is 16, half 128).
pub fn smoothed_coverage(level: u8, full: u8) -> u8 {
    match full {
        0 => 0,
        full => ((u32::from(level.min(full)) * 255 + u32::from(full) / 2) / u32::from(full)) as u8,
    }
}

/// How far one channel of a smoothed pixel of `coverage`
/// (`smoothed_coverage`) goes from the background to the text colour (0
/// to 255), `lighter` where the text's channel is lighter than the
/// background's. Standard smoothing blends each channel on its own with
/// one of two tables: towards a darker text colour `smoothed_alpha`'s,
/// about `1 - (1 - level/16)^(1/2.3)`; towards a lighter one about
/// `(level/16)^(1/2.3)`, so that light text on a dark background is as
/// heavy as dark text on a light one (half a pixel covered: 189, not 66),
/// a pixel one part of sixteen covers staying the background in both
/// (#1756; Windows Server 2025 and 2022, runs 51390973833 and
/// 51391913716, scripts/windows-oracle/fontink.c's `smooth1756` round:
/// Selawik 400 and 600 at -13, -15 and -16 in lfQuality 4 in seven pairs
/// of colours, every channel within 1 of this). A coverage that is not a
/// whole sixteenth (another part count) is its own share either way.
pub fn text_alpha(coverage: u8, lighter: bool) -> u8 {
    const LIGHTER: [u8; 17] = [0, 0, 104, 124, 140, 154, 167, 178, 189, 199, 208, 217, 225, 233, 240, 248, 255];
    let level = (u32::from(coverage) * 16 + 127) / 255;
    if smoothed_coverage(level as u8, 16) != coverage {
        return coverage;
    }
    if lighter {
        LIGHTER[level as usize]
    } else {
        smoothed_alpha(level as u8, 16)
    }
}

pub(crate) mod autofit;
mod bold;
mod calls;
mod cff;
#[cfg(test)]
mod cff_tests;
pub use cff::glyph_figures;
pub(crate) mod glyph_cache;
pub use calls::*;
mod layout;
pub use layout::*;
mod text;
pub use text::*;
mod metrics;
pub(crate) use metrics::vdmx_pick;
pub use metrics::{GlyphMetrics, TextMetrics};
mod measured;
mod segoe_ui;
mod small;
use small::cell_em;
pub mod subpixel;
mod turned;
pub use turned::Turn;

#[cfg(test)]
mod advance_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod height_tests;
#[cfg(test)]
mod segoe_tests;
#[cfg(test)]
mod ink_tests;
#[cfg(test)]
mod smooth_tests;
#[cfg(test)]
mod source_sans_tests;
#[cfg(test)]
mod mapping_tests;
#[cfg(test)]
mod raster_charset_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod width_float_tests;
