//! ClearType of the faces with programs and of Wine's Tahoma against
//! Windows (#1775): `testdata/cleartype1775-windows.txt` (its header says
//! what each line is).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::super::*;
use super::*;

const WINDOWS: &str = include_str!("testdata/cleartype1775-windows.txt");

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).unwrap()
}

fn channels(rgb: u32) -> [i32; 3] {
    [(rgb >> 16 & 0xFF) as i32, (rgb >> 8 & 0xFF) as i32, (rgb & 0xFF) as i32]
}

fn near(a: u32, b: u32) -> bool {
    channels(a).iter().zip(&channels(b)).all(|(x, y)| (x - y).abs() <= 1)
}

fn pixels(rows: &str) -> Vec<Vec<u32>> {
    rows.split('/').map(|r| (0..r.len()).step_by(6).map(|i| hex(&r[i..i + 6])).collect()).collect()
}

/// The round's faces by number: name (as OTW selects it), weight, italic.
fn faces() -> HashMap<u32, (String, i32, bool)> {
    WINDOWS
        .lines()
        .filter(|l| l.starts_with("face "))
        .map(|l| {
            let name = l.split('"').nth(1).unwrap();
            let rest: Vec<&str> = l.split('"').nth(2).unwrap().split_whitespace().collect();
            let name = if name == "Tahomx" { "Tahoma" } else { name };
            (l.split(' ').nth(1).unwrap().parse().unwrap(), (name.to_string(), rest[0].parse().unwrap(), rest[1] == "1"))
        })
        .collect()
}

struct Cell {
    face: u32,
    height: i32,
    ch: u32,
    width: i32,
    x0: i32,
    y0: i32,
    rows: Vec<Vec<u32>>,
}

fn cells() -> Vec<Cell> {
    WINDOWS
        .lines()
        .filter(|l| l.starts_with("u "))
        .map(|l| {
            let p: Vec<&str> = l.split(' ').collect();
            Cell { face: p[1].parse().unwrap(), height: p[2].parse().unwrap(), ch: hex(p[3]), width: p[4].parse().unwrap(), x0: p[5].parse().unwrap(), y0: p[6].parse().unwrap(), rows: pixels(p[7]) }
        })
        .collect()
}

fn logfont(face: &(String, i32, bool), height: i32, quality: u8) -> LogFont {
    LogFont { height, width: 0, escapement: 0, weight: face.1, italic: face.2, underline: false, strike: false, charset: 1, pitch: 0, quality, orientation: 0, out_precision: 0, clip_precision: 0, face: face.0.as_bytes().to_vec() }
}

/// Levels of `cell`'s glyph by a way of making them (`how`), drawn black
/// on white from (8, 8): pixel -> colour.
fn drawn(cell: &Cell, how: &dyn Fn(&Font, u16) -> Option<crate::win32::ttscan::Levels>) -> Option<HashMap<(i32, i32), u32>> {
    let faces = faces();
    let face = &faces[&cell.face];
    let font = Font::realize_in(fonts::db(), &State::default(), &logfont(face, cell.height, 5))?;
    let ascent = font.text_metrics().ascent;
    let g = font.glyph(cell.ch);
    let mut out = HashMap::new();
    if let Some(levels) = how(&font, g) {
        for row in 0..levels.height {
            for column in 0..levels.width {
                let j = levels.left + column as i32;
                let (x, y) = (8 + j.div_euclid(3), 8 + ascent + row as i32 - levels.top);
                let shift = 16 - 8 * j.rem_euclid(3) as u32;
                let pixel = out.entry((x, y)).or_insert(0xFF_FFFFu32);
                let value = u32::from(cleartype_blend(0, ((*pixel >> shift) & 0xFF) as u8, levels.levels[row * levels.width + column], levels.full));
                *pixel = (*pixel & !(0xFF << shift)) | value << shift;
            }
        }
    }
    Some(out)
}

fn compared(cell: &Cell, how: &dyn Fn(&Font, u16) -> Option<crate::win32::ttscan::Levels>) -> (usize, usize) {
    let Some(ours) = drawn(cell, how) else { return (0, 0) };
    let (mut same, mut all) = (0, 0);
    for (y, row) in cell.rows.iter().enumerate() {
        for (x, &windows) in row.iter().enumerate() {
            all += 1;
            same += usize::from(near(ours.get(&(cell.x0 + x as i32, cell.y0 + y as i32)).copied().unwrap_or(0xFF_FFFF), windows));
        }
    }
    (same, all)
}


fn shipped() -> bool {
    let there = ["Liberation Sans", "DejaVu Sans", "Carlito", "Tahoma"].iter().all(|f| fonts::db().family_index(f).is_some());
    if !there {
        eprintln!("skipping: OTW's fonts are not in the fonts folder");
    }
    there
}

/// As text draws it: `Font::subpixels`.
fn production(font: &Font, glyph: u16) -> Option<crate::win32::ttscan::Levels> {
    font.subpixels(glyph, font.device_cell())
}

/// Standard smoothing's levels, which ClearType text was drawn with before
/// (#1775), as subpixels: each pixel's level in all three.
fn grey(font: &Font, glyph: u16) -> Option<crate::win32::ttscan::Levels> {
    let l = font.drawn_pixels(glyph, font.parts(), font.device_cell())?;
    let levels = l.levels.iter().flat_map(|&v| [(u32::from(v) * 6 / u32::from(l.full.max(1))) as u8; 3]).collect();
    Some(crate::win32::ttscan::Levels { left: l.left * 3, top: l.top, width: l.width * 3, height: l.height, full: 6, levels })
}

/// Every character the round drew (lHoemaWg1 at -11, -13, -14 and -16) in
/// fifteen of OTW's faces: OTW's ClearType is Windows' at 85 pixels in a
/// hundred of the ink's boxes (every channel within 1), each face at 76 or
/// more (Liberation Serif's 1831 of 2389 the fewest; DejaVu Serif 91), where
/// standard smoothing's grey had 32; and the advances are untouched,
/// Windows' but for two of Tahoma's.
#[test]
fn hinted_faces_have_windows_cleartype_subpixels() {
    if !shipped() {
        return;
    }
    let cells = cells();
    assert_eq!(cells.len(), 540);
    let faces = faces();
    let (mut same, mut all, mut before) = (0, 0, 0);
    for (&id, face) in &faces {
        let (mut s, mut a) = (0, 0);
        for c in cells.iter().filter(|c| c.face == id) {
            let (x, y) = compared(c, &production);
            s += x;
            a += y;
            before += compared(c, &grey).0;
        }
        assert!(s * 100 >= a * 76, "{face:?}: {s} of {a}");
        same += s;
        all += a;
    }
    assert!(same * 100 >= all * 84, "{same} of {all}");
    assert!(before * 2 < same, "standard smoothing's {before}, ClearType's {same}");
    let widths = cells
        .iter()
        .filter(|c| {
            let f = Font::realize_in(fonts::db(), &State::default(), &logfont(&faces[&c.face], c.height, 5)).unwrap();
            f.advance(f.glyph(c.ch)) == c.width
        })
        .count();
    assert!(widths >= 538, "{widths} of 540 advances as Windows'");
}

/// Stems where Windows puts them, whole: Carlito's 'l' at -13 a pixel of
/// 2 4 6 4 2 sixths (its programs fit it to the pixel), Liberation Sans'
/// 1 3 5 6 4 2.
#[test]
fn cleartype_stems_are_windows() {
    if !shipped() {
        return;
    }
    for (face, ch) in [(9u32, 'l'), (0, 'l')] {
        let c = cells().into_iter().find(|c| c.face == face && c.height == -13 && c.ch == ch as u32).unwrap();
        let ours = drawn(&c, &production).unwrap();
        for (y, row) in c.rows.iter().enumerate() {
            for (x, &windows) in row.iter().enumerate() {
                let at = (c.x0 + x as i32, c.y0 + y as i32);
                let mine = ours.get(&at).copied().unwrap_or(0xFF_FFFF);
                assert!(near(mine, windows), "face {face} {ch} row {y} column {x}: {mine:06x}, Windows {windows:06x}");
            }
        }
    }
}

/// ClearType in DEFAULT_QUALITY and CLEARTYPE_QUALITY for every face the
/// round drew (DEFAULT_QUALITY's pixels were CLEARTYPE_QUALITY's in all)
/// and in DRAFT_QUALITY and PROOF_QUALITY (the same pixels, proof2994.c),
/// standard smoothing or none in the other qualities; up the page
/// smoothed where the face has no programs or its `gasp` asks for
/// symmetric smoothing.
#[test]
fn which_qualities_and_faces_draw_by_subpixels() {
    if !shipped() {
        return;
    }
    let db = fonts::db();
    for face in faces().values() {
        for (quality, subpixel) in [(0u8, true), (1, true), (2, true), (5, true), (4, false), (3, false), (6, false)] {
            assert_eq!(Font::realize_in(db, &State::default(), &logfont(face, -13, quality)).unwrap().subpixel, subpixel, "{face:?} lfQuality {quality}");
        }
        let font = Font::realize_in(db, &State::default(), &logfont(face, -13, 5)).unwrap();
        let smoothed = ["Carlito", "Caladea", "Gelasio", "Inconsolata SemiExpanded", "Tahoma"].contains(&face.0.as_str());
        assert_eq!(font.subpixel_rows(), if smoothed { ROWS } else { 1 }, "{face:?}");
    }
}

fn gdi(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn colorref(rgb: u32) -> u32 {
    (rgb >> 16 & 0xFF) | (rgb & 0xFF00) | (rgb & 0xFF) << 16
}

/// "AVATAR To office" at -13 in each face, lfQuality 5, by TextOutW at (4,
/// 4) (Liberation Sans also white on black, A49A9A on 1D1A1A and red on
/// green): drawn through GDI, Windows' pixels at most of the ink's box.
#[test]
fn cleartype_lines_are_drawn_as_windows_draws_them() {
    if !shipped() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(&ctx, &mut memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[screen, 200, 24]);
    gdi(&ctx, &mut memory, "SelectObject", &[hdc, bitmap]);
    gdi(&ctx, &mut memory, "SetBkMode", &[hdc, 1]);
    let text: Vec<u8> = "AVATAR To office".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes(0x600, &text);
    let faces = faces();
    let lines: Vec<Vec<&str>> = WINDOWS.lines().filter(|l| l.starts_with("v ")).map(|l| l.split(' ').collect()).collect();
    assert_eq!(lines.len(), 21);
    let (mut same, mut all) = (0, 0);
    let mut each = Vec::new();
    for p in lines {
        let face = &faces[&p[1].parse::<u32>().unwrap()];
        let (height, fg, bg) = (p[2].parse::<i32>().unwrap(), hex(p[3]), hex(p[4]));
        let (x0, y0) = (p[5].parse::<i32>().unwrap(), p[6].parse::<i32>().unwrap());
        let mut lf = vec![0u8; 60];
        lf[..4].copy_from_slice(&height.to_le_bytes());
        lf[16..20].copy_from_slice(&face.1.to_le_bytes());
        lf[20] = u8::from(face.2);
        lf[23] = 1;
        lf[26] = 5;
        lf[28..28 + face.0.len()].copy_from_slice(face.0.as_bytes());
        let _ = memory.write_bytes(0x200, &lf);
        let font = gdi(&ctx, &mut memory, "CreateFontIndirectA", &[0x200]);
        let old = gdi(&ctx, &mut memory, "SelectObject", &[hdc, font]);
        let brush = gdi(&ctx, &mut memory, "CreateSolidBrush", &[colorref(bg)]);
        gdi(&ctx, &mut memory, "SelectObject", &[hdc, brush]);
        gdi(&ctx, &mut memory, "PatBlt", &[hdc, 0, 0, 200, 24, 0x00F0_0021]);
        gdi(&ctx, &mut memory, "SetTextColor", &[hdc, colorref(fg)]);
        assert_eq!(gdi(&ctx, &mut memory, "TextOutW", &[hdc, 4, 4, 0x600, 16]), 1);
        let (mut s, mut a) = (0, 0);
        for (y, row) in pixels(p[7]).iter().enumerate() {
            for (x, &windows) in row.iter().enumerate() {
                let ours = colorref(gdi(&ctx, &mut memory, "GetPixel", &[hdc, (x0 + x as i32) as u32, (y0 + y as i32) as u32]));
                a += 1;
                s += usize::from(near(ours, windows));
            }
        }
        each.push(format!("{} {:06x}: {s}/{a}", face.0, fg));
        same += s;
        all += a;
        gdi(&ctx, &mut memory, "SelectObject", &[hdc, old]);
        gdi(&ctx, &mut memory, "DeleteObject", &[font]);
    }
    assert!(same * 100 >= all * 80 && all > 20000, "{same} of {all}: {each:?}");
}

