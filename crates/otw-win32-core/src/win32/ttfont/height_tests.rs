//! The font of a LOGFONT with no height (#1181):
//! `testdata/hfont1181-windows.txt` is what
//! scripts/windows-oracle/hfont1181.c printed on Windows Server 2025 (run
//! 50836403315; Server 2022 the same, line for line): for the fonts OTW
//! ships, Windows' own, the raster fonts and names no font has, TEXTMETRIC
//! at lfHeight 0, -8..-24 and 8..32, at 0 with a width and at 0 in a
//! mapping mode of two device units a logical one; then the stock fonts
//! and the fonts of the system metrics.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WINDOWS: &str = include_str!("testdata/hfont1181-windows.txt");

/// TMPF_VECTOR and TMPF_TRUETYPE of tmPitchAndFamily.
const VECTOR: i32 = 2;
const TRUETYPE: i32 = 4;

/// A measured face: the name and weight asked for, the face Windows
/// selected, and TEXTMETRIC (height, ascent, descent, internal and
/// external leading, average and greatest width, pitch and family) per
/// height, per width at height 0, and at height 0 in the doubling mode.
struct Measured {
    face: String,
    weight: i32,
    got: String,
    heights: Vec<(i32, Vec<i32>)>,
    widths: Vec<(i32, Vec<i32>)>,
    doubled: Vec<i32>,
}

impl Measured {
    fn at(&self, height: i32) -> &[i32] {
        &self.heights.iter().find(|h| h.0 == height).unwrap().1
    }

    fn truetype(&self) -> bool {
        self.at(0)[7] & TRUETYPE != 0
    }

    /// A raster font: neither TrueType nor one of the vector fonts
    /// (Modern, Roman, Script).
    fn raster(&self) -> bool {
        self.at(0)[7] & (TRUETYPE | VECTOR) == 0
    }
}

fn numbers(text: &str) -> Vec<i32> {
    text.split_whitespace().map(|n| n.parse().unwrap()).collect()
}

fn measured() -> Vec<Measured> {
    let mut faces: Vec<Measured> = Vec::new();
    for line in WINDOWS.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            let (face, rest) = rest.split_once("\" weight ").unwrap();
            let (weight, got) = rest.split_once(": face \"").unwrap();
            faces.push(Measured {
                face: face.to_string(),
                weight: weight.parse().unwrap(),
                got: got.trim_end_matches('"').to_string(),
                heights: Vec::new(),
                widths: Vec::new(),
                doubled: Vec::new(),
            });
        } else if let Some(rest) = line.strip_prefix("h0w ") {
            let (width, tm) = rest.split_once(" tm ").unwrap();
            faces.last_mut().unwrap().widths.push((width.parse().unwrap(), numbers(tm)));
        } else if let Some(tm) = line.strip_prefix("h0x2 tm ") {
            faces.last_mut().unwrap().doubled = numbers(tm);
        } else if let Some(rest) = line.strip_prefix("h ") {
            let (height, tm) = rest.split_once(" tm ").unwrap();
            faces.last_mut().unwrap().heights.push((height.parse().unwrap(), numbers(tm)));
        }
    }
    faces
}

fn logfont(face: &str, height: i32, width: i32, weight: i32) -> LogFont {
    LogFont { height, width, escapement: 0, weight, italic: false, underline: false, strike: false, charset: 1, pitch: 0, quality: 0, face: face.as_bytes().to_vec() }
}

/// The families of the font files the probe added on Windows: OTW's own.
const OURS: [&str; 11] = [
    "DejaVu Sans",
    "DejaVu Serif",
    "DejaVu Sans Mono",
    "Liberation Sans",
    "Liberation Serif",
    "Liberation Mono",
    "Carlito",
    "Caladea",
    "Gelasio",
    "Selawik",
    "Inconsolata SemiExpanded",
];

/// OTW's font for a measured face that is one of its own fonts by its
/// name (the very file measured on Windows), when it is there.
fn ours(face: &Measured, height: i32, width: i32) -> Option<Font> {
    if !OURS.contains(&face.face.as_str()) {
        return None;
    }
    Font::realize(&State::default(), &logfont(&face.face, height, width, face.weight)).filter(|font| font.face.family == face.face || font.face.win_family == face.face)
}

fn cell(font: &Font) -> [i32; 5] {
    let m = font.text_metrics();
    [m.height, m.ascent, m.descent, m.internal_leading, m.external_leading]
}

#[test]
fn the_measurements_are_all_there() {
    let faces = measured();
    assert_eq!(faces.len(), 48);
    assert!(faces.iter().all(|f| f.heights.len() == 43 && f.widths.len() == 3 && f.doubled.len() == 8 && f.heights.iter().all(|h| h.1.len() == 8)));
    assert_eq!(WINDOWS.lines().find(|l| l.starts_with("dpi")), Some("dpi 96"));
    assert_eq!((faces.iter().filter(|f| f.truetype()).count(), faces.iter().filter(|f| f.raster()).count()), (35, 10));
    // A name no font has, and no name, is Arial.
    for name in ["", "No Such Font 1181"] {
        assert!(faces.iter().filter(|f| f.face == name).all(|f| f.got == "Arial" && f.truetype()), "{name}");
    }
}

/// No height is an em of 16 pixels in every TrueType font (and in the
/// vector fonts): TEXTMETRIC at lfHeight 0 is the one at -16, whole. A
/// cell of 16 is another size in all of them but the two whose cell is
/// their em (Lucida Console, Marlett).
#[test]
fn windows_gives_a_truetype_font_without_a_height_the_16_pixel_em() {
    let faces = measured();
    for face in faces.iter().filter(|f| !f.raster()) {
        assert_eq!(face.at(0), face.at(-16), "{} {}", face.face, face.weight);
        assert_eq!(face.at(0) != face.at(16), !matches!(face.face.as_str(), "Lucida Console" | "Marlett"), "{}", face.face);
    }
    let segoe = faces.iter().find(|f| f.face == "Segoe UI").unwrap();
    assert_eq!((&segoe.at(0)[..4], &segoe.at(16)[..4]), (&[21, 17, 4, 5][..], &[15, 12, 3, 3][..]));
}

/// OTW's TEXTMETRIC (height, ascent, descent, internal leading) of a font
/// drawn with its bitmap faces, as GetTextMetrics answers it.
fn bitmap_cell(face: &str, height: i32, weight: i32) -> [i32; 4] {
    let bytes = crate::win32::gdi::textmetric_bytes(&LogFont { charset: 0, ..logfont(face, height, 0, weight) });
    let v = |i: usize| i32::from_le_bytes([bytes[4 * i], bytes[4 * i + 1], bytes[4 * i + 2], bytes[4 * i + 3]]);
    [v(0), v(1), v(2), v(3)]
}

/// A raster font without a height is the size its cell of 16 selects (the
/// System font's one size, Fixedsys' 15), which is not its em of 16 where
/// it has a larger size too. OTW's bitmap faces (`gdi::LogFont::cell_height`)
/// give 0 what they give 16, as Windows does: the 16 pixel face, Windows'
/// whole cell where Windows' face is that shape (MS Sans Serif, MS Serif,
/// System, Helv, Tms Rmn). (OTW has no 15 pixel face: its Fixedsys of 15,
/// the stock font, is 16 high, and so is its Fixedsys of 0.)
#[test]
fn a_raster_font_without_a_height_is_its_cell_of_16_as_on_windows() {
    let faces = measured();
    let mut exact = 0;
    for face in faces.iter().filter(|f| f.raster()) {
        assert_eq!(face.at(0), face.at(16), "Windows: {}", face.face);
        assert_eq!(face.at(0)[0], if face.face == "Fixedsys" { 15 } else { 16 }, "Windows: {}", face.face);
        let ours = bitmap_cell(&face.face, 0, face.weight);
        assert_eq!(ours, bitmap_cell(&face.face, 16, face.weight), "{}", face.face);
        assert_eq!(ours[0], 16, "{}", face.face);
        if face.face == "Fixedsys" {
            // (Its internal leading, the cell asked for less the face's
            // em, is 4 there and Windows' 3 here.)
            assert_eq!((&ours[..3], ours[3]), (&bitmap_cell("Fixedsys", 15, 400)[..3], face.at(0)[3]), "OTW's Fixedsys of 15 is that face too");
        }
        if matches!(face.face.as_str(), "MS Sans Serif" | "MS Serif" | "System" | "Helv" | "Tms Rmn") {
            assert_eq!(ours[..], face.at(0)[..4], "{} {}", face.face, face.weight);
            exact += 1;
        }
    }
    assert_eq!(exact, 6);
    let sans = faces.iter().find(|f| f.face == "MS Sans Serif").unwrap();
    assert_eq!((sans.at(0)[0], sans.at(-16)[0]), (16, 20));
    let lf = logfont("MS Sans Serif", 0, 0, 400);
    assert_eq!((lf.raster(), lf.cell_height()), (true, 16));
}

/// No name, a name no font has, the vector fonts and MS Shell Dlg are the
/// 16 pixel em without a height on Windows (Arial for the first two): what
/// lfHeight -16 gives. OTW draws those with its bitmap faces, and gives 0
/// what it gives -16 (its cell of that em, 19), not a cell of 13.
#[test]
fn a_font_without_a_height_that_is_no_raster_font_is_the_16_pixel_em() {
    let faces = measured();
    for face in faces.iter().filter(|f| ["", "No Such Font 1181", "Modern", "Roman", "Script", "MS Shell Dlg"].contains(&f.face.as_str())) {
        assert_eq!(face.at(0), face.at(-16), "Windows: {}", face.face);
        let lf = logfont(&face.face, 0, 0, face.weight);
        assert!(!lf.raster(), "{}", face.face);
        assert_eq!(lf.cell_height(), logfont(&face.face, -16, 0, face.weight).cell_height(), "{}", face.face);
        assert_eq!(bitmap_cell(&face.face, 0, face.weight), bitmap_cell(&face.face, -16, face.weight), "{}", face.face);
        assert!(face.at(0)[0] > 16, "Windows: {} is higher than a raster font's 16", face.face);
    }
    assert_eq!(logfont("", 0, 0, 400).cell_height(), 19);
}

/// OTW's fonts by their own names: no height is the font lfHeight -16
/// selects, with Windows' cell (height, ascent, descent and both
/// leadings) and average width.
#[test]
fn no_height_is_the_16_pixel_em_as_on_windows() {
    let mut checked = 0;
    for face in measured() {
        let Some(font) = ours(&face, 0, 0) else { continue };
        let em = ours(&face, -16, 0).unwrap();
        assert_eq!((font.ppem, font.metric, font.vdmx), (16.0, em.metric, em.vdmx), "{}", face.face);
        let tm = face.at(0);
        assert_eq!(cell(&font)[..], tm[..5], "{} {}", face.face, face.weight);
        assert_eq!(font.text_metrics().average_width, tm[5], "{} {}", face.face, face.weight);
        checked += 1;
    }
    if Font::realize(&State::default(), &logfont("DejaVu Sans", 0, 0, 400)).is_some_and(|f| f.face.family == "DejaVu Sans") {
        assert_eq!(checked, 13);
    }
}

/// Segoe UI without a height, Selawik standing in: the 16 pixel em and
/// its cell of 21 (17 and 4), not the cell of 16's 12 pixel em.
#[test]
fn segoe_ui_without_a_height_is_21_high() {
    let segoe = |height: i32, weight: i32| Font::realize(&State::default(), &logfont("Segoe UI", height, 0, weight)).filter(|font| font.face.family == "Selawik");
    for face in measured().iter().filter(|f| f.face.starts_with("Segoe UI")) {
        let Some(font) = segoe(0, face.weight) else { return };
        assert_eq!(font.ppem, 16.0);
        assert_eq!(cell(&font)[..], face.at(0)[..5], "{} {}", face.face, face.weight);
        assert_eq!(cell(&font), [21, 17, 4, 5, 0]);
    }
    let Some(font) = segoe(16, 400) else { return };
    assert_eq!((font.ppem, cell(&font)), (12.0, [15, 12, 3, 3, 0]), "a cell of 16 stays the 12 pixel em");
}

/// A width with no height stretches that same 16 pixel em: the cell is
/// the one without a width and the average width the one asked for.
#[test]
fn a_width_without_a_height_stretches_the_16_pixel_em() {
    for face in measured() {
        if !face.raster() {
            for (width, tm) in &face.widths {
                assert_eq!((&tm[..5], tm[5]), (&face.at(0)[..5], *width), "Windows: {} at {width}", face.face);
            }
        }
        for (width, tm) in &face.widths {
            let Some(font) = ours(&face, 0, *width) else { continue };
            assert_eq!(font.ppem, 16.0);
            assert_eq!((cell(&font)[..].to_vec(), font.text_metrics().average_width), (tm[..5].to_vec(), tm[5]), "{} at {width}", face.face);
        }
    }
}

/// The default is in device units: where two device units are a logical
/// one, TEXTMETRIC (in logical units) is half the 16 pixel em's, to a
/// unit. (OTW realizes a font in logical units, so this is Windows' side
/// only.)
#[test]
fn windows_default_em_is_16_device_pixels_in_any_mapping_mode() {
    for face in measured().iter().filter(|f| f.truetype()) {
        let (whole, half) = (face.at(0)[0], face.doubled[0]);
        assert!((whole - 2 * half).abs() <= 2, "{}: {whole} and {half}", face.face);
    }
}

#[test]
fn the_em_of_a_cell_outside_a_vdmx_table_is_the_one_whose_cell_fits() {
    // Segoe UI: 2724 units of cell in an em of 2048.
    let em = |height: i32| cell_em(height, 2048, 2724);
    assert_eq!([em(3), em(4), em(5), em(6), em(7), em(8), em(9)], [2, 3, 4, 4, 5, 6, 7]);
    assert_eq!([em(340), em(341), em(342), em(343), em(344), em(348), em(400)], [255, 256, 257, 258, 259, 262, 301]);
    assert_eq!((cell_em(1, 2048, 2724), cell_em(0, 2048, 2724)), (1, 1), "never under one pixel");
    // Verdana, another font with the table (Windows' side only): its cell
    // of 8, lower than its 8 pixel em's 10, is the 6 pixel em.
    let faces = measured();
    let verdana = faces.iter().find(|f| f.face == "Verdana").unwrap();
    let em = |height: i32| verdana.at(height)[0] - verdana.at(height)[3];
    assert_eq!((verdana.at(-8)[0], em(8), em(9)), (10, 6, 7));
}
