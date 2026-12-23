//! A face made bold, against Windows (#1763): `testdata/bold1763-windows.txt`,
//! scripts/windows-oracle/fontink.c's `cleartype1766` round (Windows Server
//! 2025, run 51411068667; Server 2022 the same) with only selawk.ttf of
//! Selawik's files added, then the other four:
//!   m WEIGHT HEIGHT TMHEIGHT TMAVE TMMAX TMOVERHANG TMWEIGHT l,o-WIDTHS ABC FACE
//!   n WEIGHT HEIGHT CHAR CONTOURS          GGO_NATIVE in lfQuality 3
//!   g8 WEIGHT HEIGHT CHAR X,Y,W,H LEVELS   GGO_GRAY8_BITMAP in lfQuality 4
//!   f "NAME" WEIGHT "FACE" TMWEIGHT "FULL NAME" EXTENT

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::*;
use super::emboldened;

const WINDOWS: &str = include_str!("testdata/bold1763-windows.txt");

fn selawik() -> bool {
    let there = fonts::db().faces.iter().any(|f| f.win_family == "Selawik");
    if !there {
        eprintln!("skipping: Selawik is not in the fonts folder");
    }
    there
}

fn logfont(face: &str, weight: i32, height: i32, quality: u8) -> LogFont {
    LogFont { height, width: 0, escapement: 0, weight, italic: false, underline: false, strike: false, charset: 1, pitch: 0, quality, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() }
}

fn rows(kind: &str) -> impl Iterator<Item = Vec<&'static str>> + '_ {
    WINDOWS.lines().filter(move |l| l.split(' ').next() == Some(kind)).map(|l| l.split(' ').collect())
}

/// GGO_NATIVE's text as contours in 64ths: a run's last point of `q` is
/// on the curve, the others off it; a contour's closing point (its start
/// again) left out.
fn contours(text: &str) -> Vec<Vec<(i32, i32, bool)>> {
    text.split(" ; ")
        .map(|contour| {
            let mut points = Vec::new();
            let mut parts = contour.split(' ').peekable();
            let point = |s: &str| {
                let (x, y) = s.split_once(',').unwrap();
                (x.parse::<i32>().unwrap(), y.parse::<i32>().unwrap())
            };
            let (x, y) = point(parts.next().unwrap());
            points.push((x, y, true));
            let mut curve = false;
            while let Some(part) = parts.next() {
                match part {
                    "l" => curve = false,
                    "q" => curve = true,
                    p => {
                        let last = parts.peek().map_or(true, |n| *n == "l" || *n == "q");
                        let (x, y) = point(p);
                        points.push((x, y, !curve || last));
                    }
                }
            }
            if points.len() > 1 && points.last().map(|p| (p.0, p.1)) == points.first().map(|p| (p.0, p.1)) {
                points.pop();
            }
            points
        })
        .collect()
}

/// Selawik's outline at 600 is its outline at 400 with the right sides
/// a pixel further right, at -16 and at -32: 'l' and 'H' exactly, and the
/// bowls of 'o', whose counter closes at its bottom.
#[test]
fn windows_widens_a_face_made_bold_by_moving_its_right_sides() {
    let n: Vec<Vec<&str>> = rows("n").collect();
    assert_eq!(n.len(), 18);
    for height in ["-16", "-32"] {
        for ch in ["6c", "48", "6f"] {
            let of = |weight: &str| {
                let line = n.iter().find(|p| p[1] == weight && p[2] == height && p[3] == ch).unwrap();
                contours(&line[4..].join(" "))
            };
            let (regular, bold) = (of("400"), of("600"));
            let ours = emboldened(&regular, 64);
            let strip = |c: &[Vec<(i32, i32, bool)>]| c.iter().map(|c| c.iter().map(|p| (p.0, p.1)).collect::<Vec<_>>()).collect::<Vec<_>>();
            assert_eq!(strip(&ours), strip(&bold), "{ch} at {height}");
            assert_eq!(of("700"), bold, "{ch} at {height}: 700 is 600");
        }
    }
}

/// The face a name and weight select, and whether it is made bold: the
/// nearest weight not heavier than asked, bold where two hundred lighter
/// than asked (but a bold face), tmWeight 700 then and every width a
/// pixel wider ("Firefox Browser 80%" at -13 as wide as on Windows).
#[test]
fn a_weight_selects_and_emboldens_selawiks_faces_as_gdi_does() {
    if !selawik() {
        return;
    }
    let db = fonts::db();
    let state = State::default();
    let f: Vec<Vec<&str>> = WINDOWS.lines().filter(|l| l.starts_with("f ")).map(|l| l.split('"').collect()).collect();
    assert_eq!(f.len(), 36);
    for p in f {
        // f "NAME" WEIGHT "FACE" TMWEIGHT "FULL" EXTENT
        let (name, weight) = (p[1], p[2].trim().parse::<i32>().unwrap());
        let (tm_weight, extent) = (p[4].trim().parse::<i32>().unwrap(), p[6].trim().parse::<i32>().unwrap());
        let windows_face = p[5];
        let font = Font::realize_in(db, &state, &logfont(name, weight, -13, 4)).unwrap();
        let width: i32 = "Firefox Browser 80%".chars().map(|c| font.advance(font.glyph(c as u32))).sum();
        assert_eq!((font.text_metrics().weight, width), (tm_weight, extent), "{name} {weight}: {} bold {}", font.face.full_name, font.bold);
        // (Windows names the regular face "Selawik Regular".)
        let full = if font.face.full_name == "Selawik" { "Selawik Regular" } else { font.face.full_name.as_str() };
        assert_eq!(full, windows_face, "{name} {weight}");
    }
}

/// Selawik at 400 and 600 (its regular face made bold) at eight heights:
/// TEXTMETRIC's height, widths and weight, and the widths and ABC of 'l'
/// and 'o', as Windows'.
#[test]
fn a_face_made_bold_measures_as_on_windows() {
    if !selawik() {
        return;
    }
    let db = fonts::db();
    let state = State::default();
    let m: Vec<Vec<&str>> = rows("m").filter(|p| p[1] != "700").collect();
    assert_eq!(m.len(), 16);
    for p in m {
        let (weight, height) = (p[1].parse::<i32>().unwrap(), p[2].parse::<i32>().unwrap());
        let n = |i: usize| p[i].parse::<i32>().unwrap();
        let font = Font::realize_in(db, &state, &logfont("Selawik", weight, height, 3)).unwrap();
        let tm = font.text_metrics();
        assert_eq!((tm.height, tm.average_width, tm.max_width, tm.weight), (n(3), n(4), n(5), n(7)), "{weight} {height}");
        let (l, o) = (font.glyph('l' as u32), font.glyph('o' as u32));
        assert_eq!(format!("{},{}", font.advance(l), font.advance(o)), p[8], "{weight} {height}");
        let (a, b, c) = font.abc(l);
        assert_eq!(format!("{a},{b},{c}"), p[9], "{weight} {height}");
    }
}

/// Selawik with only its regular face, at 600 and 700: emboldened as on
/// Windows, GGO_GRAY8_BITMAP's box and levels of 'l', 'H' and 'o' at
/// eight heights, as near Windows' as at 400.
#[test]
fn selawik_made_bold_is_smoothed_as_windows_smooths_it() {
    if !selawik() {
        return;
    }
    let db = fonts::db();
    // Only the regular face, as on Windows in the round.
    let regular = db.faces.iter().position(|f| f.win_family == "Selawik" && f.weight == 400).unwrap();
    let state = State::default();
    let lf_of = |weight: i32, height: i32, quality: u8| {
        let mut font = Font::realize_in(db, &state, &logfont("Selawik", 400, height, quality)).unwrap();
        assert_eq!(font.face.full_name, db.faces[regular].full_name);
        font.bold = weight > 400;
        font
    };
    let (mut same, mut all) = ([0usize; 2], [0usize; 2]);
    for p in rows("g8") {
        let (weight, height) = (p[1].parse::<i32>().unwrap(), p[2].parse::<i32>().unwrap());
        let font = lf_of(weight, height, 4);
        let ch = u32::from_str_radix(p[3], 16).unwrap();
        let b: Vec<i32> = p[4].split(',').map(|v| v.parse().unwrap()).collect();
        let windows: Vec<Vec<u8>> = p[5].split('/').map(|r| (0..r.len()).step_by(2).map(|i| r[i..i + 2].parse().unwrap()).collect()).collect();
        let levels = font.glyph_metrics_as(font.glyph(ch), None, false, 8, true).levels.unwrap();
        let k = usize::from(weight > 400);
        assert_eq!((levels.left, levels.top, levels.width as i32, levels.height as i32), (b[0], b[1], b[2], b[3]), "{weight} {height} {ch:x}: the box");
        for (y, row) in windows.iter().enumerate() {
            for (x, &w) in row.iter().enumerate() {
                all[k] += 1;
                same[k] += usize::from(levels.levels[y * levels.width + x] == w);
            }
        }
    }
    // (Every level, 2303 at 400 and 5184 made bold.)
    assert!(same == all && all[0] > 2000 && all[1] > 5000, "{same:?} of {all:?}");
}

/// GetGlyphOutline(GGO_NATIVE) of Selawik at 600 (its regular face made
/// bold) is Windows' widened outline, not the outline twice.
#[test]
fn ggo_native_of_a_face_made_bold_is_the_widened_outline() {
    if !selawik() {
        return;
    }
    let db = fonts::db();
    let state = State::default();
    for p in rows("n").filter(|p| p[1] == "600") {
        let height = p[2].parse::<i32>().unwrap();
        let font = Font::realize_in(db, &state, &logfont("Selawik", 600, height, 3)).unwrap();
        assert!(font.bold && font.face.weight == 400);
        let ch = u32::from_str_radix(p[3], 16).unwrap();
        let ours: Vec<Vec<(i32, i32)>> = font.glyph_metrics_as(font.glyph(ch), None, false, 1, true).contours.iter().map(|c| c.iter().map(|&(x, y, _)| ((x * 64.0).round() as i32, (y * 64.0).round() as i32)).collect()).collect();
        let windows: Vec<Vec<(i32, i32)>> = contours(&p[4..].join(" ")).iter().map(|c| c.iter().map(|p| (p.0, p.1)).collect()).collect();
        // (Each contour from the point GGO_NATIVE starts it at.)
        let ours: Vec<Vec<(i32, i32)>> = ours
            .into_iter()
            .zip(&windows)
            .map(|(mut c, w)| {
                if let Some(at) = c.iter().position(|p| *p == w[0]) {
                    c.rotate_left(at);
                }
                c
            })
            .collect();
        assert_eq!(ours, windows, "{ch:x} at {height}");
    }
}
