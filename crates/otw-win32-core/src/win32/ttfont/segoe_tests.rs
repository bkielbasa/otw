//! Selawik standing in for Segoe UI has Segoe UI's cells (#1083):
//! `testdata/segoe1083-windows.txt` is what
//! scripts/windows-oracle/segoe1083.c printed on Windows Server 2025 (run
//! 50798487350; Server 2022 the same but for Segoe UI Black from 25
//! pixels per em): for each face of the family, weight and italic,
//! TEXTMETRIC at lfHeight -1..-300, 0 and 1..400.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WINDOWS: &str = include_str!("testdata/segoe1083-windows.txt");

fn logfont(face: &str, height: i32, weight: i32, italic: bool) -> LogFont {
    LogFont { height, width: 0, escapement: 0, weight, italic, underline: false, strike: false, charset: 1, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() }
}

/// A measured face: the name, weight and italic asked for, and per height
/// TEXTMETRIC's height, ascent, descent, internal and external leading,
/// average and greatest width.
struct Measured {
    face: String,
    weight: i32,
    italic: bool,
    heights: Vec<(i32, Vec<i32>)>,
}

fn measured() -> Vec<Measured> {
    let numbers = |text: &str| -> Vec<i32> { text.split_whitespace().map(|n| n.parse().unwrap()).collect() };
    let mut faces: Vec<Measured> = Vec::new();
    for line in WINDOWS.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            let (face, rest) = rest.split_once('"').unwrap();
            let (asked, got) = rest.split_once(':').unwrap();
            assert!(got.contains(&format!("face \"{face}\"")), "Windows has the face: {line}");
            let values = numbers(&asked.replace("weight", "").replace("italic", ""));
            faces.push(Measured { face: face.to_string(), weight: values[0], italic: values[1] != 0, heights: Vec::new() });
        } else if let Some(rest) = line.strip_prefix("h ") {
            let (height, tm) = rest.split_once(" tm ").unwrap();
            faces.last_mut().unwrap().heights.push((height.parse().unwrap(), numbers(tm)));
        }
    }
    faces
}

/// The font a LOGFONT selects, when OTW's Selawik stands in for it.
fn selawik(face: &str, height: i32, weight: i32, italic: bool) -> Option<Font> {
    Font::realize(&State::default(), &logfont(face, height, weight, italic)).filter(|font| font.face.family == "Selawik")
}

#[test]
fn the_measurements_are_all_there() {
    let faces = measured();
    assert_eq!(faces.len(), 17);
    assert!(faces.iter().all(|f| f.heights.len() == 701 && f.heights.iter().all(|h| h.1.len() == 7)));
    let regular = &faces[0];
    assert_eq!((regular.face.as_str(), regular.weight, regular.italic), ("Segoe UI", 400, false));
    let at = |height: i32| regular.heights.iter().find(|h| h.0 == height).unwrap().1[..3].to_vec();
    assert_eq!(at(-12), [15, 12, 3], "Segoe UI 9: the icon title font, a cell of 15");
    assert_eq!((at(15), at(16), at(17)), (vec![15, 12, 3], vec![15, 12, 3], vec![17, 14, 3]), "a cell asked for is an em's");
}

/// One table serves the family: its faces' cells are the regular one's
/// at every height, but Segoe UI Semibold Italic's (a later design: a
/// pixel of external leading and a taller cell).
#[test]
fn the_familys_faces_have_the_regular_faces_cells() {
    let faces = measured();
    for face in &faces[1..] {
        let same = face.heights.iter().zip(&faces[0].heights).all(|(a, b)| a.0 == b.0 && a.1[..5] == b.1[..5]);
        assert_eq!(same, !(face.face == "Segoe UI Semibold" && face.italic), "{} {} {}", face.face, face.weight, face.italic);
    }
}

/// GetTextMetrics of Segoe UI, by Selawik: the height, ascent, descent
/// and both leadings are Windows' at every measured height from 3 (an
/// em) and 3 (a cell) up and with no height (#1181), for every face of
/// the family measured. Two cells outside Segoe UI's table, 6 and 340,
/// have an em a pixel smaller than the cell height scaled and rounded
/// gives (`cell_em`): internal leadings of 2 and 85.
#[test]
fn selawik_for_segoe_ui_has_windows_cells_at_every_measured_height() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for face in measured() {
        if face.face == "Segoe UI Semibold" && face.italic {
            continue;
        }
        for (height, tm) in &face.heights {
            if matches!(height.abs(), 1 | 2) {
                continue;
            }
            let Some(font) = selawik(&face.face, *height, face.weight, face.italic) else { continue };
            let m = font.text_metrics();
            let ours = [m.height, m.ascent, m.descent, m.internal_leading, m.external_leading];
            checked += 1;
            if ours[..] != tm[..5] {
                wrong.push(format!("{} {} {} at {height}: {ours:?}, Windows {:?}", face.face, face.weight, face.italic, &tm[..5]));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked}:\n{}", wrong.len(), wrong[..wrong.len().min(60)].join("\n"));
    if selawik("Segoe UI", -12, 400, false).is_some() {
        assert_eq!(checked, 16 * 697);
    }
}

/// The widths stay Selawik's own, measured at the em the cell selects:
/// the average width is Segoe UI's at the sizes programs use.
#[test]
fn selawik_for_segoe_ui_has_its_average_width() {
    let faces = measured();
    for (height, tm) in faces[0].heights.iter().filter(|h| (8..=48).contains(&h.0.abs())) {
        let Some(font) = selawik("Segoe UI", *height, 400, false) else { return };
        assert_eq!(font.text_metrics().average_width, tm[5], "at {height}");
    }
}

/// The em a height selects is whole, so the letters are drawn and
/// measured at Segoe UI's size: a cell of 16 is the 12 pixel em (15
/// high), not the 12.03 pixels Selawik's own cell of 16 has.
#[test]
fn a_cell_height_selects_segoe_uis_em() {
    for (height, em, cell) in [(-12, 12.0, (12, 3)), (15, 12.0, (12, 3)), (16, 12.0, (12, 3)), (17, 13.0, (14, 3)), (-11, 11.0, (11, 2)), (-16, 16.0, (17, 4)), (175, 131.0, (141, 33)), (176, 132.0, (142, 34)), (336, 253.0, (272, 64)), (338, 254.0, (272, 64)), (339, 255.0, (275, 64))] {
        let Some(font) = selawik("Segoe UI", height, 400, false) else { return };
        let m = font.text_metrics();
        assert_eq!((font.ppem, (m.ascent, m.descent)), (em, cell), "at {height}");
    }
    // Outside the table the design metrics are scaled, as Selawik's.
    for (height, cell) in [(7, (6, 1)), (9, (7, 2)), (341, (277, 64)), (-256, (276, 64)), (-6, (6, 2))] {
        let Some(font) = selawik("Segoe UI", height, 400, false) else { return };
        let m = font.text_metrics();
        assert_eq!((m.ascent, m.descent), cell, "at {height}");
    }
    // A cell outside the table has the em whose own cell fits it (#1181):
    // 6 the 4 pixel em and 340 the 255 pixel one, the letters at that
    // size, where the height scaled rounds to 5 and 256.
    for (height, em, tm) in [(6, 4.0, (6, 5, 1, 2)), (340, 255.0, (340, 276, 64, 85)), (341, 256.0, (341, 277, 64, 85)), (9, 7.0, (9, 7, 2, 2))] {
        let Some(font) = selawik("Segoe UI", height, 400, false) else { return };
        let m = font.text_metrics();
        assert_eq!((font.ppem, (m.height, m.ascent, m.descent, m.internal_leading)), (em, tm), "at {height}");
    }
    // Selawik by its own name has no such table: the rounded em.
    if let Some(font) = selawik("Selawik", 340, 400, false) {
        assert_eq!(font.fitted_em, None);
    }
}

/// Selawik asked for by its own name keeps its own cell (16 at 12 pixels
/// per em on Windows too: fontadv-windows.txt), and so does another font
/// in Segoe UI's place.
#[test]
fn only_selawik_asked_for_as_segoe_ui_has_segoe_uis_cells() {
    if let Some(font) = selawik("Selawik", -12, 400, false) {
        let m = font.text_metrics();
        assert_eq!((m.height, m.ascent, m.descent), (16, 13, 3));
    }
    let face = |family: &str| Face { family: family.to_string(), ..Face::default() };
    for name in ["Segoe UI", "segoe ui", "Segoe UI Light", "Segoe UI Semilight", "Segoe UI Semibold", "Segoe UI Black"] {
        assert!(segoe_ui::stands_in(name, &face("Selawik")), "{name}");
        assert!(!segoe_ui::stands_in(name, &face("DejaVu Sans")), "{name}");
    }
    for name in ["Selawik", "Segoe UI Emoji", "Segoe UI Symbol", "Arial", ""] {
        assert!(!segoe_ui::stands_in(name, &face("Selawik")), "{name}");
    }
}

#[test]
fn the_table_is_segoe_uis_ems_7_to_255() {
    let records: Vec<_> = segoe_ui::records().collect();
    assert_eq!((records[0], records[5], records[248]), ((7, 8, -2), (12, 12, -3), (255, 275, -64)));
    assert!(records.windows(2).all(|w| w[1].0 == w[0].0 + 1));
    let regular = &measured()[0];
    for &(em, high, low) in &records {
        let tm = &regular.heights.iter().find(|h| h.0 == -em).unwrap().1;
        assert_eq!((high, -low), (tm[1], tm[2]), "at {em}");
    }
}

/// A cell height selects the first record at least that high when it is
/// exactly that high, else the one before; none below the first or above
/// the last.
#[test]
fn a_cell_height_picks_a_record_as_windows_does() {
    let records = [(10, 9, -2), (11, 10, -3), (12, 11, -3), (13, 12, -3), (14, 13, -4)];
    let pick = |height: i32| vdmx_pick(records.into_iter(), height).map(|r| r.0);
    assert_eq!([pick(-10), pick(-14), pick(-9), pick(-15)], [Some(10), Some(14), None, None], "an em: its record");
    assert_eq!([pick(11), pick(12), pick(13), pick(15), pick(16), pick(17)], [Some(10), Some(10), Some(11), Some(13), Some(13), Some(14)]);
    assert_eq!([pick(10), pick(1), pick(18), pick(400)], [None; 4], "lower than the first, higher than the last");
    // Cells that do not only grow: the first at least as high decides.
    let uneven = [(131, 141, -33), (132, 142, -34), (133, 142, -33), (134, 144, -33)];
    let pick = |height: i32| vdmx_pick(uneven.into_iter(), height).map(|r| r.0);
    assert_eq!([pick(174), pick(175), pick(176), pick(177)], [Some(131), Some(131), Some(132), Some(134)]);
}
