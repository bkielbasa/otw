//! Advance widths and TEXTMETRIC against Windows (#888):
//! `testdata/fontadv-windows.txt` is what scripts/windows-oracle/fontadv.c
//! printed on Windows Server 2025 for the fonts OTW ships, loaded from
//! the same files (AddFontResourceEx): for each face and LOGFONT height
//! (an em and a cell, 8 to 48), TEXTMETRIC and GetCharWidth32W of ASCII
//! (and of U+00A0..U+017F for three faces). GetCharWidthI,
//! GetTextExtentPoint32W, GetCharABCWidthsW's sums, GetGlyphOutlineW's
//! cell increment and the float widths said the same there, and so did
//! every lfQuality but CLEARTYPE_NATURAL_QUALITY (the `q` lines).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WINDOWS: &str = include_str!("testdata/fontadv-windows.txt");

fn logfont(face: &str, height: i32, weight: i32, italic: bool, quality: u8) -> LogFont {
    LogFont { height, width: 0, escapement: 0, weight, italic, underline: false, strike: false, charset: 1, pitch: 0, quality, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() }
}

fn numbers(text: &str) -> Vec<i32> {
    text.split_whitespace().map(|n| n.parse().unwrap()).collect()
}

/// One face's measurements: its `font` line and, per height, TEXTMETRIC's
/// seven values, the ASCII widths and the extended ones.
struct Measured {
    face: String,
    weight: i32,
    italic: bool,
    heights: Vec<(i32, Vec<i32>, Vec<i32>, Vec<i32>)>,
}

fn measured() -> Vec<Measured> {
    let mut faces: Vec<Measured> = Vec::new();
    for line in WINDOWS.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            let (face, rest) = rest.split_once('"').unwrap();
            let values = numbers(&rest.replace("weight", "").replace("italic", ""));
            faces.push(Measured { face: face.to_string(), weight: values[0], italic: values[1] != 0, heights: Vec::new() });
        } else if let Some(rest) = line.strip_prefix("h ") {
            let (height, tm) = rest.split_once(" tm ").unwrap();
            assert!(!tm.contains("face"), "Windows used another face: {line}");
            faces.last_mut().unwrap().heights.push((height.parse().unwrap(), numbers(tm), Vec::new(), Vec::new()));
        } else if let Some(rest) = line.strip_prefix("w = h ") {
            let heights = &mut faces.last_mut().unwrap().heights;
            let same: i32 = rest.parse().unwrap();
            let widths = heights.iter().find(|h| h.0 == same).unwrap().2.clone();
            heights.last_mut().unwrap().2 = widths;
        } else if let Some(rest) = line.strip_prefix("w ") {
            faces.last_mut().unwrap().heights.last_mut().unwrap().2 = numbers(rest);
        } else if let Some(rest) = line.strip_prefix("x ") {
            faces.last_mut().unwrap().heights.last_mut().unwrap().3 = numbers(rest);
        }
    }
    faces
}

/// The font a measured face's LOGFONT selects in OTW, when the fonts
/// folder has that face.
fn realized(face: &Measured, height: i32, quality: u8) -> Option<Font> {
    let font = Font::realize(&State::default(), &logfont(&face.face, height, face.weight, face.italic, quality))?;
    let right = font.face.win_family == face.face && (font.face.weight > 550) == (face.weight > 550) && (font.face.style != 0) == face.italic;
    right.then_some(font)
}

#[test]
fn the_measurements_are_all_there() {
    let faces = measured();
    assert_eq!(faces.len(), 17);
    for face in &faces {
        assert_eq!(face.heights.len(), 46, "{}", face.face);
        assert!(face.heights.iter().all(|h| h.1.len() == 7 && h.2.len() == 95), "{}", face.face);
    }
    // Every quality but CLEARTYPE_NATURAL_QUALITY measured as the default one.
    for line in WINDOWS.lines().filter(|l| l.starts_with("q ")) {
        assert!(line.starts_with("q 1:same 2:same 3:same 4:same 5:same 6:"), "{line}");
    }
    assert!(WINDOWS.lines().any(|l| l.starts_with("q ") && !l.ends_with("6:same")));
    assert!(!WINDOWS.lines().any(|l| l.starts_with("differs")));
}

/// GetTextMetrics: an em height's metrics are the font's scaled by it; a
/// cell height's by that height over the font's cell, kept as 16.16
/// (DejaVu Sans at 11: ascent 9 and height 11, where its 9-pixel em has
/// 8 and 10), with the internal leading what the cell has over the em.
#[test]
fn text_metrics_are_windows_at_every_measured_height() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for face in measured() {
        for (height, tm, _, _) in &face.heights {
            let Some(font) = realized(&face, *height, 0) else { continue };
            let m = font.text_metrics();
            let ours = [m.height, m.ascent, m.descent, m.internal_leading, m.external_leading, m.average_width, m.max_width];
            checked += 1;
            if ours[..] != tm[..] {
                wrong.push(format!("{} {} {} at {height}: {ours:?}, Windows {tm:?}", face.face, face.weight, face.italic));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked}:\n{}", wrong.len(), wrong.join("\n"));
    assert!(checked >= 46 * 3, "the fonts folder has DejaVu Sans, Liberation Sans and Carlito");
}

/// GetCharWidth32 (and with it the text extents): the advance the font's
/// own instructions leave at the size, for every face, em and cell.
#[test]
fn advances_are_windows_at_every_measured_height() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for face in measured() {
        for (height, _, ascii, extended) in &face.heights {
            let Some(font) = realized(&face, *height, 0) else { continue };
            for (first, widths) in [(0x20u32, ascii), (0xA0, extended)] {
                for (i, &width) in widths.iter().enumerate() {
                    let code = first + i as u32;
                    let ours = font.advance(font.glyph(code));
                    checked += 1;
                    if ours != width && wrong.len() < 40 {
                        wrong.push(format!("{} {} {} at {height}: U+{code:04X} {ours}, Windows {width}", face.face, face.weight, face.italic));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "of {checked}:\n{}", wrong.join("\n"));
    assert!(checked >= 46 * 95 * 3, "the fonts folder has DejaVu Sans, Liberation Sans and Carlito");
}

/// #888's lines: "AVATAR To office" in DejaVu Sans 16 is 136 wide on
/// Windows (the design widths scaled and rounded make 140), "nnnnn mm
/// nnnnnn" 150 (152).
#[test]
fn the_labels_guests_lines_are_as_wide_as_on_windows() {
    let Some(font) = Font::realize(&State::default(), &logfont("DejaVu Sans", -16, 400, false, 0)).filter(|f| f.face.win_family == "DejaVu Sans") else { return };
    let width = |text: &str| text.chars().map(|c| font.char_advance(c as u32)).sum::<i32>();
    assert_eq!(width("AVATAR To office"), 136);
    assert_eq!(width("nnnnn mm nnnnnn"), 150);
    // T 9 (9.77 scaled), i 3 (4.45), e 9 (9.84), m 15 (15.59).
    assert_eq!(['T', 'i', 'e', 'm', 'A'].map(|c| font.char_advance(c as u32)), [9, 3, 9, 15, 11]);
    // Every text line of the measurements.
    let mut face: Option<Measured> = None;
    let mut height = 0;
    for line in WINDOWS.lines() {
        if line.starts_with("font ") {
            face = measured().into_iter().find(|m| line == format!("font \"{}\" weight {} italic {}", m.face, m.weight, i32::from(m.italic)));
        } else if let Some(rest) = line.strip_prefix("h ") {
            height = rest.split_once(' ').unwrap().0.parse().unwrap();
        } else if let Some(rest) = line.strip_prefix("s ") {
            let (width, text) = rest.split_once(" \"").unwrap();
            let Some(font) = face.as_ref().and_then(|f| realized(f, height, 0)) else { continue };
            let ours: i32 = text.trim_end_matches('"').chars().map(|c| font.char_advance(c as u32)).sum();
            assert_eq!(ours, width.parse::<i32>().unwrap(), "{line} at {height}");
        }
    }
}

/// CLEARTYPE_NATURAL_QUALITY's widths are not the instructions' ones on
/// Windows (the `q` lines) but the design widths scaled, rounded up from
/// 30 64ths of a pixel.
#[test]
fn natural_quality_keeps_the_scaled_design_widths() {
    let Some(font) = Font::realize(&State::default(), &logfont("DejaVu Sans", -16, 400, false, 6)).filter(|f| f.face.win_family == "DejaVu Sans") else { return };
    // 1251, 569 and 1995 units of 2048 at 16 pixels.
    assert_eq!(['T', 'i', 'm'].map(|c| font.char_advance(c as u32)), [10, 4, 16]);
    // 1211 units are 9.46 pixels, 30 64ths past 9: 10 (the instructions
    // leave 9, and so does every other quality).
    assert_eq!(font.char_advance('v' as u32), 10);
    assert_eq!(realized(&measured()[0], -16, 0).unwrap().char_advance('v' as u32), 9);
    // A font without instructions rounds its 64ths to the nearest pixel:
    // Selawik's G at 8 pixels, 5.488, is 5 (31 64ths), its U, 5.496, 6.
    let Some(plain) = Font::realize(&State::default(), &logfont("Selawik", -8, 400, false, 6)).filter(|f| f.face.win_family == "Selawik") else { return };
    assert_eq!(['G', 'U'].map(|c| plain.char_advance(c as u32)), [5, 6]);
    // Its cell of 9 is 6.77 pixels per em, which the other qualities
    // measure at; this one at 7: A is 5 pixels for their 4.
    let cell = |quality: u8| Font::realize(&State::default(), &logfont("Selawik", 9, 400, false, quality)).unwrap().char_advance('A' as u32);
    assert_eq!((cell(6), cell(0)), (5, 4));
}

/// GetCharWidth32W in CLEARTYPE_NATURAL_QUALITY of ASCII for the 17
/// faces at 46 heights, ems and cells (scripts/windows-oracle/fontink.c,
/// run 50471923468; `testdata/fontnatural-windows.txt`): all Windows'
/// but DejaVu Sans' X at 24 pixels per em, 17 there for its 16.44 (in
/// the em of 24 and the cell of 28, which is that size).
#[test]
fn natural_quality_widths_are_windows() {
    let faces = measured();
    let (mut face, mut font, mut checked, mut wrong) = (None, None, 0, Vec::new());
    for line in include_str!("testdata/fontnatural-windows.txt").lines() {
        if let Some(rest) = line.strip_prefix("font ") {
            face = faces.iter().find(|f| rest == format!("\"{}\" weight {} italic {}", f.face, f.weight, f.italic as u8));
            assert!(face.is_some(), "{line}");
        } else if let Some(rest) = line.strip_prefix("h ") {
            font = face.and_then(|f| realized(f, rest.parse().unwrap(), 6).map(|font| (font, rest)));
        } else if let (Some(rest), Some((font, height))) = (line.strip_prefix("n "), &font) {
            for (code, windows) in (0x20u32..).zip(numbers(rest)) {
                checked += 1;
                if font.char_advance(code) != windows {
                    wrong.push(format!("{} at {height}: U+{code:04X} {}, Windows {windows}", font.face.win_family, font.char_advance(code)));
                }
            }
        }
    }
    if checked == 0 {
        return;
    }
    assert_eq!(checked, 17 * 46 * 95);
    assert_eq!(wrong, ["DejaVu Sans at -24: U+0058 16, Windows 17", "DejaVu Sans at 28: U+0058 16, Windows 17"]);
}

/// A font without instructions (Selawik) has the design widths scaled,
/// and a cell height there is a fraction of a pixel per em: at 21 its
/// widths are those of 15.79 pixels per em, not of 16.
#[test]
fn a_font_without_instructions_scales_its_design_widths() {
    let Some(font) = Font::realize(&State::default(), &logfont("Selawik", 21, 400, false, 0)).filter(|f| f.face.win_family == "Selawik") else { return };
    assert!(font.ppem > 15.7 && font.ppem < 15.9, "{}", font.ppem);
    assert_eq!(font.data.hinted_advance(16, font.glyph('n' as u32)), None);
    let units = font.data.horizontal(font.glyph('n' as u32)).0 as f32;
    assert_eq!(font.char_advance('n' as u32), (units * font.ppem / 2048.0).round() as i32);
}
