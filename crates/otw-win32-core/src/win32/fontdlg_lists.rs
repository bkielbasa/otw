//! What the Font dialog lists (#2466): the faces, a face's styles, sizes
//! and scripts, and the colours, as comdlg32's dialog has them (measured:
//! `scripts/windows-oracle/font2466.c`, kept in
//! `testdata/font2466-windows.txt`).
//!
//! * The faces are the families EnumFontFamiliesEx enumerates, sorted by
//!   name; CF_FIXEDPITCHONLY keeps the fixed-pitch ones, CF_TTONLY the
//!   TrueType ones, CF_SCALABLEONLY drops the raster fonts,
//!   CF_NOVECTORFONTS the vector ones, CF_SCRIPTSONLY those with only the
//!   Symbol or OEM charset, CF_NOVERTFONTS the `@` ones, CF_SELECTSCRIPT
//!   keeps those with lfCharSet.
//! * A face's styles are the ones it has, lightest first and upright
//!   before italic (Arial: Regular, Italic, Bold, Bold Italic), then the
//!   ones GDI makes of them unless CF_NOSIMULATIONS: "Oblique" where the
//!   regular has no italic, "Bold" where there is none, "Bold Oblique"
//!   (Tahoma: Regular, Bold, Oblique, Bold Oblique; System: Bold, Bold
//!   Oblique; a raster font: Regular, Oblique, Bold, Bold Oblique). With
//!   no face chosen the list is Regular, Italic, Bold, Bold Italic.
//! * A TrueType or vector face's sizes are 8 to 72 points; a raster
//!   font's are the ones its files have; CF_LIMITSIZE keeps those from
//!   nSizeMin to nSizeMax.
//! * The scripts are the face's charsets, in GDI's order.
//! * The colours are the sixteen of the VGA palette, by name, and
//!   "Custom" after them for another rgbColors.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gdi::{enum_callbacks, EnumCall, EnumRequest};
use crate::win32::{unicode, ApiContext};

pub const CF_LIMITSIZE: u32 = 0x2000;
pub const CF_FIXEDPITCHONLY: u32 = 0x4000;
pub const CF_NOVECTORFONTS: u32 = 0x800;
pub const CF_SCRIPTSONLY: u32 = 0x400;
pub const CF_NOSIMULATIONS: u32 = 0x1000;
pub const CF_SCALABLEONLY: u32 = 0x2_0000;
pub const CF_TTONLY: u32 = 0x4_0000;
pub const CF_SELECTSCRIPT: u32 = 0x40_0000;
pub const CF_NOVERTFONTS: u32 = 0x100_0000;

const DEFAULT_CHARSET: u8 = 1;
const SYMBOL_CHARSET: u8 = 2;
const OEM_CHARSET: u8 = 255;

/// A face of the list: its name, its kind (RASTER_FONTTYPE 1,
/// TRUETYPE_FONTTYPE 4, a vector font 0), lfPitchAndFamily and charsets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Family {
    pub name: String,
    pub kind: u32,
    pub pitch: u8,
    pub charsets: Vec<u8>,
}

/// A style of a face: its name, lfWeight, whether it is italic, and
/// whether GDI makes it of another (SIMULATED_FONTTYPE).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Style {
    pub name: String,
    pub weight: i32,
    pub italic: bool,
    pub simulated: bool,
}

impl Style {
    fn new(name: &str, weight: i32, italic: bool, simulated: bool) -> Self {
        Self { name: name.into(), weight, italic, simulated }
    }

    pub fn bold(&self) -> bool {
        self.weight >= 600
    }
}

/// What a face offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FaceInfo {
    pub styles: Vec<Style>,
    /// In points.
    pub sizes: Vec<i32>,
    /// lfCharSet and the script's name.
    pub scripts: Vec<(u8, String)>,
}

/// The sizes of a TrueType or vector face, in points.
pub const SIZES: [i32; 16] = [8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72];

/// The sizes Windows lists for its raster fonts at 96 DPI (both of a
/// font's files, the 96 and the 120 DPI one).
const RASTER_SIZES: [(&str, &[i32]); 5] =
    [("MS Sans Serif", &[8, 10, 12, 14, 15, 17, 18, 23, 24, 30]), ("Courier", &[10, 12, 15, 19]), ("System", &[10]), ("Terminal", &[5, 6, 9, 12, 14]), ("Fixedsys", &[9])];

/// The colours: COLORREF and name.
pub const COLOURS: [(u32, &str); 16] = [
    (0x000000, "Black"),
    (0x000080, "Maroon"),
    (0x008000, "Green"),
    (0x008080, "Olive"),
    (0x800000, "Navy"),
    (0x800080, "Purple"),
    (0x808000, "Teal"),
    (0x808080, "Gray"),
    (0xC0C0C0, "Silver"),
    (0x0000FF, "Red"),
    (0x00FF00, "Lime"),
    (0x00FFFF, "Yellow"),
    (0xFF0000, "Blue"),
    (0xFF00FF, "Fuchsia"),
    (0xFFFF00, "Aqua"),
    (0xFFFFFF, "White"),
];

/// The styles listed with no face chosen.
pub fn plain_styles() -> Vec<Style> {
    vec![Style::new("Regular", 400, false, false), Style::new("Italic", 400, true, false), Style::new("Bold", 700, false, false), Style::new("Bold Italic", 700, true, false)]
}

/// The faces the dialog lists for `flags`; `charset` is lfCharSet for
/// CF_SELECTSCRIPT.
pub fn families(ctx: &ApiContext, flags: u32, charset: u8) -> Vec<Family> {
    let mut out: Vec<Family> = Vec::new();
    for entry in enum_callbacks(ctx, &EnumRequest::new(EnumCall::Ex, None, DEFAULT_CHARSET)) {
        let name = unicode::ansi_to_string(&entry.logfont.face);
        match out.iter_mut().find(|family| family.name == name) {
            Some(family) => {
                if !family.charsets.contains(&entry.logfont.charset) {
                    family.charsets.push(entry.logfont.charset);
                }
            }
            None => out.push(Family { name, kind: entry.kind, pitch: entry.logfont.pitch, charsets: vec![entry.logfont.charset] }),
        }
    }
    out.retain(|family| listed(family, flags, charset));
    out.sort_by_key(|family| family.name.to_lowercase());
    out
}

/// Whether `flags` let a face into the list.
pub fn listed(family: &Family, flags: u32, charset: u8) -> bool {
    let has = |flag: u32| flags & flag != 0;
    // (lfPitchAndFamily's low bits: FIXED_PITCH is 1.)
    !(has(CF_FIXEDPITCHONLY) && family.pitch & 3 != 1
        || has(CF_TTONLY) && family.kind != 4
        || has(CF_SCALABLEONLY) && family.kind == 1
        || has(CF_NOVECTORFONTS) && family.kind == 0
        || has(CF_SCRIPTSONLY) && family.charsets.iter().all(|c| matches!(*c, SYMBOL_CHARSET | OEM_CHARSET))
        || has(CF_NOVERTFONTS) && family.name.starts_with('@')
        || has(CF_SELECTSCRIPT) && !family.charsets.contains(&charset))
}

/// The styles a face has (`real`: weight and italic, with the name its
/// font gives it, empty for none) and the ones made of them.
pub fn styles_of(real: &[(i32, bool, String)], simulations: bool) -> Vec<Style> {
    let mut styles: Vec<Style> = Vec::new();
    for (weight, italic, name) in real {
        if styles.iter().any(|style| style.weight == *weight && style.italic == *italic) {
            continue;
        }
        let name = match (name.is_empty(), *weight >= 600, *italic) {
            (false, _, _) => name.as_str(),
            (true, false, false) => "Regular",
            (true, false, true) => "Italic",
            (true, true, false) => "Bold",
            (true, true, true) => "Bold Italic",
        };
        styles.push(Style::new(name, *weight, *italic, false));
    }
    styles.sort_by_key(|style| (style.weight, style.italic));
    if simulations {
        let has = |styles: &[Style], bold: bool, italic: bool| styles.iter().any(|style| style.bold() == bold && style.italic == italic);
        let regular = has(&styles, false, false);
        if regular && !has(&styles, false, true) {
            styles.push(Style::new("Oblique", 400, true, true));
        }
        if regular && !has(&styles, true, false) {
            styles.push(Style::new("Bold", 700, false, true));
        }
        if !has(&styles, true, true) {
            styles.push(Style::new("Bold Oblique", 700, true, true));
        }
    }
    styles
}

/// `sizes` within CF_LIMITSIZE's nSizeMin and nSizeMax.
pub fn limited(sizes: &[i32], flags: u32, (least, most): (i32, i32)) -> Vec<i32> {
    sizes.iter().copied().filter(|size| flags & CF_LIMITSIZE == 0 || (least..=most).contains(size)).collect()
}

/// What `family` offers, for `flags` and the size limits, on a screen of
/// `dpi`.
pub fn face_info(ctx: &ApiContext, family: &Family, flags: u32, limits: (i32, i32), dpi: i32) -> FaceInfo {
    let entries = enum_callbacks(ctx, &EnumRequest::new(EnumCall::Ex, Some(unicode::string_to_ansi(&family.name)), DEFAULT_CHARSET));
    let real: Vec<(i32, bool, String)> = entries.iter().map(|entry| (entry.logfont.weight, entry.logfont.italic, entry.style.clone())).collect();
    let mut scripts: Vec<(u8, String)> = Vec::new();
    for entry in &entries {
        if !scripts.iter().any(|(charset, _)| *charset == entry.logfont.charset) {
            scripts.push((entry.logfont.charset, entry.script.to_string()));
        }
    }
    let sizes = if family.kind == 1 {
        match RASTER_SIZES.iter().find(|(name, _)| name.eq_ignore_ascii_case(&family.name)) {
            Some((_, sizes)) => sizes.to_vec(),
            None => {
                // Each size's em (its cell less the internal leading) in
                // points: TEXTMETRIC's tmHeight and tmInternalLeading.
                let mut sizes: Vec<i32> = entries
                    .iter()
                    .filter_map(|entry| {
                        let tm = entry.ntm_bytes(true);
                        let field = |at: usize| tm.get(at..at + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                        Some(mul_div(field(0)? - field(12)?, 72, dpi))
                    })
                    .filter(|size| *size > 0)
                    .collect();
                sizes.sort_unstable();
                sizes.dedup();
                sizes
            }
        }
    } else {
        SIZES.to_vec()
    };
    FaceInfo { styles: styles_of(&real, flags & CF_NOSIMULATIONS == 0), sizes: limited(&sizes, flags, limits), scripts }
}

/// MulDiv: `a * b / c`, rounded to the nearest, halves away from zero.
pub fn mul_div(a: i32, b: i32, c: i32) -> i32 {
    if c == 0 {
        return -1;
    }
    let (product, divisor) = (i64::from(a) * i64::from(b), i64::from(c));
    let half = divisor.abs() / 2;
    let rounded = (product.abs() + half) / divisor.abs();
    (if (product < 0) != (divisor < 0) { -rounded } else { rounded }) as i32
}

#[cfg(test)]
#[path = "fontdlg_lists_tests.rs"]
mod tests;
