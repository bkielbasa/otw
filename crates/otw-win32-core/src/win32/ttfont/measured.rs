//! Windows' own advance widths and cells for Segoe UI, Tahoma and Arial
//! over the fonts standing in for them (#1377).
//!
//! Selawik, Wine's Tahoma and Liberation Sans have the design widths of
//! the faces they stand for, or nearly, but not their hinted ones: "Item
//! 0" in Segoe UI 9 (an em of 12 pixels) is 33 pixels on Windows and 32
//! in Selawik, Tahoma 8 (11 pixels) 31 and 32, and Arial at 20 pixels
//! has a cell of 23 and an average width of 9 where Liberation Sans has
//! 22 and 12. A list view's labels, a dialog's controls and every other
//! layout made from them follow. So where a program asks for one of the
//! three (by name, a FontSubstitutes name for it, or a name no font has,
//! which Windows maps to Arial) and gets its stand-in, the widths of the
//! characters the face and the stand-in both have, and the cell and the
//! average and greatest widths of an em height, are Windows'
//! (`measured_data`, measured by scripts/windows-oracle/width1377.c on
//! Windows Server 2025: the same in every lfQuality, CLEARTYPE_NATURAL's
//! too; Server 2022's differ in a few hinted widths of Segoe UI and
//! Arial Italic). The glyphs stay the stand-in's. Every width GDI gives
//! comes from `Font::device_advance`, so GetCharWidth32, the extents,
//! GetCharABCWidths (C is what the advance leaves), GetGlyphOutline's
//! advance, TextOut's and DrawText's placing and Uniscribe's ScriptPlace
//! take these alike; DirectWrite's measuring (its own font collection,
//! `FaceData::device_advance`) does not.
//!
//! DrawText's kerning is Windows' too (#1420, `Measured::kerning`): the
//! amount DrawTextW kerns each pair of characters by, measured pair by
//! pair; Uniscribe's lines (`usp10`'s ScriptStringAnalyse, which DrawText
//! draws and measures with) kern by it in place of the stand-in's own
//! `kern` feature, and not at all in Tahoma and Segoe UI Italic.
//!
//! The face Windows gives for a weight (scripts/windows-oracle/width1377.c
//! `weights`, every 50 from 100 to 900): the regular face to 550, at 600
//! the regular face emboldened (each width but a zero one a pixel more,
//! the average and greatest widths too), the bold face from 650; an
//! italic face asked for at 550 is the bold italic one. Tahoma has no
//! italic face (Windows slants the regular one): not here, nor Segoe UI
//! Semibold at another weight than its own.
//!
//! Courier New and Times New Roman over Liberation Mono and Liberation
//! Serif likewise (#1432, #1443; `measured_data_mono`,
//! `measured_data_serif`, at every em from 6 to 64, weights as Arial's):
//! their cells from an em of 8 are the real fonts' own, not the design
//! ones the stand-ins share (`cell_records`), and Times New Roman's
//! widths and DrawText's kerning are its own; Courier New is not kerned.
//!
//! Microsoft Sans Serif, which MS Shell Dlg (DEFAULT_GUI_FONT) is by
//! FontSubstitutes, over Liberation Sans (#1261; `measured_data_sans`, at
//! every em from 6 to 64 and at 72, 80, 96 and 128; at the ems between and
//! past those its design advances scaled and rounded, as all but a few are
//! from an em of 42; its cells at every em, `CELLS` and `DESIGN`):
//! Liberation Sans has 90 of its 95 ASCII design advances. It is one face,
//! slanted for italic with the same widths and emboldened from 600
//! (`bolds_narrow`), and DrawText does not kern it. Asked for as MS Shell Dlg it has only the ems its raster forebear had at
//! small sizes (`shell_dlg_em`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::win32::{
    fonts::{self, Face, FaceData},
    gdi::LogFont,
    unicode,
};

#[path = "measured_data.rs"]
mod measured_data;
#[path = "measured_kern_data.rs"]
mod measured_kern_data;
#[path = "measured_data_mono.rs"]
mod measured_data_mono;
#[path = "measured_data_serif.rs"]
mod measured_data_serif;
#[path = "measured_kern_serif.rs"]
mod measured_kern_serif;
#[path = "measured_data_sans.rs"]
mod measured_data_sans;

/// Every measured face: `measured_data`'s (#1377), then Courier New's and
/// Times New Roman's (#1432) and Microsoft Sans Serif's (#1261).
const GROUPS: [&[MeasuredFace]; 4] = [&measured_data::FACES, &measured_data_mono::FACES, &measured_data_serif::FACES, &measured_data_sans::FACES];

/// The family of one face, which Windows slants and emboldens for every
/// other (#1261).
const SANS: &str = "Microsoft Sans Serif";

/// Whether `family` (after FontSubstitutes) is one face on Windows,
/// whatever faces its stand-in has.
pub(super) fn one_face(family: &str) -> bool {
    family.eq_ignore_ascii_case(SANS)
}

/// A face's measured characters and sizes (`measured_data`).
pub(super) struct MeasuredFace {
    /// The Windows family a program asks for.
    pub family: &'static str,
    pub bold: bool,
    pub italic: bool,
    pub upem: u16,
    /// The characters, as (first, count), ascending.
    pub runs: &'static [(u16, u16)],
    /// Each character's design advance, in font units.
    pub design: &'static [u16],
    pub sizes: &'static [MeasuredSize],
    /// What DrawText kerns a pair of the characters by, in font units:
    /// (first << 21 | second << 10 | amount + 512), the characters'
    /// indices, ascending (none: it does not kern).
    pub kerning: &'static [u32],
}

/// A face's numbers at an em of `ppem` pixels.
pub(super) struct MeasuredSize {
    pub ppem: u8,
    /// TEXTMETRIC's ascent and descent.
    pub cell: (u8, u8),
    pub external: u8,
    pub average: u16,
    pub max: u16,
    /// The widths that are not the design advance scaled and rounded:
    /// (index << 4 | width - scaled + 8), by index ascending; entries of
    /// one index add up.
    pub widths: &'static [u16],
}

/// A font's measured numbers: the size, whether Windows emboldens the
/// face, and the widths by the stand-in's glyph.
#[derive(Clone)]
pub struct Measured {
    face: &'static MeasuredFace,
    /// None: an em not measured, whose widths are the design's scaled.
    size: Option<&'static MeasuredSize>,
    ppem: i32,
    emboldened: bool,
    /// In pixels, less what emboldening adds; without a `size` in font
    /// units.
    widths: Arc<HashMap<u16, i32>>,
    /// DrawText's kerning at this size by the pair of glyphs (not 0).
    kerning: Arc<HashMap<(u16, u16), i32>>,
}

/// The stand-in OTW's set has for each family (another font a host has
/// in its place does not have the table).
fn stand_in(family: &str) -> &'static str {
    match family {
        "Tahoma" => "Tahoma",
        "Arial" | SANS => "Liberation Sans",
        "Courier New" => "Liberation Mono",
        "Times New Roman" => "Liberation Serif",
        _ => "Selawik",
    }
}

/// The face Windows gives for `family` (the name asked for, after
/// FontSubstitutes) at `weight` and `italic`: its measured face and
/// whether it is emboldened.
fn windows_face(family: &str, weight: i32, italic: bool) -> Option<(&'static MeasuredFace, bool)> {
    if one_face(family) {
        return Some((GROUPS[3].first()?, weight >= 600));
    }
    const FAMILIES: [&str; 6] = ["Segoe UI", "Segoe UI Semibold", "Tahoma", "Arial", "Courier New", "Times New Roman"];
    let family = FAMILIES.into_iter().find(|f| f.eq_ignore_ascii_case(family))?;
    // To the nearest 50, as measured.
    let weight = (weight + 25) / 50 * 50;
    if family == "Segoe UI Semibold" && (weight > 550 || italic) {
        return None;
    }
    if family == "Tahoma" && italic {
        return None;
    }
    let (bold, emboldened) = match weight {
        ..=500 => (false, false),
        550 => (italic, false),
        600 => (false, true),
        _ => (true, false),
    };
    let face = GROUPS.into_iter().flatten().find(|f| f.family == family && f.bold == bold && f.italic == italic)?;
    Some((face, emboldened))
}

/// The design advance scaled to `ppem`, rounded.
fn scaled(design: u16, ppem: i32, upem: u16) -> i32 {
    (i32::from(design) * ppem * 2 + i32::from(upem)) / (2 * i32::from(upem))
}

/// Whether Windows emboldens the character without making it wider than its
/// design advance scaled (#1261, run 52391317710): Microsoft Sans Serif's
/// i, j, l and the letters built on them at the ems of 53, 60 and 128 (at
/// the other sixty measured every character is a pixel wider bold).
fn bolds_narrow(face: &MeasuredFace, ppem: i32, index: usize, c: u32) -> bool {
    face.family == SANS && matches!(ppem, 53 | 60 | 128) && face.design[index] == 467 && c != 0x0457
}

/// The widths of `face` at `size` (None: in font units) by the glyph of
/// `data` each character is (the first character of a glyph decides it),
/// less the pixel emboldening adds.
fn widths_by_glyph(face: &MeasuredFace, size: Option<&MeasuredSize>, emboldened: bool, glyph: &dyn Fn(u32) -> u16) -> HashMap<u16, i32> {
    let mut deltas = size.map_or(&[][..], |s| s.widths).iter().map(|&w| (usize::from(w >> 4), i32::from(w & 15) - 8)).peekable();
    let mut out = HashMap::new();
    let mut index = 0;
    for &(first, count) in face.runs {
        for c in u32::from(first)..u32::from(first) + u32::from(count) {
            let mut width = match size {
                Some(size) => scaled(face.design[index], i32::from(size.ppem), face.upem),
                None => i32::from(face.design[index]),
            };
            let narrow = emboldened && size.is_some_and(|s| bolds_narrow(face, i32::from(s.ppem), index, c));
            if narrow {
                width -= 1;
            }
            while let Some((_, delta)) = deltas.next_if(|&(at, _)| at == index) {
                if !narrow {
                    width += delta;
                }
            }
            let g = glyph(c);
            if g != 0 {
                out.entry(g).or_insert(width);
            }
            index += 1;
        }
    }
    out
}

/// The face's kerning at `ppem` by the pair of glyphs of `data` its
/// characters are (the first pair of characters decides a pair of glyphs):
/// each amount scaled and rounded, as DrawText's are at every size
/// measured (#1420).
fn kerning_by_glyph(face: &MeasuredFace, ppem: i32, glyph: &dyn Fn(u32) -> u16) -> HashMap<(u16, u16), i32> {
    let upem = i32::from(face.upem);
    let characters: Vec<u32> = face.runs.iter().flat_map(|&(first, count)| u32::from(first)..u32::from(first) + u32::from(count)).collect();
    let mut out = HashMap::new();
    for &pair in face.kerning {
        let amount = (pair & 0x3FF) as i32 - 512;
        let pixels = (2 * amount * ppem + upem).div_euclid(2 * upem);
        let (a, b) = (glyph(characters[(pair >> 21) as usize]), glyph(characters[(pair >> 10 & 0x7FF) as usize]));
        if a != 0 && b != 0 {
            out.entry((a, b)).or_insert(pixels);
        }
    }
    out.retain(|_, pixels| *pixels != 0);
    out
}

/// The measured numbers for a font asked for as `family` (after
/// FontSubstitutes) at `weight` and `italic`, realized as `face` at a
/// whole `ppem`; None where Windows' are not measured.
fn measured(family: &str, weight: i32, italic: bool, face: &Face, data: &Arc<FaceData>, ppem: f32) -> Option<Measured> {
    let (windows, emboldened) = windows_face(family, weight, italic)?;
    if face.family != stand_in(windows.family) || ppem != ppem.round() {
        return None;
    }
    let size = windows.sizes.iter().find(|s| f32::from(s.ppem) == ppem);
    if size.is_none() && !one_face(windows.family) {
        return None;
    }
    type Glyphs = (Arc<HashMap<u16, i32>>, Arc<HashMap<(u16, u16), i32>>);
    type Cache = HashMap<(usize, usize, u8, bool), (Arc<FaceData>, Glyphs)>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    // (One entry, in font units, for every em not measured.)
    let key = (Arc::as_ptr(data) as usize, windows as *const MeasuredFace as usize, size.map_or(0, |s| s.ppem), emboldened);
    let mut cache = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (widths, kerning) = cache
        .entry(key)
        .or_insert_with(|| {
            let glyph = |c| data.glyph_index(c);
            let kerning = size.map(|s| kerning_by_glyph(windows, i32::from(s.ppem), &glyph)).unwrap_or_default();
            (data.clone(), (Arc::new(widths_by_glyph(windows, size, emboldened, &glyph)), Arc::new(kerning)))
        })
        .1
        .clone();
    Some(Measured { face: windows, size, ppem: ppem as i32, emboldened, widths, kerning })
}

/// The em a font asked for as `name` has where Windows picked `ppem` for
/// it (#1261, scripts/windows-oracle/width1377.c round 1261, run
/// 52391317710): MS Shell Dlg's are those of 8 and 10 points (at 96 dpi),
/// 11 pixels for 9 to 12 and 13 for 13 to 15, as MS Sans Serif's strikes,
/// by an em height and by a cell height alike, bold too; smaller and
/// greater ones are as asked. Microsoft Sans Serif by its own name has
/// every em.
pub(super) fn shell_dlg_em(name: &str, ppem: i32) -> i32 {
    match ppem {
        _ if !name.trim().eq_ignore_ascii_case("MS Shell Dlg") => ppem,
        9..=12 => 11,
        13..=15 => 13,
        _ => ppem,
    }
}

/// The family a LOGFONT asks for, for `measured`: the name after
/// FontSubstitutes, or Windows' font for a name no font has
/// (`mapped_family`); None for a vector font. A raster font's name at a
/// charset it is not given at is the font Windows maps it to.
fn asked<'a>(db: &fonts::FontDb, state: &super::State, lf: &LogFont, name: &'a str) -> Option<&'a str> {
    if super::vector_font(lf).is_some() {
        return None;
    }
    let name = super::looked_up_name(lf, name);
    let substituted = fonts::substitute(name.trim());
    Some(if windows_face(substituted, 400, false).is_some() || super::known(db, state, name) { substituted } else { super::mapped_family(lf.pitch, lf.charset) })
}

/// `measured` for a LOGFONT realized as `font`.
pub(super) fn for_logfont(db: &fonts::FontDb, state: &super::State, lf: &LogFont, font: &super::Font) -> Option<Measured> {
    let name = unicode::ansi_to_string(&lf.face);
    let weight = if lf.weight <= 0 { 400 } else { lf.weight };
    measured(asked(db, state, lf, &name)?, weight, lf.italic, &font.face, &font.data, font.ppem)
}

/// The cells a LOGFONT realized as `face` takes by em, as a VDMX table's
/// records (em, yMax, yMin), which an em or cell height picks
/// (`vdmx_pick`): Segoe UI's over Selawik (#1083), and Courier New's and
/// Times New Roman's over their stand-ins from an em of 8 (#1432,
/// scripts/windows-oracle/width1377.c `cells`, run 51143912381: each em's
/// cell from 8 is TEXTMETRIC's at that em, a cell height selects through
/// them as through a VDMX table; at 6 and 7, below the first, and above
/// the table's ems the design ascent and descent scaled, as for a font
/// without one), and Microsoft Sans Serif's, from an em of 8 to 255 (#1261,
/// `big`, run 52399516842). Its cells do not only grow (an em of 30 is 36
/// high, one of 31 35), and a cell height picks among them by their height,
/// not in the order of their ems: 35 the em of 31, where Segoe UI's order
/// would give 29's 33. (Of the cells to 290 four, 255, 268, 278 and
/// 286, are the greater of two ems as high on Windows, here the lesser, a
/// pixel under.) None: the font's own VDMX table, if any.
pub(super) fn cell_records(db: &fonts::FontDb, state: &super::State, lf: &LogFont, face: &Face) -> Option<Vec<(i32, i32, i32)>> {
    let name = unicode::ansi_to_string(&lf.face);
    if super::segoe_ui::stands_in(fonts::substitute(name.trim()), face) {
        return Some(super::segoe_ui::records().collect());
    }
    let windows = face_over(db, state, lf, face)?;
    match windows.family {
        SANS => {
            let mut records: Vec<_> = (8..).zip(measured_data_sans::CELLS).map(|(em, (ascent, descent))| (em, i32::from(ascent), -i32::from(descent))).collect();
            records.sort_by_key(|&(em, high, low)| (high - low, em));
            Some(records)
        }
        "Courier New" | "Times New Roman" => Some(windows.sizes.iter().filter(|s| s.ppem >= 8).map(|s| (i32::from(s.ppem), i32::from(s.cell.0), -i32::from(s.cell.1))).collect()),
        _ => None,
    }
}

/// The measured face a LOGFONT asks for, where `face` is its stand-in.
fn face_over(db: &fonts::FontDb, state: &super::State, lf: &LogFont, face: &Face) -> Option<&'static MeasuredFace> {
    let name = unicode::ansi_to_string(&lf.face);
    let weight = if lf.weight <= 0 { 400 } else { lf.weight };
    let (windows, _) = windows_face(asked(db, state, lf, &name)?, weight, lf.italic)?;
    (face.family == stand_in(windows.family)).then_some(windows)
}

/// What TEXTMETRIC says at an em of the font's units: the cell (ascent and
/// descent), the average and the greatest width.
#[derive(Clone, Copy, Debug)]
pub struct Design {
    pub cell: (f32, f32),
    pub average: i16,
    pub greatest: f32,
}

/// Microsoft Sans Serif's design metrics for a LOGFONT realized as its
/// stand-in, whose own are others (#1261): its cell at the ems without a
/// record, its average and greatest width at every one, and what a width
/// asked for (lfWidth) is of.
pub(super) fn design(db: &fonts::FontDb, state: &super::State, lf: &LogFont, face: &Face) -> Option<Design> {
    face_over(db, state, lf, face).filter(|f| f.family == SANS).map(|_| measured_data_sans::DESIGN)
}

/// The greatest em a cell height lower than the first of `records`'
/// (`cell_records`) can have: 7, the em before 8, where the real fonts'
/// own cells begin (Courier New Bold's cells of 9 and 10, under its 8
/// pixel em's 11, are the 7 pixel em, though the 8 and 9 pixel ems' design
/// cells fit; #1432, run 51143912381; Segoe UI's 9, under its 7 pixel
/// em's 10, is the 7 pixel em, #1083). Any em for a higher cell or
/// without records.
pub(super) fn under_first(records: Option<&[(i32, i32, i32)]>, height: i32) -> i32 {
    match records.and_then(|r| r.first()) {
        Some(&(_, high, low)) if height < high - low => 7,
        _ => i32::MAX,
    }
}

impl super::Font {
    /// Windows' kerning for a font standing in for Segoe UI, Tahoma or
    /// Arial (`Measured::kerning`), upright: what Uniscribe's lines
    /// (DrawText's) kern it by in place of the font's own kerning. None:
    /// the font's own.
    pub fn measured_kerning(&self) -> Option<&Measured> {
        self.measured.as_ref().filter(|_| self.turn == super::Turn::Upright)
    }

    /// Whether the font has a `kern` table on Windows: Microsoft Sans
    /// Serif has none (GetKerningPairsW: 0 pairs, #1261; GetFontLanguageInfo
    /// without GCP_USEKERNING, #829), whatever Liberation Sans has.
    pub(super) fn has_kern_table(&self) -> bool {
        self.data.table(b"kern").is_some() && !self.measured.as_ref().is_some_and(|m| m.face.family == SANS)
    }
}

impl Measured {
    /// What DrawTextW kerns the pair of glyphs by, in pixels (#1420,
    /// scripts/windows-oracle/width1377.c `pairs`, runs 51130964215 and
    /// 51131604575): Segoe UI's regular, bold and semibold faces (the
    /// regular one emboldened at 600 too) and Arial's four by the pairs
    /// their own kerning (GPOS) gives, some of which GetKerningPairs has
    /// not; Tahoma and Segoe UI Italic not at all, though
    /// GetKerningPairs gives them pairs. Each pair's amount in font units
    /// scaled to the em and rounded (floor(amount * em / units + 0.5)),
    /// at every size measured; a line's kerning is its pairs' sum.
    /// GetTextExtentPoint32 and TextOut do not kern.
    pub fn kerning(&self, left: u16, right: u16) -> i32 {
        self.kerning.get(&(left, right)).copied().unwrap_or(0)
    }

    /// Whether Windows emboldens the face (TEXTMETRIC's weight is 700).
    pub fn emboldened(&self) -> bool {
        self.emboldened
    }

    /// The glyph's advance in pixels, where it is one of the measured
    /// characters'.
    pub fn advance(&self, glyph: u16) -> Option<i32> {
        let width = *self.widths.get(&glyph)?;
        let width = if self.size.is_some() { width } else { scaled(width as u16, self.ppem, self.face.upem) };
        Some(width + i32::from(self.emboldened && width > 0))
    }

    /// The least left and right side bearings, where the stand-in's are not
    /// the face's: Microsoft Sans Serif's are 0 (#862, #1261: an edit
    /// control in it has no margins at the ems of 11, 13 and 16, in
    /// Liberation Sans 2 to 3).
    pub fn min_side_bearings(&self) -> Option<(i32, i32)> {
        (self.face.family == SANS).then_some((0, 0))
    }

    /// Whether the face does not have `charset`, and is at ANSI_CHARSET
    /// when asked for at it: Microsoft Sans Serif at JOHAB_CHARSET (#1252,
    /// `testdata/hfont1252-windows.txt`).
    pub(super) fn lacks(&self, charset: u8) -> bool {
        self.face.family == SANS && charset == 130
    }

    /// TEXTMETRIC's ascent and descent at an em height, where measured.
    pub fn cell(&self) -> Option<(i32, i32)> {
        self.size.map(|s| (i32::from(s.cell.0), i32::from(s.cell.1)))
    }

    /// TEXTMETRIC's external leading, average and greatest widths, where
    /// measured; without a size Microsoft Sans Serif's design ones at the
    /// whole em (a cell height's too: 294 is the em of 260, its greatest
    /// width that em's 534, not the cell's scale's 533).
    pub fn widths(&self) -> (i32, i32, i32) {
        let more = i32::from(self.emboldened);
        let (external, average, greatest) = match self.size {
            Some(s) => (i32::from(s.external), i32::from(s.average), i32::from(s.max)),
            None => {
                let at = |units: u16| scaled(units, self.ppem, self.face.upem);
                (0, at(measured_data_sans::DESIGN.average as u16), at(measured_data_sans::DESIGN.greatest as u16))
            }
        };
        (external, average + more, greatest + more)
    }
}

#[cfg(test)]
#[path = "measured_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "measured_sans_tests.rs"]
mod sans_tests;
