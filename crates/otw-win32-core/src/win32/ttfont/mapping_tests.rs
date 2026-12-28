//! The font of a LOGFONT with no name or a name no font has, MS Shell Dlg
//! and the vector fonts (#1252): `testdata/hfont1252-windows.txt` is what
//! scripts/windows-oracle/hfont1252.c printed on Windows Server 2025 (run
//! 50870800072; Server 2022 the same but for the fonts noted in
//! scripts/windows-oracle/notes/hfont1252.md): for no name and a name no
//! font has with twelve lfPitchAndFamily values and nineteen charsets,
//! then MS Shell Dlg, Modern, Roman and Script with each charset, the face
//! GetTextFace answers and TEXTMETRIC at lfHeight 0, -11, -16 and 13.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/hfont1252-windows.txt");

/// TMPF_VECTOR and TMPF_TRUETYPE of tmPitchAndFamily.
const VECTOR: i32 = 2;
const TRUETYPE: i32 = 4;

/// A line of the probe: the name, lfPitchAndFamily, charset and height
/// asked for, the face GetTextFace answered and TEXTMETRIC (height,
/// ascent, descent, internal and external leading, average and greatest
/// width, pitch and family, charset).
struct Line {
    name: String,
    pitch: u8,
    charset: u8,
    height: i32,
    face: String,
    tm: Vec<i32>,
}

fn measured() -> Vec<Line> {
    WINDOWS
        .lines()
        .filter_map(|line| {
            let (name, rest) = line.strip_prefix('"')?.split_once("\" pf ")?;
            let (asked, rest) = rest.split_once(": face \"")?;
            let (face, tm) = rest.split_once("\" tm ")?;
            let asked: Vec<i32> = asked.split_whitespace().filter_map(|n| n.parse().ok()).collect();
            Some(Line {
                name: name.to_string(),
                pitch: asked[0] as u8,
                charset: asked[1] as u8,
                height: asked[2],
                face: face.to_string(),
                tm: tm.split_whitespace().map(|n| n.parse().unwrap()).collect(),
            })
        })
        .collect()
}

/// Lines `mapped_family` does not follow: FF_SCRIPT and FF_DECORATIVE
/// outside ANSI and DEFAULT_CHARSET (Segoe Script, Gabriola, Ebrima, Ink
/// Free, Impact: fonts OTW has no stand-in for), JOHAB_CHARSET and
/// THAI_CHARSET (another font on Server 2022 than on 2025).
fn followed(line: &Line) -> bool {
    let other = !matches!(line.charset, 0 | 1 | 2 | 128 | 129 | 134 | 136);
    !(matches!(line.charset, 130 | 222) || (other && matches!(line.pitch & 0xF0, 0x40 | 0x50)))
}

fn logfont(name: &str, height: i32, pitch: u8, charset: u8) -> LogFont {
    LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset, pitch, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: name.as_bytes().to_vec() }
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
}

/// A memory DC with the font of that LOGFONT selected.
fn dc(ctx: &ApiContext, memory: &mut Sparse, name: &str, height: i32, pitch: u8, charset: u8) -> u32 {
    let hdc = call(ctx, memory, "CreateCompatibleDC", &[0]);
    let mut bytes = vec![0u8; 60];
    bytes[..4].copy_from_slice(&height.to_le_bytes());
    bytes[16..20].copy_from_slice(&400i32.to_le_bytes());
    bytes[23] = charset;
    bytes[27] = pitch;
    bytes[28..28 + name.len()].copy_from_slice(name.as_bytes());
    let _ = memory.write_bytes(0x200, &bytes);
    let font = call(ctx, memory, "CreateFontIndirectA", &[0x200]);
    call(ctx, memory, "SelectObject", &[hdc, font]);
    hdc
}

fn text_face(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> String {
    let length = call(ctx, memory, "GetTextFaceA", &[hdc, 64, 0x700]);
    String::from_utf8(memory.read_bytes(0x700, length.saturating_sub(1) as usize).unwrap()).unwrap()
}

#[test]
fn the_measurements_are_all_there() {
    let lines = measured();
    assert_eq!(WINDOWS.lines().next(), Some("dpi 96"));
    assert_eq!(lines.len(), 2 * 12 * 19 * 4 + 4 * 19 * 4);
    assert!(lines.iter().all(|l| l.tm.len() == 9));
    // The face does not depend on the height.
    for line in &lines {
        let at_0 = lines.iter().find(|l| l.name == line.name && l.pitch == line.pitch && l.charset == line.charset && l.height == 0).unwrap();
        assert_eq!(line.face, at_0.face, "Windows: {:?} {} {} {}", line.name, line.pitch, line.charset, line.height);
    }
    // A name no font has is no name.
    for line in lines.iter().filter(|l| l.name.is_empty()) {
        let other = lines.iter().find(|l| l.name.starts_with("No Such") && l.pitch == line.pitch && l.charset == line.charset && l.height == line.height).unwrap();
        assert_eq!((&other.face, &other.tm), (&line.face, &line.tm));
    }
}

/// No name and a name no font has are the font Windows' mapper picks by
/// charset, pitch and family: Arial, Times New Roman for FF_ROMAN,
/// Courier New for fixed pitch and FF_MODERN, Wingdings at
/// SYMBOL_CHARSET, the Asian charsets' fonts; all of them TrueType.
#[test]
fn no_name_is_the_font_windows_maps_by_charset_pitch_and_family() {
    let lines = measured();
    let mut checked = 0;
    for line in lines.iter().filter(|l| !l.name.starts_with("MS Shell") && l.height == 0) {
        let vector_font = ["Modern", "Roman", "Script"].contains(&line.name.as_str());
        if vector_font && matches!(line.charset, 1 | 255) {
            assert_eq!((line.face.as_str(), line.tm[7] & (VECTOR | TRUETYPE)), (line.name.as_str(), VECTOR), "Windows: a vector font is itself");
            continue;
        }
        if followed(line) {
            assert!(line.tm[7] & TRUETYPE != 0, "Windows: {:?} {} {} is TrueType", line.name, line.pitch, line.charset);
            assert_eq!(mapped_family(line.pitch, line.charset), line.face, "{:?} pitch {} charset {}", line.name, line.pitch, line.charset);
            checked += 1;
        }
    }
    assert_eq!(checked, 2 * (12 * 19 - 2 * 12 - 10 * 2) + 3 * 15);
    assert_eq!(mapped_family(0, 0), "Arial");
    assert_eq!(mapped_family(0x32, 0), "Arial", "FF_MODERN with variable pitch");
    assert_eq!(mapped_family(0x32, 204), "Courier New", "the same at RUSSIAN_CHARSET");
}

/// GetTextFace answers it, for every height; MS Shell Dlg and a vector font
/// at DEFAULT_CHARSET and OEM_CHARSET answer their own name.
#[test]
fn get_text_face_answers_the_mapped_font() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    let mut checked = 0;
    for line in measured().iter().filter(|l| followed(l) && (l.name.is_empty() || l.pitch == 0 || l.charset < 2)) {
        let hdc = dc(&ctx, &mut memory, &line.name, line.height, line.pitch, line.charset);
        assert_eq!(text_face(&ctx, &mut memory, hdc), line.face, "{:?} pitch {} charset {} height {}", line.name, line.pitch, line.charset, line.height);
        call(&ctx, &mut memory, "DeleteDC", &[hdc]);
        checked += 1;
    }
    assert!(checked > 600, "{checked}");
    // A font the fonts know keeps its name, a raster font too.
    for name in ["Arial", "Segoe UI", "MS Sans Serif", "System", "Courier"] {
        let hdc = dc(&ctx, &mut memory, name, 0, 0, 1);
        assert_eq!(text_face(&ctx, &mut memory, hdc), name);
    }
}

/// None of them is one of Windows' raster fonts: GDI draws them as
/// TrueType (`names_truetype`) when there are TrueType fonts, where the
/// raster names keep OTW's bitmap faces. MS Shell Dlg is TrueType too.
#[test]
fn no_name_and_the_vector_fonts_are_truetype() {
    let db = fonts::db();
    let state = State::default();
    for line in measured().iter().filter(|l| l.name.starts_with("MS Shell")) {
        assert!(line.tm[7] & TRUETYPE != 0, "Windows: MS Shell Dlg is TrueType");
    }
    for name in ["", "No Such Font 1252", "Modern", "Roman", "Script", "  ", "MS Shell Dlg", "Microsoft Sans Serif"] {
        assert_eq!(names_truetype(db, &state, &logfont(name, 0, 0, 1)), !db.faces.is_empty(), "{name:?}");
    }
    for name in crate::win32::gdi::RASTER_FACES {
        assert!(!names_truetype(db, &state, &logfont(name, 0, 0, 1)), "{name}");
    }
    // Fonts without Arial's stand-in or the family mapped to (only OTW's
    // own caption font) have no font to draw a name no font has with.
    let empty = fonts::FontDb::load(&[]);
    for name in ["", "No Such Font 1252", "Arial", "Roman"] {
        assert!(!names_truetype(&empty, &state, &logfont(name, 0, 0, 1)), "{name:?}");
    }
}

/// Their size is a TrueType font's: no height the 16 pixel em, -11 the 11
/// pixel em, 13 a cell of 13 (Windows' Arial, Courier New and the vector
/// fonts alike), with the face of the family Windows maps them to.
#[test]
fn they_scale_as_truetype_fonts() {
    let lines = measured();
    let state = State::default();
    let checks = [("", 0u8, 0u8, "Arial"), ("", 0x10, 0, "Times New Roman"), ("", 0x30, 1, "Courier New"), ("", 0x01, 0, "Courier New"), ("Roman", 0, 1, "Times New Roman"), ("Modern", 0, 255, "Arial"), ("Script", 0, 0, "Arial")];
    for (name, pitch, charset, family) in checks {
        let Some(expected) = fonts::db().family_index(family) else { continue };
        for height in [0, -11, -16, 13] {
            let windows = lines.iter().find(|l| l.name == name && l.pitch == pitch && l.charset == charset && l.height == height).unwrap();
            let font = Font::realize(&state, &logfont(name, height, pitch, charset)).unwrap();
            assert!(fonts::db().families[expected].faces.iter().any(|&i| fonts::db().faces[i].full_name == font.face.full_name), "{name:?} {family}");
            // (Times New Roman's cell of 13 is 12 high on Windows, a
            // property of that font Liberation Serif does not have.)
            if height > 0 {
                if windows.tm[0] == height {
                    assert_eq!(font.text_metrics().height, height, "{name:?}: the cell asked for");
                }
            } else {
                assert_eq!(font.ppem as i32, windows.tm[0] - windows.tm[3], "{name:?} at {height}: Windows' em");
            }
        }
    }
}

/// MS Shell Dlg (DEFAULT_GUI_FONT's name) is TrueType with Windows' whole
/// TEXTMETRIC at every charset and height (#1261), Microsoft Sans Serif's;
/// the stock font too, by its own name.
#[test]
fn ms_shell_dlg_is_truetype_with_microsoft_sans_serifs_metrics() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    let mut wrong = Vec::new();
    let mut checked = 0;
    for line in measured().iter().filter(|l| l.name.starts_with("MS Shell")) {
        let hdc = dc(&ctx, &mut memory, &line.name, line.height, line.pitch, line.charset);
        assert!(is_truetype(&ctx, hdc));
        let (font, _) = dc_font(&ctx, hdc).unwrap();
        let tm = font.text_metrics();
        let ours = [tm.height, tm.ascent, tm.descent, tm.internal_leading, tm.external_leading, tm.average_width, tm.max_width, i32::from(tm.pitch_and_family), i32::from(tm.charset)];
        if ours[..] != line.tm[..] {
            wrong.push(format!("charset {} height {}: {ours:?} for {:?}", line.charset, line.height, line.tm));
        }
        checked += 1;
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(checked, 19 * 4);
    let hdc = call(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let font = call(&ctx, &mut memory, "GetStockObject", &[17]);
    call(&ctx, &mut memory, "SelectObject", &[hdc, font]);
    assert_eq!(text_face(&ctx, &mut memory, hdc), "MS Shell Dlg");
    assert!(is_truetype(&ctx, hdc));
}
