//! EnumFontFamiliesEx, EnumFontFamilies and EnumFonts: the callbacks
//! Windows makes, face by face (measured: scripts/windows-oracle/
//! raster1290.c round enum1427, #1427, on Windows Server 2025; replayed
//! by `enum_fonts_tests`).
//!
//! What one callback stands for differs by call:
//! - EnumFontFamiliesEx with a name: each style of the family (Regular,
//!   Bold, Bold Italic, Italic, as the family has them) once per charset
//!   it has at DEFAULT_CHARSET, the styles that have the asked charset
//!   once each at any other; a raster font each size it has.
//! - EnumFontFamiliesEx with no name: each family once per charset (the
//!   first style that has it) at DEFAULT_CHARSET, once at any other.
//! - EnumFontFamilies and EnumFonts with a name: each style (each raster
//!   size) once, at its first charset; with none, each family once.
//!
//! A TrueType face is enumerated at an em of 32 pixels: lfHeight is the
//! cell there and lfWidth the average width (Arial 36 and 14, bold 15),
//! the TEXTMETRIC that size's. A callback returning 0 stops the
//! enumeration; the call returns the last callback's value, 1 if none.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{fonts, ttfont, unicode};

/// The call enumerating, and what it asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumRequest {
    pub call: EnumCall,
    /// The face name asked for (none or empty: every family).
    pub face: Option<Vec<u8>>,
    /// lfCharSet of EnumFontFamiliesEx's LOGFONT (DEFAULT_CHARSET for the
    /// other calls).
    pub charset: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnumCall {
    Ex,
    Families,
    Fonts,
}

impl EnumRequest {
    pub fn new(call: EnumCall, face: Option<Vec<u8>>, charset: u8) -> Self {
        Self { call, face: face.filter(|f| !f.is_empty()), charset }
    }
}

const DEFAULT_CHARSET: u8 = 1;
const OEM_CHARSET: u8 = 255;

/// The charsets a font's code page bits (OS/2 ulCodePageRange1, a
/// FONTSIGNATURE's fsCsb[0]) give it, in the order Windows enumerates
/// them: Western, the Japanese, Korean and Chinese ones, Hebrew, Arabic,
/// Greek, Turkish, Baltic, Central European, Cyrillic, Thai, Vietnamese;
/// Symbol. (Bit 30, OEM, is not one: OEM_CHARSET is enumerated only when
/// asked for, by a measured flag, `TrueTypeStyle::oem`.)
const CODE_PAGES: [(u32, u8, &str); 16] = [
    (0, 0, "Western"),
    (17, 128, "Japanese"),
    (19, 129, "Hangul"),
    (21, 130, "Hangul(Johab)"),
    (18, 134, "CHINESE_GB2312"),
    (20, 136, "CHINESE_BIG5"),
    (5, 177, "Hebrew"),
    (6, 178, "Arabic"),
    (3, 161, "Greek"),
    (4, 162, "Turkish"),
    (7, 186, "Baltic"),
    (1, 238, "Central European"),
    (2, 204, "Cyrillic"),
    (16, 222, "Thai"),
    (8, 163, "Vietnamese"),
    (31, 2, "Symbol"),
];

/// elfScript of a charset.
pub fn script_name(charset: u8) -> &'static str {
    match charset {
        OEM_CHARSET => "OEM/DOS",
        _ => CODE_PAGES.iter().find(|(_, c, _)| *c == charset).map_or("", |(_, _, name)| name),
    }
}

/// The charsets of code page bits, in Windows' order (Western where none).
pub fn charsets_of(csb: u32) -> Vec<u8> {
    let out: Vec<u8> = CODE_PAGES.iter().filter(|(bit, _, _)| csb & (1 << bit) != 0).map(|(_, c, _)| *c).collect();
    if out.is_empty() {
        vec![0]
    } else {
        out
    }
}

/// A TrueType style as Windows has it: its subfamily, weight, code page
/// bits (fsCsb[0]) and whether it is enumerated at OEM_CHARSET.
type TrueTypeStyle = (Style, u16, u32, bool);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Style {
    R,
    B,
    BI,
    I,
}
use Style::*;

impl Style {
    fn name(self) -> &'static str {
        match self {
            R => "Regular",
            B => "Bold",
            BI => "Bold Italic",
            I => "Italic",
        }
    }
}

/// Windows' raster fonts: name, pitch and family, charset, and each size
/// (cell height, average width, weight) in the order Windows enumerates
/// them (two files of most: the 96 and 120 dpi sizes).
const RASTER: [(&str, u8, u8, &[(i32, i32, i32)]); 7] = [
    ("System", 0x22, 0, &[(16, 7, 700)]),
    (
        "Terminal",
        0x31,
        255,
        &[(12, 8, 400), (6, 4, 400), (12, 5, 400), (8, 6, 700), (12, 7, 400), (18, 10, 400), (16, 12, 400), (8, 16, 400), (8, 8, 400), (12, 16, 400), (12, 8, 400)],
    ),
    ("Fixedsys", 0x31, 0, &[(15, 8, 400)]),
    ("Courier", 0x31, 0, &[(13, 8, 400), (16, 9, 400), (20, 12, 400), (16, 9, 400), (20, 12, 400), (25, 15, 400)]),
    (
        "MS Serif",
        0x12,
        0,
        &[
            (13, 5, 400),
            (16, 6, 400),
            (19, 8, 400),
            (21, 9, 400),
            (27, 12, 400),
            (35, 16, 400),
            (16, 6, 400),
            (20, 8, 400),
            (23, 10, 400),
            (27, 12, 400),
            (33, 14, 400),
            (43, 19, 400),
            (10, 4, 400),
            (11, 5, 400),
        ],
    ),
    (
        "MS Sans Serif",
        0x22,
        0,
        &[(13, 5, 400), (16, 7, 400), (20, 8, 400), (24, 9, 400), (29, 12, 400), (37, 16, 400), (16, 7, 400), (20, 8, 400), (25, 10, 400), (29, 12, 400), (36, 15, 400), (46, 20, 400)],
    ),
    (
        "Small Fonts",
        0x22,
        0,
        &[(3, 1, 400), (5, 3, 400), (6, 3, 400), (8, 4, 400), (10, 4, 400), (11, 5, 400), (3, 1, 400), (6, 3, 400), (8, 4, 400), (10, 5, 400), (12, 5, 400), (13, 6, 400)],
    ),
];

/// Windows' vector fonts (OEM_CHARSET only): name, pitch and family, the
/// cell and average width they are enumerated at. OTW draws them with a
/// TrueType family (`ttfont::VECTOR_FONTS`).
const VECTOR: [(&str, u8, i32, i32); 3] = [("Modern", 0x32, 37, 19), ("Roman", 0x12, 37, 22), ("Script", 0x42, 36, 16)];

/// The TrueType families of Windows Server 2025 that OTW has a font
/// standing in for (`fonts::ALIASES`, its own Tahoma, Symbol and
/// Wingdings), in the order Windows enumerates them: name, lfPitchAndFamily
/// and each style as the Windows font has it (the charsets are its
/// own, not the stand-in's).
const TRUETYPE: [(&str, u8, &[TrueTypeStyle]); 42] = [
    ("Arial", 34, &[(R, 400, 0x400001ff, true), (B, 700, 0x400001ff, true), (BI, 700, 0x400001bf, true), (I, 400, 0x400001bf, true)]),
    ("Calibri", 34, &[(R, 400, 0x200001ff, false), (B, 700, 0x200001ff, false), (BI, 700, 0x200001bf, false), (I, 400, 0x200001bf, false)]),
    ("Calibri Light", 34, &[(R, 300, 0x200001ff, false), (I, 300, 0x200001bf, false)]),
    ("Cambria", 18, &[(R, 400, 0x2000019f, false), (B, 700, 0x2000019f, false), (BI, 700, 0x2000019f, false), (I, 400, 0x2000019f, false)]),
    ("Cambria Math", 18, &[(R, 400, 0x2000019f, false)]),
    ("Courier New", 49, &[(R, 400, 0x400001ff, true), (B, 700, 0x400001ff, true), (BI, 700, 0x400001bf, true), (I, 400, 0x400001bf, true)]),
    ("Georgia", 18, &[(R, 400, 0x2000009f, false), (B, 700, 0x2000009f, false), (BI, 700, 0x2000009f, false), (I, 400, 0x2000009f, false)]),
    ("Lucida Console", 49, &[(R, 400, 0x0000001f, true)]),
    ("Malgun Gothic", 34, &[(R, 400, 0x00080001, true), (B, 700, 0x00080001, true)]),
    ("Microsoft JhengHei", 34, &[(R, 400, 0x00100009, false), (B, 700, 0x00100009, false)]),
    ("Microsoft JhengHei UI", 34, &[(R, 400, 0x00100009, false), (B, 700, 0x00100009, false)]),
    ("Microsoft YaHei", 34, &[(R, 400, 0x0004001f, false), (B, 700, 0x0004001f, false)]),
    ("Microsoft YaHei UI", 34, &[(R, 400, 0x0004001f, false), (B, 700, 0x0004001f, false)]),
    ("Segoe Fluent Icons", 18, &[(R, 400, 0x00000001, false)]),
    ("Segoe MDL2 Assets", 18, &[(R, 400, 0x00000001, false)]),
    ("Segoe UI", 34, &[(R, 400, 0x200001ff, true), (B, 700, 0x200001ff, true), (BI, 700, 0x2000019f, true), (I, 400, 0x2000019f, true)]),
    ("Segoe UI Black", 34, &[(R, 900, 0x2000019f, false), (I, 900, 0x2000019f, false)]),
    ("Segoe UI Emoji", 34, &[(R, 400, 0x00000001, false)]),
    ("Segoe UI Light", 34, &[(R, 300, 0x200001ff, true), (I, 300, 0x2000019f, true)]),
    ("Segoe UI Semibold", 34, &[(R, 600, 0x200001ff, false), (I, 600, 0x2000019f, true)]),
    ("Segoe UI Semilight", 34, &[(R, 350, 0x200001ff, true), (I, 350, 0x2000019f, true)]),
    ("Segoe UI Symbol", 34, &[(R, 400, 0x00000001, false)]),
    ("SimSun", 2, &[(R, 400, 0x00040001, false)]),
    ("NSimSun", 49, &[(R, 400, 0x00040001, false)]),
    ("Times New Roman", 18, &[(R, 400, 0x400001ff, true), (B, 700, 0x400001ff, true), (BI, 700, 0x400001bf, true), (I, 400, 0x400001bf, true)]),
    ("Trebuchet MS", 34, &[(R, 400, 0x2000009f, false), (B, 700, 0x2000009f, false), (BI, 700, 0x2000009f, false), (I, 400, 0x2000009f, false)]),
    ("Verdana", 34, &[(R, 400, 0x2000019f, false), (B, 700, 0x2000019f, false), (BI, 700, 0x2000019f, false), (I, 400, 0x2000019f, false)]),
    ("Wingdings", 2, &[(R, 400, 0x80000000, false)]),
    ("Yu Gothic UI", 34, &[(R, 400, 0x2002009f, false), (B, 700, 0x2002009f, false)]),
    ("Consolas", 49, &[(R, 400, 0x6000019f, true), (B, 700, 0x6000019f, true), (BI, 700, 0x6000019f, true), (I, 400, 0x6000019f, true)]),
    ("Gulim", 34, &[(R, 400, 0x4008009f, true)]),
    ("Dotum", 34, &[(R, 400, 0x4008009f, true)]),
    ("Lucida Sans Unicode", 34, &[(R, 400, 0x200000bf, true)]),
    ("Microsoft Sans Serif", 34, &[(R, 400, 0x200101ff, true)]),
    ("MingLiU", 49, &[(R, 400, 0x00100001, false)]),
    ("PMingLiU", 18, &[(R, 400, 0x00100001, false)]),
    ("MS Gothic", 49, &[(R, 400, 0x4002009f, true)]),
    ("MS UI Gothic", 34, &[(R, 400, 0x4002009f, true)]),
    ("MS PGothic", 34, &[(R, 400, 0x4002009f, true)]),
    ("Symbol", 18, &[(R, 400, 0x80000000, false)]),
    ("Tahoma", 34, &[(R, 400, 0x200101ff, true), (B, 700, 0x200101ff, true)]),
    ("Yu Gothic", 34, &[(R, 400, 0x2002009f, false), (B, 700, 0x2002009f, false)]),
];

/// The families of OTW's shipped fonts that stand in for no Windows font
/// (docs/fonts.md): listed among every family under their own names, after
/// Windows', as a font installed on Windows is (#2478). A program is told of
/// the stand-ins (Liberation Sans, Selawik) by the Windows names alone.
pub(super) const SHIPPED: [&str; 2] = ["Source Sans 3", "Source Sans 3 Semibold"];

/// Families whose regular face's full name has the style in it.
const FULL_REGULAR: [&str; 2] = ["Yu Gothic", "Yu Gothic UI"];

/// One style of a family, as enumerated.
#[derive(Clone, Debug)]
struct EnumStyle {
    weight: i32,
    italic: bool,
    /// elfStyle ("" for a raster or vector font).
    style: String,
    /// elfFullName.
    full: String,
    charsets: Vec<u8>,
    oem: bool,
    /// fsCsb[0].
    csb: u32,
    /// A raster or vector font's cell and average width (a TrueType
    /// face's come from its em of 32).
    size: Option<(i32, i32)>,
    /// ntmFlags: NTM_ITALIC, NTM_BOLD, NTM_REGULAR by the style's name
    /// (Segoe UI Semibold and Black are NTM_REGULAR), and
    /// NTM_NONNEGATIVE_AC for a raster font; not the bits of the font
    /// file (NTM_DSIG, NTM_TT_OPENTYPE: Server 2022's Segoe UI has them,
    /// 2025's not).
    flags: u32,
}

impl EnumStyle {
    fn has(&self, charset: u8) -> bool {
        self.charsets.contains(&charset) || (charset == OEM_CHARSET && self.oem)
    }
}

/// A family as enumerated: the name it is enumerated under, the name its
/// fonts are found by, its font type (RASTER_FONTTYPE 1, TRUETYPE 4, a
/// vector font 0), lfPitchAndFamily and styles (a raster font's sizes).
#[derive(Clone, Debug)]
struct EnumFamily {
    name: String,
    lookup: String,
    kind: u32,
    pitch: Option<u8>,
    styles: Vec<EnumStyle>,
}

fn raster_family(name: &str, (face, pitch, charset, sizes): (&str, u8, u8, &[(i32, i32, i32)])) -> EnumFamily {
    let styles = sizes
        .iter()
        .map(|&(height, width, weight)| EnumStyle {
            weight,
            italic: false,
            style: String::new(),
            full: face.to_string(),
            charsets: vec![charset],
            oem: false,
            csb: 0,
            size: Some((height, width)),
            flags: if weight >= 700 { 0x1_0020 } else { 0x1_0040 },
        })
        .collect();
    EnumFamily { name: name.to_string(), lookup: face.to_string(), kind: 1, pitch: Some(pitch), styles }
}

fn vector_family(name: &str, (face, pitch, height, width): (&str, u8, i32, i32)) -> EnumFamily {
    let style = EnumStyle {
        weight: 400,
        italic: false,
        style: String::new(),
        full: face.to_string(),
        charsets: vec![OEM_CHARSET],
        oem: false,
        csb: 0,
        size: Some((height, width)),
        flags: 0x40,
    };
    EnumFamily { name: name.to_string(), lookup: face.to_string(), kind: 0, pitch: Some(pitch), styles: vec![style] }
}

/// elfFullName of a style of the Windows family `face`.
fn full_name(face: &str, style: Style) -> String {
    if style == R && !FULL_REGULAR.contains(&face) {
        face.to_string()
    } else {
        format!("{face} {}", style.name())
    }
}

/// A style of a Windows TrueType family, by the names it is enumerated
/// under.
#[derive(Clone, Debug)]
pub struct WindowsStyle {
    pub family: &'static str,
    /// elfFullName: the name its file has in the registry's Fonts key.
    pub full: String,
    pub weight: u16,
    /// The family's bold style (not Segoe UI Semibold's or Black's own).
    pub bold: bool,
    pub italic: bool,
}

/// Every style of the Windows TrueType families OTW enumerates.
pub fn truetype_styles() -> Vec<WindowsStyle> {
    let of = |&(family, _, styles): &(&'static str, u8, &'static [TrueTypeStyle])| {
        styles.iter().map(move |&(style, weight, _, _)| WindowsStyle { family, full: full_name(family, style), weight, bold: matches!(style, B | BI), italic: matches!(style, BI | I) })
    };
    TRUETYPE.iter().flat_map(of).collect()
}

fn truetype_family(name: &str, (face, pitch, styles): (&str, u8, &[TrueTypeStyle])) -> EnumFamily {
    let styles = styles
        .iter()
        .map(|&(style, weight, csb, oem)| EnumStyle {
            weight: i32::from(weight),
            italic: matches!(style, BI | I),
            style: style.name().to_string(),
            full: full_name(face, style),
            charsets: charsets_of(csb),
            oem,
            csb,
            size: None,
            flags: style_flags(style.name()),
        })
        .collect();
    EnumFamily { name: name.to_string(), lookup: face.to_string(), kind: 4, pitch: Some(pitch), styles }
}

/// Whether OTW has a font for a Windows TrueType family.
fn has_font(db: &fonts::FontDb, name: &str) -> bool {
    db.family_index(name).is_some() || !name.is_empty() && db.faces.iter().any(|f| f.win_family.eq_ignore_ascii_case(name))
}

/// The family of Windows' (`RASTER`, `VECTOR`, `TRUETYPE`) called `name`,
/// enumerated under `as_name`.
fn windows_family(db: &fonts::FontDb, name: &str, as_name: &str) -> Option<EnumFamily> {
    let named = |n: &str| n.eq_ignore_ascii_case(name);
    if let Some(r) = RASTER.iter().find(|r| named(r.0)) {
        return Some(raster_family(as_name, *r));
    }
    if let Some(v) = VECTOR.iter().find(|v| named(v.0)) {
        return Some(vector_family(as_name, *v));
    }
    TRUETYPE.iter().find(|t| named(t.0) && has_font(db, t.0)).map(|t| truetype_family(as_name, *t))
}

/// A family OTW has that Windows' list does not (a font the program
/// added, a family of OTW's fonts asked for by its name): its styles the
/// faces the family's regular, bold, bold italic and italic select, each
/// with its own subfamily, full name and code page bits (OEM_CHARSET
/// where they have bit 30).
fn own_family(ctx: &ApiContext, name: &str) -> Option<EnumFamily> {
    let shared = ctx.shared.borrow();
    let mut styles: Vec<EnumStyle> = Vec::new();
    let mut seen: Vec<(String, u32)> = Vec::new();
    let mut cff = false;
    for (weight, italic) in [(400, false), (700, false), (700, true), (400, true)] {
        let lf = enum_logfont(name, -32, 0, weight, italic, 0);
        let Some(font) = ttfont::Font::realize(&shared.ttfont, &lf) else { continue };
        let face = &font.face;
        let same = |n: &str| n.eq_ignore_ascii_case(name);
        if !(same(&face.win_family) || same(&face.family) || same(&face.full_name)) && db_alias_of(name).is_none() {
            continue;
        }
        let key = (face.full_name.clone(), face.index);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let csb = os2_u32(&font, 78).unwrap_or(1);
        let italic = face.style != 0;
        let style = if face.win_subfamily.is_empty() {
            match (face.weight >= 600, italic) {
                (false, false) => R,
                (true, false) => B,
                (true, true) => BI,
                (false, true) => I,
            }
            .name()
            .to_string()
        } else {
            face.win_subfamily.clone()
        };
        styles.push(EnumStyle {
            weight: face.weight as i32,
            italic,
            full: face.full_name.clone(),
            charsets: charsets_of(csb),
            oem: csb & (1 << 30) != 0,
            csb,
            size: None,
            // (A CFF face: NTM_PS_OPENTYPE, and DEVICE_FONTTYPE below;
            // scripts/windows-oracle/cff2443.c, #2443.)
            flags: style_flags(&style) | if font.data.is_cff() { 0x2_0000 } else { 0 },
            style,
        });
        cff = font.data.is_cff();
    }
    (!styles.is_empty()).then(|| EnumFamily { name: name.to_string(), lookup: name.to_string(), kind: if cff { 2 } else { 4 }, pitch: None, styles })
}

/// The Windows name `name` stands for in OTW's fonts (`fonts::ALIASES`).
fn db_alias_of(name: &str) -> Option<&'static str> {
    fonts::ALIASES.iter().find(|(alias, _)| alias.eq_ignore_ascii_case(name)).map(|(alias, _)| *alias)
}

/// The families enumerated for a name: Windows' family of that name, or
/// the one a FontSubstitutes name stands for (enumerated under the name
/// asked for: MS Shell Dlg is Microsoft Sans Serif's, Helv MS Sans
/// Serif's), or a font OTW has by that name.
fn families_named(ctx: &ApiContext, name: &str) -> Vec<EnumFamily> {
    let db = fonts::db();
    if let Some(family) = windows_family(db, name, name) {
        return vec![family];
    }
    let substitute = fonts::SUBSTITUTES.iter().find(|(from, _)| from.eq_ignore_ascii_case(name)).map(|(_, to)| *to);
    if let Some(family) = substitute.and_then(|to| windows_family(db, to, name)) {
        return vec![family];
    }
    let known = ttfont::more_families(ctx, Some(unicode::string_to_ansi(name).as_slice()));
    if known.iter().any(|n| unicode::ansi_to_string(n).eq_ignore_ascii_case(name)) {
        return own_family(ctx, name).into_iter().collect();
    }
    Vec::new()
}

/// Every family: Windows' that OTW has, in Windows' order (the raster
/// fonts, the vector fonts, the TrueType families), then OTW's own that
/// stand in for none (`SHIPPED`) and the enumerable fonts the program
/// added.
fn all_families(ctx: &ApiContext) -> Vec<EnumFamily> {
    let db = fonts::db();
    let mut out: Vec<EnumFamily> = RASTER.iter().map(|r| raster_family(r.0, *r)).collect();
    out.extend(VECTOR.iter().map(|v| vector_family(v.0, *v)));
    out.extend(TRUETYPE.iter().filter(|t| has_font(db, t.0)).map(|t| truetype_family(t.0, *t)));
    out.extend(SHIPPED.iter().filter(|name| has_font(db, name)).filter_map(|name| own_family(ctx, name)));
    for name in ttfont::more_families(ctx, None) {
        let name = unicode::ansi_to_string(&name);
        if !out.iter().any(|f| f.name.eq_ignore_ascii_case(&name)) {
            out.extend(own_family(ctx, &name));
        }
    }
    out
}

/// The (style, charset) pairs a family gets a callback for.
fn callbacks_of(family: &EnumFamily, request: &EnumRequest, named: bool) -> Vec<(usize, u8)> {
    let styles = &family.styles;
    let first = |s: &EnumStyle| s.charsets[0];
    match (request.call, named) {
        (EnumCall::Ex, true) if request.charset == DEFAULT_CHARSET => {
            styles.iter().enumerate().flat_map(|(i, s)| s.charsets.iter().map(move |&c| (i, c))).collect()
        }
        (EnumCall::Ex, true) => styles.iter().enumerate().filter(|(_, s)| s.has(request.charset)).map(|(i, _)| (i, request.charset)).collect(),
        (EnumCall::Ex, false) if request.charset == DEFAULT_CHARSET => {
            // Each charset of the family's (in Windows' order) with the
            // first style that has it.
            let mut charsets: Vec<u8> = Vec::new();
            for &(_, c, _) in CODE_PAGES.iter() {
                if styles.iter().any(|s| s.charsets.contains(&c)) {
                    charsets.push(c);
                }
            }
            if styles.iter().any(|s| s.charsets.contains(&OEM_CHARSET)) {
                charsets.push(OEM_CHARSET);
            }
            charsets.into_iter().filter_map(|c| styles.iter().position(|s| s.charsets.contains(&c)).map(|i| (i, c))).collect()
        }
        (EnumCall::Ex, false) => styles.iter().position(|s| s.has(request.charset)).map(|i| (i, request.charset)).into_iter().collect(),
        (_, true) => styles.iter().enumerate().map(|(i, s)| (i, first(s))).collect(),
        (_, false) => styles.first().map(|s| (0, first(s))).into_iter().collect(),
    }
}

fn enum_logfont(face: &str, height: i32, width: i32, weight: i32, italic: bool, charset: u8) -> LogFont {
    LogFont {
        height,
        width,
        escapement: 0,
        weight,
        italic,
        underline: false,
        strike: false,
        charset,
        pitch: 0,
        quality: 1,
        orientation: 0,
        out_precision: 3,
        clip_precision: 2,
        face: unicode::string_to_ansi(face),
    }
}

/// A u32 of a TrueType font's OS/2 table, big-endian, if it has one.
fn os2_u32(font: &ttfont::Font, at: usize) -> Option<u32> {
    let table = font.data.table(b"OS/2")?;
    let b = table.get(at..at + 4)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// One callback's arguments: the font type, the LOGFONT, elfFullName,
/// elfStyle, elfScript and NEWTEXTMETRICEX's parts.
#[derive(Clone, Debug)]
pub struct EnumCallback {
    pub kind: u32,
    pub logfont: LogFont,
    pub full: String,
    pub style: String,
    pub script: &'static str,
    /// TEXTMETRICW and TEXTMETRICA, without the NEWTEXTMETRIC fields.
    tm_w: Vec<u8>,
    tm_a: Vec<u8>,
    /// ntmFlags, ntmSizeEM, ntmCellHeight, ntmAvgWidth.
    pub ntm: [u32; 4],
    /// fsUsb[0..4], fsCsb[0..2].
    pub signature: [u32; 6],
}

/// The metrics of a style: TEXTMETRICW, TEXTMETRICA, the LOGFONT's cell
/// and width, NEWTEXTMETRIC's size fields and the font signature but its
/// fsCsb[0].
struct StyleMetrics {
    tm_w: Vec<u8>,
    tm_a: Vec<u8>,
    cell: (i32, i32),
    pitch: u8,
    sizes: [u32; 3],
    usb: [u32; 4],
    csb1: u32,
}

fn style_metrics(ctx: &ApiContext, family: &EnumFamily, style: &EnumStyle) -> StyleMetrics {
    if let Some((height, width)) = style.size.filter(|_| family.kind == 1) {
        // A raster font's size: OTW's bitmap face of that cell.
        let mut lf = enum_logfont(&family.lookup, height, width, style.weight, false, style.charsets[0]);
        lf.out_precision = 1;
        let mut tm = super::font::textmetric_bytes(&lf);
        // The size's own file's aspect, 96 or 120 (#1494).
        let index = family.styles.iter().position(|s| core::ptr::eq(s, style)).unwrap_or(0);
        let dpi = super::aspect::enum_dpi(&family.lookup, index);
        tm[36..40].copy_from_slice(&dpi.to_le_bytes());
        tm[40..44].copy_from_slice(&dpi.to_le_bytes());
        let mut tm_w = tm[..44].to_vec();
        let chars = super::font::textmetric_wide_chars(&lf, [tm[44], tm[45], tm[46], tm[47]]);
        tm_w.extend(chars.iter().flat_map(|c| c.to_le_bytes()));
        tm_w.extend_from_slice(&tm[48..53]);
        tm_w.resize(60, 0);
        let mut tm_a = tm[..53].to_vec();
        tm_a.resize(56, 0);
        return StyleMetrics { tm_w, tm_a, cell: (height, width), pitch: family.pitch.unwrap_or(0x22), sizes: [0; 3], usb: [0; 4], csb1: 0 };
    }
    // A TrueType face (and a vector font, drawn with one) at the em of 32.
    let height = style.size.map_or(-32, |(height, _)| height);
    let lf = enum_logfont(&family.lookup, height, 0, style.weight, style.italic, style.charsets[0]);
    let shared = ctx.shared.borrow();
    let Some(font) = ttfont::Font::realize(&shared.ttfont, &lf) else {
        return StyleMetrics { tm_w: vec![0; 60], tm_a: vec![0; 56], cell: style.size.unwrap_or((32, 16)), pitch: family.pitch.unwrap_or(0x22), sizes: [0; 3], usb: [0; 4], csb1: 0 };
    };
    let mut tm = font.text_metrics();
    tm.weight = style.weight;
    tm.italic = style.italic;
    let cell = style.size.unwrap_or((tm.height, tm.average_width));
    // lfPitchAndFamily: the family's, VARIABLE_PITCH or FIXED_PITCH by
    // TMPF_FIXED_PITCH (set where the pitch varies).
    let pitch = family.pitch.unwrap_or((tm.pitch_and_family & 0xF0) | if tm.pitch_and_family & 1 != 0 { 2 } else { 1 });
    let os2_i16 = |at: usize| font.data.table(b"OS/2").and_then(|t| t.get(at..at + 2)).map_or(0, |b| i16::from_be_bytes([b[0], b[1]]));
    let face = &font.face;
    let sizes = [u32::from(face.units_per_em), u32::from(face.win_ascent) + u32::from(face.win_descent), os2_i16(2).max(0) as u32];
    let usb = [42, 46, 50, 54].map(|at| os2_u32(&font, at).unwrap_or(0));
    StyleMetrics { tm_w: tm.bytes_w(), tm_a: tm.bytes_a(), cell, pitch, sizes, usb, csb1: os2_u32(&font, 82).unwrap_or(0) }
}

/// ntmFlags of a TrueType style by its name.
fn style_flags(style: &str) -> u32 {
    let bold = style.contains("Bold");
    let italic = style.contains("Italic") || style.contains("Oblique");
    match (bold, italic) {
        (false, false) => 0x40,
        (true, false) => 0x20,
        (bold, true) => 0x01 | if bold { 0x20 } else { 0 },
    }
}

/// Every callback EnumFontFamilies(Ex) or EnumFonts makes for `request`,
/// in order.
pub fn enum_callbacks(ctx: &ApiContext, request: &EnumRequest) -> Vec<EnumCallback> {
    let named = request.face.as_ref().map(|f| unicode::ansi_to_string(f));
    let families = match &named {
        Some(name) => families_named(ctx, name.trim()),
        None => all_families(ctx),
    };
    let mut out = Vec::new();
    for family in &families {
        let pairs = callbacks_of(family, request, named.is_some());
        let mut metrics: Vec<Option<StyleMetrics>> = (0..family.styles.len()).map(|_| None).collect();
        for (index, charset) in pairs {
            let style = &family.styles[index];
            let m = metrics[index].get_or_insert_with(|| style_metrics(ctx, family, style));
            let mut logfont = enum_logfont(&family.name, m.cell.0, m.cell.1, style.weight, style.italic, charset);
            logfont.pitch = m.pitch;
            if family.kind == 1 {
                logfont.out_precision = 1;
            }
            let (mut tm_w, mut tm_a) = (m.tm_w.clone(), m.tm_a.clone());
            // tmItalic 255 where italic, tmCharSet the one enumerated.
            tm_w[52] = if style.italic { 255 } else { 0 };
            tm_w[56] = charset;
            tm_a[48] = if style.italic { 255 } else { 0 };
            tm_a[52] = charset;
            out.push(EnumCallback {
                kind: family.kind,
                logfont,
                full: style.full.clone(),
                style: style.style.clone(),
                script: script_name(charset),
                tm_w,
                tm_a,
                ntm: [style.flags, m.sizes[0], m.sizes[1], m.sizes[2]],
                signature: [m.usb[0], m.usb[1], m.usb[2], m.usb[3], style.csb, m.csb1],
            });
        }
    }
    out
}

/// A string as a fixed array of `chars` characters, wide or ANSI.
fn text_field(text: &[u8], chars: usize, wide: bool) -> Vec<u8> {
    if wide {
        let mut units = unicode::ansi_to_wide(text);
        units.truncate(chars - 1);
        units.resize(chars, 0);
        units.iter().flat_map(|u| u.to_le_bytes()).collect()
    } else {
        let mut bytes = text.to_vec();
        bytes.truncate(chars - 1);
        bytes.resize(chars, 0);
        bytes
    }
}

impl EnumCallback {
    /// ENUMLOGFONTEXW (348 bytes) or ENUMLOGFONTEXA (188).
    pub fn elf_bytes(&self, wide: bool) -> Vec<u8> {
        let mut lf = super::font::logfont_bytes(&self.logfont);
        if self.logfont.italic {
            lf[20] = 255;
        }
        let mut out = lf[..28].to_vec();
        out.extend(text_field(&self.logfont.face, 32, wide));
        out.extend(text_field(&unicode::string_to_ansi(&self.full), 64, wide));
        out.extend(text_field(&unicode::string_to_ansi(&self.style), 32, wide));
        out.extend(text_field(self.script.as_bytes(), 32, wide));
        out
    }

    /// NEWTEXTMETRICEXW (100 bytes) or NEWTEXTMETRICEXA (96).
    pub fn ntm_bytes(&self, wide: bool) -> Vec<u8> {
        let mut out = if wide { self.tm_w.clone() } else { self.tm_a.clone() };
        out.extend(self.ntm.iter().chain(self.signature.iter()).flat_map(|v| v.to_le_bytes()));
        out
    }
}

/// EnumFontFamiliesEx, EnumFontFamilies, EnumFonts: call `callback(
/// ENUMLOGFONTEX*, NEWTEXTMETRICEX*, type, lparam)` for each callback
/// `enum_callbacks` gives, with Unicode structures when `wide`, until one
/// returns 0. Returns the last callback's value, 1 where none was made.
pub fn enum_font_families(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &EnumRequest, callback: u32, lparam: u64, wide: bool) -> u32 {
    let callbacks = enum_callbacks(ctx, request);
    let buffer = ctx.shared.borrow_mut().heap.alloc(512).unwrap_or(0);
    if buffer == 0 {
        return 0;
    }
    let tm_offset = if wide { 348 } else { 188 };
    let mut result = 1;
    for entry in callbacks {
        let _ = memory.write_bytes(buffer, &entry.elf_bytes(wide));
        let _ = memory.write_bytes(buffer + tm_offset, &entry.ntm_bytes(wide));
        match memory.call_guest_wide(callback, &[u64::from(buffer), u64::from(buffer + tm_offset), u64::from(entry.kind), lparam]) {
            Some(value) => {
                result = value as u32;
                if result == 0 {
                    break;
                }
            }
            None => break,
        }
    }
    ctx.shared.borrow_mut().heap.free(buffer);
    result
}
