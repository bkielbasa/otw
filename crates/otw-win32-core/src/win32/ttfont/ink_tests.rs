//! Where glyphs' ink is, against Windows (#904): what
//! scripts/windows-oracle/fontink.c printed on Windows Server 2025 (runs
//! 50471923468 and 50474580775) for the fonts OTW ships, loaded from the
//! same files, without the lines of smoothing that OTW does not draw
//! (ClearType's).
//!
//! `testdata/fontink-windows.txt`:
//! - `b3`: GetGlyphOutlineW(GGO_METRICS)'s gmptGlyphOrigin and gmBlackBox
//!   of U+0020..U+007E in a font without smoothing (lfQuality 3), as
//!   X,Y,W,H; `b4 CODE:X,Y,W,H`: the ones standard smoothing (lfQuality
//!   4) has otherwise;
//! - `t Q LEFT RIGHT WIDTH "TEXT"`: the first and last column with ink
//!   of TextOutW at x 10 in lfQuality Q, and GetTextExtentPoint32W;
//! - `g CODE X,Y,W,H ROWS`: GGO_BITMAP's rows in hex (lfQuality 3).
//!
//! `testdata/fontoutline-windows.txt`, for three faces at three heights:
//! - `o CODE X,Y l X,Y ... q X,Y ... ; ...`: GGO_NATIVE's contours in
//!   64ths of a pixel (the same in lfQuality 3 and 4);
//! - `a CODE X,Y,W,H ROWS`: GGO_GRAY4_BITMAP's levels in lfQuality 4, a
//!   character 0..9, a..g per pixel.
//!
//! `testdata/fontpixels-windows.txt`: `x 4 CODE 4 ROWS`, TextOutW's
//! pixels of each character of DejaVu Sans at -16 with standard
//! smoothing (#966).
//!
//! OTW's interpreter leaves every measured outline where Windows' does
//! (#966); some pixels still differ, by the scan conversion: each test
//! holds how many glyphs differ, so that none is lost and a gain is seen.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WINDOWS: &str = include_str!("testdata/fontink-windows.txt");
const OUTLINES: &str = include_str!("testdata/fontoutline-windows.txt");

fn logfont(face: &str, height: i32, weight: i32, italic: bool, quality: u8) -> LogFont {
    LogFont { height, width: 0, escapement: 0, weight, italic, underline: false, strike: false, charset: 1, pitch: 0, quality, face: face.as_bytes().to_vec() }
}

fn quad(text: &str) -> [i32; 4] {
    let mut values = text.split(',').map(|n| n.parse::<i32>().unwrap());
    [values.next().unwrap(), values.next().unwrap(), values.next().unwrap(), values.next().unwrap()]
}

#[derive(Default)]
struct Height {
    height: i32,
    /// Without smoothing, and what standard smoothing has otherwise.
    boxes: Vec<[i32; 4]>,
    smoothed: Vec<(u32, [i32; 4])>,
    /// lfQuality, the first and last column with ink, the text.
    texts: Vec<(u8, i32, i32, String)>,
    /// The character, its origin and box, its rows.
    bitmaps: Vec<(u32, [i32; 4], Vec<String>)>,
    /// The same of the smoothed levels.
    levels: Vec<(u32, [i32; 4], Vec<String>)>,
    /// The character and its contours: each point and whether it is on
    /// the curve.
    outlines: Vec<(u32, Vec<Vec<(i32, i32, bool)>>)>,
}

struct Measured {
    face: String,
    weight: i32,
    italic: bool,
    heights: Vec<Height>,
}

/// GGO_NATIVE's contours: a start, then lines (`l`) and splines (`q`: its
/// last point on the curve, the others off).
fn native(text: &str) -> Vec<Vec<(i32, i32, bool)>> {
    let point = |text: &str| {
        let (x, y) = text.split_once(',').unwrap();
        (x.parse::<i32>().unwrap(), y.parse::<i32>().unwrap())
    };
    let mut contours = Vec::new();
    for contour in text.split(" ; ").filter(|c| !c.is_empty()) {
        let mut points: Vec<(i32, i32, bool)> = Vec::new();
        let mut spline = false;
        let mut group: Vec<(i32, i32)> = Vec::new();
        let flush = |points: &mut Vec<(i32, i32, bool)>, group: &mut Vec<(i32, i32)>, spline: bool| {
            let last = group.len().saturating_sub(1);
            points.extend(group.drain(..).enumerate().map(|(i, p)| (p.0, p.1, !spline || i == last)));
        };
        for (i, token) in contour.split_whitespace().enumerate() {
            match token {
                "l" | "q" => {
                    flush(&mut points, &mut group, spline);
                    spline = token == "q";
                }
                _ if i == 0 => points.push((point(token).0, point(token).1, true)),
                _ => group.push(point(token)),
            }
        }
        flush(&mut points, &mut group, spline);
        contours.push(points);
    }
    contours
}

/// Contours as a set to compare: no point twice in a row, each contour
/// from its least point, the contours in order.
fn canonical(contours: &[Vec<(i32, i32, bool)>]) -> Vec<Vec<(i32, i32, bool)>> {
    let mut out: Vec<Vec<(i32, i32, bool)>> = contours
        .iter()
        .filter_map(|contour| {
            let n = contour.len();
            let kept: Vec<(i32, i32, bool)> = (0..n).filter(|&i| n == 1 || contour[i] != contour[(i + n - 1) % n]).map(|i| contour[i]).collect();
            (kept.len() > 1).then(|| (0..kept.len()).map(|start| kept[start..].iter().chain(&kept[..start]).copied().collect::<Vec<_>>()).min().unwrap())
        })
        .collect();
    out.sort();
    out
}

fn measured() -> Vec<Measured> {
    measured_in(WINDOWS)
}

fn measured_in(text: &str) -> Vec<Measured> {
    fn last(faces: &mut [Measured]) -> &mut Height {
        faces.last_mut().unwrap().heights.last_mut().unwrap()
    }
    let mut faces: Vec<Measured> = Vec::new();
    for line in text.lines() {
        let (tag, rest) = line.split_once(' ').unwrap();
        match tag {
            "font" => {
                let (face, rest) = rest.strip_prefix('"').unwrap().split_once('"').unwrap();
                let values: Vec<i32> = rest.replace("weight", "").replace("italic", "").split_whitespace().map(|n| n.parse().unwrap()).collect();
                faces.push(Measured { face: face.to_string(), weight: values[0], italic: values[1] != 0, heights: Vec::new() });
            }
            "h" => faces.last_mut().unwrap().heights.push(Height { height: rest.parse().unwrap(), ..Height::default() }),
            "b3" => last(&mut faces).boxes = rest.split_whitespace().map(quad).collect(),
            "b4" => last(&mut faces).smoothed = rest.split_whitespace().map(|pair| pair.split_once(':').unwrap()).map(|(code, value)| (u32::from_str_radix(code, 16).unwrap(), quad(value))).collect(),
            "t" => {
                let (numbers, text) = rest.split_once(" \"").unwrap();
                let values: Vec<i32> = numbers.split_whitespace().map(|n| n.parse().unwrap()).collect();
                last(&mut faces).texts.push((values[0] as u8, values[1], values[2], text.trim_end_matches('"').to_string()));
            }
            "g" | "a" => {
                let mut parts = rest.split_whitespace();
                let code = u32::from_str_radix(parts.next().unwrap(), 16).unwrap();
                let place = quad(parts.next().unwrap());
                let rows = parts.next().unwrap_or("").split('/').map(str::to_string).collect();
                let h = last(&mut faces);
                if tag == "g" { &mut h.bitmaps } else { &mut h.levels }.push((code, place, rows));
            }
            "o" => {
                let (code, contours) = rest.split_once(' ').unwrap_or((rest, ""));
                last(&mut faces).outlines.push((u32::from_str_radix(code, 16).unwrap(), native(contours)));
            }
            _ => {}
        }
    }
    faces
}

fn realized(face: &Measured, height: i32, quality: u8) -> Option<Font> {
    let font = Font::realize(&State::default(), &logfont(&face.face, height, face.weight, face.italic, quality))?;
    let right = font.face.win_family == face.face && (font.face.weight > 550) == (face.weight > 550) && (font.face.style != 0) == face.italic;
    right.then_some(font)
}

/// What a test found: how many glyphs (or lines) it compared, how many
/// differed, and the first of those.
#[derive(Default)]
struct Tally {
    checked: usize,
    wrong: usize,
    first: Vec<String>,
}

impl Tally {
    fn add(&mut self, same: bool, what: impl FnOnce() -> String) {
        self.checked += 1;
        if !same {
            self.wrong += 1;
            if self.first.len() < 40 {
                self.first.push(what());
            }
        }
    }

    /// `known` of `checked` differ (by the scan conversion); not one
    /// more, and where fewer do, the number here is brought down.
    fn holds(&self, checked: usize, known: usize) {
        hold(&[(self, checked, known)]);
    }
}

fn hold(tallies: &[(&Tally, usize, usize)]) {
    let wrong: Vec<String> = tallies
        .iter()
        .filter(|(tally, checked, known)| tally.checked != *checked || tally.wrong != *known)
        .map(|(tally, checked, known)| format!("{} of {} differ (known: {known} of {checked}):\n{}", tally.wrong, tally.checked, tally.first.join("\n")))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_measurements_are_all_there() {
    let faces = measured();
    assert_eq!(faces.len(), 17);
    for face in &faces {
        assert_eq!(face.heights.len(), 16, "{}", face.face);
        assert!(face.heights.iter().all(|h| h.boxes.len() == 95 && h.texts.len() == 4), "{}", face.face);
    }
    let bitmaps: usize = faces.iter().flat_map(|f| &f.heights).map(|h| h.bitmaps.len()).sum();
    assert_eq!(bitmaps, 3 * 3 * 94);
    let outlines = measured_in(OUTLINES);
    assert_eq!(outlines.len(), 3);
    assert!(outlines.iter().all(|f| f.heights.len() == 3 && f.heights.iter().all(|h| h.outlines.len() == 94 && h.levels.len() == 94)));
    // A spline's last point is on the curve, a line's are all.
    assert_eq!(native("1,2 l 3,4 q 5,6 7,8 ; 9,9 l 0,0"), [vec![(1, 2, true), (3, 4, true), (5, 6, false), (7, 8, true)], vec![(9, 9, true), (0, 0, true)]]);
    // The same contour from another point, with a point twice.
    assert_eq!(canonical(&[vec![(3, 4, true), (5, 6, false), (5, 6, false), (1, 2, true)]]), canonical(&[vec![(1, 2, true), (3, 4, true), (5, 6, false)]]));
}

/// GetGlyphOutline(GGO_NATIVE): the outline the font's instructions
/// leave at the size is Windows'.
#[test]
fn fitted_outlines_are_windows() {
    let mut tally = Tally::default();
    for face in measured_in(OUTLINES) {
        for h in &face.heights {
            let Some(font) = realized(&face, h.height, 3) else { continue };
            for (code, windows) in &h.outlines {
                let ours = font.fitted_as(font.glyph(*code), false).map(|outline| outline.contours()).unwrap_or_default();
                // (Smoothing does not change what GGO_NATIVE gives.)
                tally.add(canonical(&ours) == canonical(windows), || format!("{} at {}: U+{code:04X}\n  {:?}\n  Windows {:?}", face.face, h.height, canonical(&ours), canonical(windows)));
            }
        }
    }
    tally.holds(3 * 3 * 94, 0);
}

/// GetGlyphOutline(GGO_METRICS) and GetCharABCWidths: the black box of
/// each glyph, without smoothing and with standard smoothing.
#[test]
fn black_boxes_are_windows() {
    let mut tallies = [Tally::default(), Tally::default()];
    for face in measured() {
        for h in &face.heights {
            for (k, quality) in [3u8, 4].into_iter().enumerate() {
                let Some(font) = realized(&face, h.height, quality) else { continue };
                for (i, mono) in h.boxes.iter().enumerate() {
                    let code = 0x20 + i as u32;
                    let windows = if quality == 4 { h.smoothed.iter().find(|s| s.0 == code).map_or(*mono, |s| s.1) } else { *mono };
                    let m = font.glyph_metrics(font.glyph(code), None, false);
                    let ours = [m.origin.0, m.origin.1, m.black.0 as i32, m.black.1 as i32];
                    tallies[k].add(ours == windows, || format!("{} {} {} at {} quality {quality}: U+{code:04X} {ours:?}, Windows {windows:?}", face.face, face.weight, face.italic, h.height));
                }
            }
        }
    }
    // (Selawik's, a font without instructions, at a cell height too: its
    // outline is at the whole em, #966, `selawik_is_drawn_at_the_whole_em`.)
    hold(&[(&tallies[0], 17 * 16 * 95, 0), (&tallies[1], 17 * 16 * 95, 0)]);
}

/// GetGlyphOutline(GGO_BITMAP): the pixels of each glyph without
/// smoothing.
#[test]
fn bitmaps_are_windows() {
    let mut tally = Tally::default();
    for face in measured() {
        for h in face.heights.iter().filter(|h| !h.bitmaps.is_empty()) {
            let Some(font) = realized(&face, h.height, 3) else { continue };
            for (code, place, rows) in &h.bitmaps {
                let m = font.glyph_metrics_as(font.glyph(*code), None, false, 1, true);
                let (w, bytes) = (m.black.0 as usize, m.bitmap(GGO_BITMAP));
                let pitch = w.div_ceil(32) * 4;
                let ours: Vec<String> = bytes.chunks(pitch.max(1)).map(|row| row[..w.div_ceil(8)].iter().map(|b| format!("{b:02x}")).collect()).collect();
                let at = [m.origin.0, m.origin.1, m.black.0 as i32, m.black.1 as i32];
                tally.add(at == *place && ours == *rows, || format!("{} at {}: U+{code:04X} {at:?} {}, Windows {place:?} {}", face.face, h.height, ours.join("/"), rows.join("/")));
            }
        }
    }
    tally.holds(3 * 3 * 94, 27);
}

/// GetGlyphOutline(GGO_GRAY4_BITMAP) in a font with standard smoothing:
/// each pixel's level of 16.
#[test]
fn smoothed_levels_are_windows() {
    let mut tally = Tally::default();
    for face in measured_in(OUTLINES) {
        for h in &face.heights {
            let Some(font) = realized(&face, h.height, 4) else { continue };
            for (code, place, rows) in &h.levels {
                let m = font.glyph_metrics_as(font.glyph(*code), None, false, 4, true);
                let (w, bytes) = (m.black.0 as usize, m.bitmap(GGO_GRAY4_BITMAP));
                let pitch = (w + 3) & !3;
                let ours: Vec<String> = bytes.chunks(pitch.max(1)).map(|row| row[..w].iter().map(|&level| char::from_digit(level as u32, 17).unwrap()).collect()).collect();
                let at = [m.origin.0, m.origin.1, m.black.0 as i32, m.black.1 as i32];
                tally.add(at == *place && ours == *rows, || format!("{} at {}: U+{code:04X} {at:?} {}, Windows {place:?} {}", face.face, h.height, ours.join("/"), rows.join("/")));
            }
        }
    }
    // (Most of them by one level of a pixel or two: the outlines are
    // Windows', the scan conversion is not yet.)
    tally.holds(3 * 3 * 94, 65);
}

/// TextOut: the first and the last column a line's ink is in, without
/// smoothing and with standard smoothing.
#[test]
fn a_lines_ink_is_where_windows_puts_it() {
    let mut tallies = [Tally::default(), Tally::default()];
    for face in measured() {
        for h in &face.heights {
            for (quality, left, right, text) in &h.texts {
                let Some(font) = realized(&face, h.height, *quality) else { continue };
                let glyphs: Vec<u16> = text.chars().map(|c| font.glyph(c as u32)).collect();
                let run = layout(&font, &DcAttrs::default(), 10, 10, &glyphs, None, false);
                let pixels = run.pixels.as_ref().expect("an upright run has its pixels");
                assert!(pixels.iter().all(|p| p.2 != 0 && (*quality == 4 || p.2 == 255)));
                let ours = (pixels.iter().map(|p| p.0).min().unwrap_or(-1), pixels.iter().map(|p| p.0).max().unwrap_or(-1));
                tallies[usize::from(*quality == 4)].add(ours == (*left, *right), || format!("{} {} {} at {} quality {quality}: {text} {ours:?}, Windows {:?}", face.face, face.weight, face.italic, h.height, (left, right)));
            }
        }
    }
    // (With standard smoothing a pixel one part of sixteen covers is not
    // drawn: `smoothed_alpha`, #966.)
    hold(&[(&tallies[0], 17 * 16 * 2, 0), (&tallies[1], 17 * 16 * 2, 0)]);
}

/// #904's line: "AVATAR To office" in DejaVu Sans 16 is 136 wide and its
/// ink 135 on Windows; OTW drew the unfitted outlines, a pixel wider
/// than the text measured.
#[test]
fn the_labels_guests_line_has_its_ink_inside_its_width() {
    let Some(font) = Font::realize(&State::default(), &logfont("DejaVu Sans", -16, 400, false, 0)).filter(|f| f.face.win_family == "DejaVu Sans") else { return };
    let text = "AVATAR To office";
    let glyphs: Vec<u16> = text.chars().map(|c| font.glyph(c as u32)).collect();
    let run = layout(&font, &DcAttrs::default(), 10, 10, &glyphs, None, false);
    let pixels = run.pixels.unwrap();
    let (left, right) = (pixels.iter().map(|p| p.0).min().unwrap(), pixels.iter().map(|p| p.0).max().unwrap());
    assert_eq!((left, right, right - left + 1), (10, 144, 135));
    assert_eq!(glyphs.iter().map(|&g| font.advance(g)).sum::<i32>(), 136);
    // Each glyph is drawn from the outline that gave its advance: the
    // contours of the run are the fitted ones, on whole pixels where the
    // font's instructions put a stem.
    let a = font.fitted(glyphs[0]).unwrap();
    assert_eq!(a.advance, font.advance(glyphs[0]));
    assert!(a.points.iter().filter(|p| p.1 == 0).count() >= 4, "A stands on the baseline: {:?}", a.points);
}

/// TextOut of one character with standard smoothing, black on white:
/// how dark each pixel of its cell is on Windows (#966; run 50474580775,
/// fontink.c's `x 4` lines of DejaVu Sans at -16, kept in
/// `testdata/fontpixels-windows.txt`: two hex digits per pixel, 255 less
/// the green, from column 4 of a surface the character was drawn on at
/// (8, 8), each row of its cell). A pixel's darkness is its level's
/// (`smoothed_alpha`), not the level's share of 255.
#[test]
fn smoothed_pixels_are_windows() {
    let Some(font) = Font::realize(&State::default(), &logfont("DejaVu Sans", -16, 400, false, 4)).filter(|f| f.face.win_family == "DejaVu Sans") else { return };
    let height = font.text_metrics().height;
    let mut tally = Tally::default();
    for line in include_str!("testdata/fontpixels-windows.txt").lines().filter(|line| line.starts_with("x 4 ")) {
        let parts: Vec<&str> = line.split(' ').collect();
        let code = u32::from_str_radix(parts[2], 16).unwrap();
        let from: i32 = parts[3].parse().unwrap();
        let windows: Vec<&str> = parts[4].split('/').collect();
        assert_eq!(windows.len() as i32, height, "U+{code:04X}");
        let glyph = font.glyph(code);
        let run = layout(&font, &DcAttrs::default(), 8, 8, &[glyph], None, false);
        let pixels = run.pixels.unwrap();
        let ours: Vec<String> = (8..8 + height)
            .map(|y| (from..from + windows[0].len() as i32 / 2).map(|x| format!("{:02x}", pixels.iter().find(|p| (p.0, p.1) == (x, y)).map_or(0, |p| p.2))).collect())
            .collect();
        tally.add(ours == windows, || format!("U+{code:04X}\n  {}\n  Windows {}", ours.join("/"), windows.join("/")));
    }
    // (Those whose levels differ as in `smoothed_levels_are_windows`: a
    // level up or down of a pixel or two.)
    tally.holds(94, 7);
}

/// The darkness of each level of sixteen (#966).
#[test]
fn a_smoothed_level_darkens_as_windows_does() {
    let darkness: Vec<u8> = (0..=16).map(|level| smoothed_alpha(level, 16)).collect();
    assert_eq!(darkness, [0, 0, 15, 22, 30, 38, 47, 56, 66, 77, 88, 101, 115, 131, 151, 178, 255]);
    // About 1 - (1 - level/16)^(1/2.3) of 255, from level 2.
    for level in 2..=16u8 {
        let about = 255.0 * (1.0 - (1.0 - f64::from(level) / 16.0).powf(1.0 / 2.3));
        assert!((f64::from(darkness[usize::from(level)]) - about).abs() < 1.0, "{level}: {about}");
    }
    assert_eq!((smoothed_alpha(32, 64), smoothed_alpha(1, 4), smoothed_alpha(0, 0)), (128, 64, 0));
}

/// Selawik, a font without instructions, as Windows scales it (#966 part
/// 2; scripts/windows-oracle/selawik966.py, run 50514062005, kept in
/// `testdata/selawik966-windows.txt`: `o HEIGHT CODE` GGO_NATIVE's points
/// in 64ths, `;` between contours, `q` after a spline's; `b HEIGHT 3 CODE`
/// GGO_BITMAP's rows): at a cell height of 16 or 20 its em is 12 or 15
/// pixels for the outline (12.03 and 15.04 for its widths), each point
/// rounded to the nearest 64th, halves up, and a mirrored component
/// (`)` is `(` turned over) scaled before it is turned.
#[test]
fn selawik_is_drawn_at_the_whole_em() {
    let selawik = |height: i32, quality: u8| Font::realize(&State::default(), &logfont("Selawik", height, 400, false, quality)).filter(|f| f.face.win_family == "Selawik");
    if selawik(16, 3).is_none() {
        return;
    }
    let (mut outlines, mut bitmaps) = (Tally::default(), Tally::default());
    for line in include_str!("testdata/selawik966-windows.txt").lines() {
        let parts: Vec<&str> = line.split(' ').collect();
        match parts[0] {
            "o" => {
                let (height, code) = (parts[1].parse().unwrap(), u32::from_str_radix(parts[2], 16).unwrap());
                let font = selawik(height, 3).unwrap();
                let ours: Vec<(i32, i32)> = font.whole_em_outline(font.glyph(code)).unwrap_or_default().into_iter().flatten().map(|(x, y, _)| (x, y)).collect();
                // A contour's first point may be the middle of two off the
                // curve (GGO_NATIVE starts on the curve): the others are
                // the font's own.
                let windows: Vec<(i32, i32)> = parts[3..]
                    .join(" ")
                    .split(" ; ")
                    .flat_map(|contour| contour.split(' ').skip(1).filter_map(|p| p.split_once(',')).map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap())).collect::<Vec<_>>())
                    .collect();
                let missing: Vec<&(i32, i32)> = windows.iter().filter(|p| !ours.contains(p)).collect();
                outlines.add(missing.is_empty(), || format!("Selawik at {height}: U+{code:04X} not ours: {missing:?}"));
            }
            "b" => {
                let (height, code) = (parts[1].parse().unwrap(), u32::from_str_radix(parts[3], 16).unwrap());
                let font = selawik(height, 3).unwrap();
                let m = font.glyph_metrics_as(font.glyph(code), None, false, 1, true);
                let (w, bytes) = (m.black.0 as usize, m.bitmap(GGO_BITMAP));
                let pitch = w.div_ceil(32) * 4;
                let ours: Vec<String> = bytes.chunks(pitch.max(1)).map(|row| row[..w.div_ceil(8)].iter().map(|b| format!("{b:02x}")).collect()).collect();
                bitmaps.add(ours.join("/") == parts[4], || format!("Selawik at {height}: U+{code:04X} {}, Windows {}", ours.join("/"), parts[4]));
            }
            _ => {}
        }
    }
    // (The outlines are all Windows'; 14 bitmaps still differ by a pixel
    // or two of a curve, the scan conversion's: as `bitmaps_are_windows`.)
    hold(&[(&outlines, 6 * 94, 0), (&bitmaps, 6 * 94, 14)]);
}
