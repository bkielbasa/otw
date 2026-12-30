//! ClearType against Windows (#1766): `testdata/cleartype1766-windows.txt`
//! (its header says what each line is), Selawik drawn by TextOutW in
//! lfQuality 0 and 5 on Windows Server 2025.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::{kernel::pe::ImportName, win32::nt6::testing::Sparse};

use super::super::*;
use super::*;

const WINDOWS: &str = include_str!("testdata/cleartype1766-windows.txt");

fn selawik() -> bool {
    let there = fonts::db().faces.iter().any(|f| f.win_family == "Selawik");
    if !there {
        eprintln!("skipping: Selawik is not in the fonts folder");
    }
    there
}

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).unwrap()
}

fn channels(rgb: u32) -> [i32; 3] {
    [(rgb >> 16 & 0xFF) as i32, (rgb >> 8 & 0xFF) as i32, (rgb & 0xFF) as i32]
}

fn near(a: u32, b: u32) -> bool {
    channels(a).iter().zip(&channels(b)).all(|(x, y)| (x - y).abs() <= 1)
}

/// A kept glyph: what was drawn and the box of Windows' pixels.
struct Glyph {
    quality: u8,
    weight: i32,
    height: i32,
    text: u32,
    back: u32,
    ch: u32,
    /// What is drawn (`ch`, or smooth1756's line) and from where.
    chars: Vec<u32>,
    origin: i32,
    x0: i32,
    y0: i32,
    rows: Vec<Vec<u32>>,
}

fn pixels(rows: &str) -> Vec<Vec<u32>> {
    rows.split('/').map(|r| (0..r.len()).step_by(6).map(|i| hex(&r[i..i + 6])).collect()).collect()
}

fn glyphs() -> Vec<Glyph> {
    WINDOWS
        .lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split(' ').collect();
            match p[0] {
                "t" => Some(Glyph { quality: p[1].parse().unwrap(), weight: p[2].parse().unwrap(), height: p[3].parse().unwrap(), text: 0, back: 0xFF_FFFF, ch: hex(p[4]), chars: vec![hex(p[4])], origin: 8, x0: p[6].parse().unwrap(), y0: 8 + p[7].parse::<i32>().unwrap(), rows: pixels(p[8]) }),
                "c" => Some(Glyph { quality: p[1].parse().unwrap(), weight: 400, height: p[2].parse().unwrap(), text: hex(p[3]), back: hex(p[4]), ch: hex(p[5]), chars: vec![hex(p[5])], origin: 8, x0: p[7].parse().unwrap(), y0: 8 + p[8].parse::<i32>().unwrap(), rows: pixels(p[9]) }),
                "s" => Some(Glyph { quality: 5, weight: p[1].parse().unwrap(), height: p[2].parse().unwrap(), text: hex(p[3]), back: hex(p[4]), ch: 0, chars: "Firefox Browser 80%".chars().map(|c| c as u32).collect(), origin: 4, x0: p[5].parse().unwrap(), y0: p[6].parse().unwrap(), rows: pixels(p[7]) }),
                _ => None,
            }
        })
        .collect()
}

fn logfont(weight: i32, height: i32, quality: u8) -> LogFont {
    LogFont { height, width: 0, escapement: 0, weight, italic: false, underline: false, strike: false, charset: 1, pitch: 0, quality, orientation: 0, out_precision: 0, clip_precision: 0, face: b"Selawik".to_vec() }
}

/// OTW's pixels of `glyph` drawn from its origin over its background, from
/// its subpixel levels (`Font::subpixels_as`), advancing as GDI does.
fn drawn(glyph: &Glyph, rows: i32, bias: i32) -> HashMap<(i32, i32), u32> {
    let db = fonts::db();
    let state = State::default();
    let mut font = Font::realize_in(db, &state, &logfont(400, glyph.height, glyph.quality)).unwrap();
    // (Made bold from the regular face, as in the round.)
    font.bold = glyph.weight > 400;
    assert!(font.subpixel, "lfQuality {} draws by subpixels", glyph.quality);
    let ascent = font.text_metrics().ascent;
    let mut out = HashMap::new();
    let mut pen = glyph.origin;
    for &c in &glyph.chars {
        let g = font.glyph(c);
        if let Some(levels) = font.subpixels_as(g, font.device_cell(), rows, bias) {
            for row in 0..levels.height {
                for column in 0..levels.width {
                    let j = levels.left + column as i32;
                    let (x, y) = (pen + j.div_euclid(3), glyph.origin + ascent + row as i32 - levels.top);
                    let shift = 16 - 8 * j.rem_euclid(3) as u32;
                    let pixel = out.entry((x, y)).or_insert(glyph.back);
                    let (text, back) = ((glyph.text >> shift) & 0xFF, (*pixel >> shift) & 0xFF);
                    let value = u32::from(cleartype_blend(text as u8, back as u8, levels.levels[row * levels.width + column], levels.full));
                    *pixel = (*pixel & !(0xFF << shift)) | value << shift;
                }
            }
        }
        pen += font.advance(g);
    }
    out
}

/// (Pixels like Windows', all) over the box of Windows' ink.
fn compared(glyph: &Glyph, rows: i32, bias: i32) -> (usize, usize) {
    let ours = drawn(glyph, rows, bias);
    let mut same = 0;
    let mut all = 0;
    for (y, row) in glyph.rows.iter().enumerate() {
        for (x, &windows) in row.iter().enumerate() {
            let at = (glyph.x0 + x as i32, glyph.y0 + y as i32);
            all += 1;
            same += usize::from(near(ours.get(&at).copied().unwrap_or(glyph.back), windows));
        }
    }
    (same, all)
}

/// Selawik's 'l', 'I', 'i' and '|' at -6 to -40 and 'l', 'H', 'o' at 400
/// and 600 in lfQuality 5 (and 0, the same), black on white, white on
/// black and red on green, and smooth1756's "Firefox Browser 80%" in
/// seven pairs of colours: OTW's subpixels are Windows' at about 90
/// pixels in a hundred of the ink's boxes (96 of the single glyphs'),
/// every channel within 1; the rest are where an edge crosses a row.
#[test]
fn cleartype_glyphs_have_windows_subpixels() {
    if !selawik() {
        return;
    }
    let glyphs = glyphs();
    assert_eq!(glyphs.len(), 214);
    let (mut same, mut all) = (0, 0);
    for g in &glyphs {
        let (s, a) = compared(g, ROWS, BIAS);
        same += s;
        all += a;
    }
    // (31757 of 35418.)
    assert!(same * 100 >= all * 89 && all > 35000, "{same} of {all}");
    // One sample a row, not smoothed up the page, fits fewer (31428).
    let one: usize = glyphs.iter().map(|g| compared(g, 1, BIAS).0).sum();
    assert!(one < same, "one sample a row: {one} of {all}, {ROWS}: {same}");
    // The stems the round measured, whole: 'l' at -16 two pixels of 2 4 6 |
    // 5 3 1 sixths, 'I' 1 3 5 | 6 5 3 | 1.
    for (ch, height) in [('l', -16), ('I', -16)] {
        let g = glyphs.iter().find(|g| g.ch == ch as u32 && g.height == height && g.quality == 5 && g.text == 0).unwrap();
        let ours = drawn(g, ROWS, BIAS);
        let row = g.rows.len() as i32 / 2;
        for (x, &windows) in g.rows[row as usize].iter().enumerate() {
            let ours = ours.get(&(g.x0 + x as i32, g.y0 + row)).copied().unwrap_or(0xFF_FFFF);
            assert!(near(ours, windows), "{ch} at {height}, column {x}: {ours:06x}, Windows {windows:06x}");
        }
    }
}

/// Gamma 1.2 per channel: black on white a third 182, two thirds 102 (as
/// Windows' 0xb6 and 0x66), half 143 and five sixths 57 (Windows 144 and
/// 58), white on black
/// 102 and 182; a4 over 1d halfway 102.
#[test]
fn a_subpixel_blends_with_gamma_1_2() {
    let black: Vec<u8> = (0..=6).map(|k| cleartype_blend(0, 255, k, 6)).collect();
    let white: Vec<u8> = (0..=6).map(|k| cleartype_blend(255, 0, k, 6)).collect();
    assert_eq!(black, [255, 219, 182, 143, 102, 57, 0]);
    assert_eq!((white[2], white[4], white[0], white[6]), (102, 182, 0, 255));
    assert_eq!(cleartype_blend(0xa4, 0x1d, 3, 6), 102);
}

/// The blender of one text colour gives `cleartype_blend`'s value for
/// every channel, background and share, the first time and from what it
/// kept (#1780).
#[test]
fn a_text_colours_blender_is_the_blend() {
    for color in [0x00_0000u32, 0xFF_FFFF, 0xA4_1D7F] {
        let mut blender = Blender::new(color, 6);
        for _ in 0..2 {
            for back in 0..=255u8 {
                for share in 0..=7u8 {
                    for (channel, shift) in [(0, 16), (1, 8), (2, 0)] {
                        assert_eq!(blender.mix(channel, back, share), cleartype_blend((color >> shift) as u8, back, share, 6), "{color:06x} {channel} over {back} at {share}");
                    }
                }
            }
        }
        let under = 0x12_3456;
        let expected = |shift: u32, share: u8| u32::from(cleartype_blend((color >> shift) as u8, (under >> shift) as u8, share, 6)) << shift;
        assert_eq!(blender.pixel(0x8012_3456, [1, 6, 0]), expected(16, 1) | expected(8, 6) | expected(0, 0), "no alpha byte");
    }
}

/// Selawik in DEFAULT_QUALITY and CLEARTYPE_QUALITY is drawn by its
/// subpixels, ANTIALIASED_QUALITY keeps standard smoothing; a face with
/// programs (Liberation Sans for Arial) is drawn by them too (#1775).
#[test]
fn which_fonts_are_drawn_by_subpixels() {
    if !selawik() {
        return;
    }
    let db = fonts::db();
    let state = State::default();
    for (quality, subpixel) in [(0u8, true), (5, true), (4, false), (3, false), (6, false)] {
        assert_eq!(Font::realize_in(db, &state, &logfont(400, -15, quality)).unwrap().subpixel, subpixel, "lfQuality {quality}");
    }
    let mut arial = logfont(400, -15, 5);
    arial.face = b"Arial".to_vec();
    assert!(Font::realize_in(db, &state, &arial).unwrap().subpixel);
}

/// Where Windows' text has coloured fringes OTW draws by subpixels:
/// lfQuality 0 to 5 of three faces (`proof2994.c`, #2994: PrusaSlicer's
/// message text, a PROOF_QUALITY font, was grey or black and white).
#[test]
fn draft_and_proof_quality_are_cleartype_as_on_windows() {
    if !selawik() {
        return;
    }
    let db = fonts::db();
    let state = State::default();
    let mut lines = 0;
    for line in include_str!("testdata/proof2994-windows.txt").lines().filter(|l| l.starts_with('"')) {
        let (face, rest) = line[1..].split_once('"').unwrap();
        let words: Vec<&str> = rest.split_whitespace().collect();
        let number = |at: usize| words[at].parse::<i32>().unwrap();
        let (height, quality, colored) = (number(1), number(3) as u8, number(7));
        // (CLEARTYPE_NATURAL_QUALITY's pixels are not drawn so here.)
        if quality == 6 {
            continue;
        }
        let mut lf = logfont(400, height, quality);
        lf.face = face.as_bytes().to_vec();
        assert_eq!(Font::realize_in(db, &state, &lf).unwrap().subpixel, colored > 0, "{line}");
        lines += 1;
    }
    assert_eq!(lines, 54);
}

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn colorref(rgb: u32) -> u32 {
    (rgb >> 16 & 0xFF) | (rgb & 0xFF00) | (rgb & 0xFF) << 16
}

/// "Firefox Browser 80%" in Selawik 400 at -15 and 600 at -13, lfQuality
/// 5, TextOutW at (4, 4) over a fill in seven pairs of colours (smooth1756's
/// lines): drawn through GDI, Windows' pixels at most of the ink's box.
#[test]
fn cleartype_text_is_drawn_as_windows_draws_it() {
    if !selawik() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(&ctx, &mut memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[screen, 160, 24]);
    gdi(&ctx, &mut memory, "SelectObject", &[hdc, bitmap]);
    gdi(&ctx, &mut memory, "SetBkMode", &[hdc, 1]);
    let text: Vec<u8> = "Firefox Browser 80%".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes(0x600, &text);
    let (mut same, mut all) = (0, 0);
    let lines: Vec<Vec<&str>> = WINDOWS.lines().filter(|l| l.starts_with("s ")).map(|l| l.split(' ').collect()).collect();
    assert_eq!(lines.len(), 14);
    for p in lines {
        let (weight, height, fg, bg) = (p[1].parse::<i32>().unwrap(), p[2].parse::<i32>().unwrap(), hex(p[3]), hex(p[4]));
        let (x0, y0) = (p[5].parse::<i32>().unwrap(), p[6].parse::<i32>().unwrap());
        let mut lf = vec![0u8; 60];
        lf[..4].copy_from_slice(&height.to_le_bytes());
        lf[16..20].copy_from_slice(&weight.to_le_bytes());
        lf[23] = 1;
        lf[26] = 5;
        lf[28..35].copy_from_slice(b"Selawik");
        let _ = memory.write_bytes(0x200, &lf);
        let font = gdi(&ctx, &mut memory, "CreateFontIndirectA", &[0x200]);
        gdi(&ctx, &mut memory, "SelectObject", &[hdc, font]);
        let brush = gdi(&ctx, &mut memory, "CreateSolidBrush", &[colorref(bg)]);
        gdi(&ctx, &mut memory, "SelectObject", &[hdc, brush]);
        gdi(&ctx, &mut memory, "PatBlt", &[hdc, 0, 0, 160, 24, 0x00F0_0021]);
        gdi(&ctx, &mut memory, "SetTextColor", &[hdc, colorref(fg)]);
        assert_eq!(gdi(&ctx, &mut memory, "TextOutW", &[hdc, 4, 4, 0x600, 19]), 1);
        for (y, row) in pixels(p[7]).iter().enumerate() {
            for (x, &windows) in row.iter().enumerate() {
                let ours = colorref(gdi(&ctx, &mut memory, "GetPixel", &[hdc, (x0 + x as i32) as u32, (y0 + y as i32) as u32]));
                all += 1;
                same += usize::from(near(ours, windows));
            }
        }
    }
    // (About 86 in a hundred: 19570 of 22718 drawn by hand.)
    assert!(same * 100 >= all * 85 && all > 20000, "{same} of {all}");
}
