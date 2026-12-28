//! GDI with a CFF face against Windows: the sample font of
//! `fonts::cff::build` added with AddFontMemResourceEx, and each line of
//! `testdata/cff2443-windows.txt` (scripts/windows-oracle/cff2443.c, run
//! 52295464975) asked of OTW's GDI the way the probe asked Windows'.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::{dc_with_font, gdi};
use super::*;
use crate::win32::fonts::cff::build;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/cff2443-windows.txt");

/// The numbers of the kept lines that start with `kind` and `height`.
fn lines(kind: &str, height: i32) -> Vec<Vec<i64>> {
    WINDOWS
        .lines()
        .filter_map(|l| l.strip_prefix(kind)?.strip_prefix(' ')?.strip_prefix(&height.to_string())?.strip_prefix(' '))
        .map(|rest| rest.split(' ').map(|v| v.parse::<f64>().map(|f| f as i64).or_else(|_| i64::from_str_radix(v, 16)).expect("a number")).collect())
        .collect()
}

/// A process that added the sample font from memory, and a DC with it
/// selected at `height`.
fn sample_dc(height: i32) -> (ApiContext, Sparse, u32) {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let font = build::sample();
    let _ = memory.write_bytes(0x10000, &font);
    assert_ne!(gdi(&ctx, &mut memory, "AddFontMemResourceEx", &[0x10000, font.len() as u32, 0, 0x100]), 0);
    assert_eq!(memory.read_u32(0x100), Some(1), "mem 1 1: one font added");
    let hdc = dc_with_font(&ctx, &mut memory, height, build::SAMPLE_FAMILY);
    assert!(dc_font(&ctx, hdc).unwrap().0.data.is_cff());
    (ctx, memory, hdc)
}

fn i32_at(b: &[u8], at: usize) -> i64 {
    i64::from(i32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]))
}

const MAT2: [u8; 16] = [0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0];

/// GetGlyphOutlineW by glyph index: what it returns, GLYPHMETRICS' six
/// numbers and the buffer.
fn outline(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, glyph: u32, format: u32) -> (i64, Vec<i64>, Vec<u8>) {
    let _ = memory.write_bytes(0x300, &MAT2);
    let _ = memory.write_bytes(0x400, &[0; 20]);
    let size = gdi(ctx, memory, "GetGlyphOutlineW", &[hdc, glyph, format | GGO_GLYPH_INDEX, 0x400, 0x8000, if format & 0xFF == 0 { 0 } else { 0x20000 }, 0x300]);
    let gm = memory.read_bytes(0x400, 20).unwrap();
    let short = |at: usize| i64::from(i16::from_le_bytes([gm[at], gm[at + 1]]));
    let numbers = vec![i32_at(&gm, 0), i32_at(&gm, 4), i32_at(&gm, 8), i32_at(&gm, 12), short(16), short(18)];
    let bytes = if size == GDI_ERROR || size == 0 { Vec::new() } else { memory.read_bytes(0x20000, size as usize).unwrap() };
    (i64::from(size as i32), numbers, bytes)
}

#[test]
fn text_metrics_are_windows() {
    for height in [-1000, -16] {
        let (ctx, mut memory, hdc) = sample_dc(height);
        assert_eq!(gdi(&ctx, &mut memory, "GetTextMetricsW", &[hdc, 0x800]), 1);
        let tm = memory.read_bytes(0x800, 60).unwrap();
        let mut ours: Vec<i64> = (0..11).map(|i| i32_at(&tm, i * 4)).collect();
        ours.extend((0..4).map(|i| i64::from(u16::from_le_bytes([tm[44 + i * 2], tm[45 + i * 2]]))));
        ours.extend(tm[52..57].iter().map(|&b| i64::from(b)));
        let mut windows = lines("tm", height).remove(0);
        // tmDigitizedAspectX and Y: 1001 on Windows for this font, 96 here.
        assert_eq!(windows[9..11], [1001, 1001]);
        windows[9..11].copy_from_slice(&[96, 96]);
        assert_eq!(ours, windows, "TEXTMETRICW at {height}");
        // TMPF_DEVICE | TMPF_VECTOR | variable pitch, FF_MODERN: no TMPF_TRUETYPE.
        assert_eq!(tm[55], 0x3B);
    }
}

#[test]
fn outline_text_metrics_are_windows() {
    for height in [-1000, -16] {
        let (ctx, _memory, hdc) = sample_dc(height);
        // (The probe is a 64-bit program.)
        let otm = dc_font(&ctx, hdc).unwrap().0.outline_text_metrics(true, true);
        let mut ours = vec![otm.len() as i64, i32_at(&otm, 0)];
        ours.extend(otm[65..75].iter().map(|&b| i64::from(b)));
        ours.extend((0..31).map(|i| i32_at(&otm, 76 + i * 4)));
        // The four strings, as their lengths: the family, the face (its
        // PostScript name), the style and the full (unique) name.
        for k in 0..4 {
            let at = i32_at(&otm, 200 + k * 8) as usize;
            ours.push(otm[at..].chunks_exact(2).take_while(|c| c != &[0, 0]).count() as i64);
        }
        assert_eq!(ours, lines("otm", height).remove(0), "OUTLINETEXTMETRICW at {height}");
    }
}

#[test]
fn font_data_is_the_file_and_its_cff_table() {
    let (ctx, mut memory, hdc) = sample_dc(-16);
    for line in WINDOWS.lines().filter_map(|l| l.strip_prefix("data -16 ")) {
        let words: Vec<&str> = line.split(' ').collect();
        let (table, size, sum) = (u32::from_str_radix(words[0], 16).unwrap(), words[1].parse::<i64>().unwrap(), words[2].parse::<i64>().unwrap());
        assert_eq!(i64::from(gdi(&ctx, &mut memory, "GetFontData", &[hdc, table, 0, 0, 0]) as i32), size, "table {table:08x}");
        if size > 0 {
            assert_eq!(i64::from(gdi(&ctx, &mut memory, "GetFontData", &[hdc, table, 0, 0x20000, size as u32])), size);
            let bytes = memory.read_bytes(0x20000, size as usize).unwrap();
            assert_eq!(bytes.iter().map(|&b| i64::from(b)).sum::<i64>(), sum, "table {table:08x}");
        }
    }
    // FLI_GLYPHS alone, and no kerning pairs.
    assert!(WINDOWS.contains("\ninfo -16 00040000 44 0\n"));
    assert_eq!(gdi(&ctx, &mut memory, "GetFontLanguageInfo", &[hdc]), 0x0004_0000);
    assert_eq!(gdi(&ctx, &mut memory, "GetKerningPairsW", &[hdc, 0, 0]), 0);
}

#[test]
fn glyphs_widths_and_extents_are_windows() {
    for height in [-1000, -16] {
        let (ctx, mut memory, hdc) = sample_dc(height);
        for line in lines("char", height) {
            let code = line[0] as u16;
            let _ = memory.write_bytes(0x500, &code.to_le_bytes());
            assert_eq!(gdi(&ctx, &mut memory, "GetGlyphIndicesW", &[hdc, 0x500, 1, 0x520, 1]), 1);
            let glyph = memory.read_bytes(0x520, 2).unwrap();
            assert_eq!(i64::from(u16::from_le_bytes([glyph[0], glyph[1]])), line[1], "the glyph of {code} at {height}");
            if line[1] == 0xFFFF {
                // (A character the font lacks is measured in a linked
                // font here; Windows' own numbers for it are not kept to.)
                continue;
            }
            assert_eq!(gdi(&ctx, &mut memory, "GetCharWidth32W", &[hdc, code.into(), code.into(), 0x540]), 1);
            assert_eq!(gdi(&ctx, &mut memory, "GetCharABCWidthsW", &[hdc, code.into(), code.into(), 0x560]), 1);
            assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[hdc, 0x500, 1, 0x580]), 1);
            let (width, abc, extent) = (memory.read_bytes(0x540, 4).unwrap(), memory.read_bytes(0x560, 12).unwrap(), memory.read_bytes(0x580, 8).unwrap());
            let ours = [i32_at(&width, 0), i32_at(&abc, 0), i32_at(&abc, 4), i32_at(&abc, 8), i32_at(&extent, 0), i32_at(&extent, 4)];
            assert_eq!(ours, [line[2], line[3], line[4], line[5], line[9], line[10]], "{code} at {height}: width, A, B, C, extent");
        }
    }
}

#[test]
fn glyph_boxes_and_bitmaps_are_windows() {
    let (ctx, mut memory, hdc) = sample_dc(-16);
    // Windows' rows after each GGO_BITMAP line.
    let mut rows_of: Vec<Vec<&str>> = vec![Vec::new(); 8];
    let mut glyph = 0;
    for line in WINDOWS.lines() {
        if let Some(rest) = line.strip_prefix("ggo -16 ") {
            glyph = rest.split(' ').next().unwrap().parse::<usize>().unwrap();
        } else if let Some(row) = line.strip_prefix("row ") {
            rows_of[glyph].push(row);
        }
    }
    for line in lines("ggo", -16).into_iter().filter(|l| l[1] <= 1) {
        let (glyph, format) = (line[0] as u32, line[1] as u32);
        let (size, gm, bytes) = outline(&ctx, &mut memory, hdc, glyph, format);
        if glyph == 0 {
            // Not Windows': the missing glyph's right stem, 0.8 of a
            // pixel wide between pixel centres, is the pixel on its left
            // here and on its right there (5 wide).
            assert_eq!((gm, &line[3..9]), (vec![4, 11, 2, 11, 8, 0], &[5, 11, 2, 11, 8, 0][..]));
            continue;
        }
        // GGO_METRICS says the black-and-white bitmap's box.
        assert_eq!(gm, line[3..9], "GLYPHMETRICS of glyph {glyph}, format {format}");
        if format != GGO_BITMAP {
            continue;
        }
        assert_eq!(size, line[2], "the bitmap's size of glyph {glyph}");
        let rows: Vec<String> = bytes.chunks(4).map(|row| row.iter().map(|b| format!("{b:02x}")).collect()).collect();
        // Not Windows' pixels: C's (its flexes) and Á's accent, which
        // Windows moves by whole pixels (one pixel of it, where two are
        // inside the outline); their boxes are.
        assert_eq!(rows == rows_of[glyph as usize], ![3, 5].contains(&glyph), "the pixels of glyph {glyph}: {rows:?}");
    }
}

#[test]
fn native_and_bezier_outlines_are_windows() {
    // Each kept outline: a `ggo` line of format 258 or 259 and the
    // `poly` and `curve` lines after it, put back into the bytes Windows
    // wrote.
    let mut blocks: Vec<(Vec<i64>, Vec<u8>)> = Vec::new();
    for line in WINDOWS.lines() {
        let numbers: Vec<i64> = line.split(' ').skip(1).filter_map(|v| v.parse().ok()).collect();
        let kind = line.split(' ').next();
        if kind == Some("ggo") && numbers[2] >= 258 {
            blocks.push((numbers, Vec::new()));
            continue;
        }
        let Some((_, bytes)) = blocks.last_mut() else { continue };
        match kind {
            Some("poly") => bytes.extend(numbers.iter().flat_map(|&v| (v as i32).to_le_bytes())),
            Some("curve") => {
                bytes.extend(numbers[..2].iter().flat_map(|&v| (v as u16).to_le_bytes()));
                bytes.extend(numbers[2..].iter().flat_map(|&v| (v as i32).to_le_bytes()));
            }
            _ => {}
        }
    }
    assert_eq!(blocks.len(), 9);
    for (line, windows) in blocks {
        let (height, glyph, format) = (line[0] as i32, line[1] as u32, line[2] as u32);
        let (ctx, mut memory, hdc) = sample_dc(height);
        let (size, gm, bytes) = outline(&ctx, &mut memory, hdc, glyph, format);
        assert_eq!(gm, line[4..10], "GLYPHMETRICS of glyph {glyph} at {height}, format {format}: the cell, not the glyph's box");
        assert_eq!(size, line[3], "glyph {glyph} at {height}, format {format}");
        // (A cubic cut in three: Windows' own arithmetic is up to two
        // 65536ths off the exact thirds.)
        let far = bytes.iter().zip(&windows).enumerate().filter(|(_, (a, b))| a != b).any(|(i, _)| {
            let at = i / 4 * 4;
            (i32_at(&bytes, at) - i32_at(&windows, at)).abs() > 2
        });
        assert!(!far, "glyph {glyph} at {height}, format {format}: {bytes:?} for {windows:?}");
        // Hinted or not, the same here.
        assert_eq!(outline(&ctx, &mut memory, hdc, glyph, format & 0xFF).2, bytes);
        // With no buffer: the size.
        let _ = memory.write_bytes(0x300, &MAT2);
        assert_eq!(i64::from(gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, glyph, format | GGO_GLYPH_INDEX, 0x400, 0, 0, 0x300])), size);
    }
}

#[test]
fn a_cubic_is_cut_into_as_many_quadratics_as_windows_cuts_it() {
    use super::cff::quadratics_of;
    assert_eq!([0.0, 0.8, 1.07, 1.76, 5.0, 50.0, 67.1, 110.0].map(quadratics_of), [1, 1, 1, 2, 2, 2, 2, 3]);
    assert!(quadratics_of(100_000.0) > 3 && quadratics_of(f64::MAX) <= 32);
}

#[test]
fn text_is_drawn_and_figures_keep_the_fonts_cubics() {
    // TextOutW in black on the DC's white bitmap: ink where the A is.
    let (ctx, mut memory, hdc) = sample_dc(-16);
    gdi(&ctx, &mut memory, "PatBlt", &[hdc, 0, 0, 64, 48, 0x00FF_0062]);
    let _ = memory.write_bytes(0x500, &[0x41, 0]);
    assert_eq!(gdi(&ctx, &mut memory, "TextOutW", &[hdc, 20, 20, 0x500, 1]), 1);
    let mut ink: Vec<(u32, u32)> = Vec::new();
    for (x, y) in (0..48).flat_map(|y| (0..64).map(move |x| (x, y))) {
        if gdi(&ctx, &mut memory, "GetPixel", &[hdc, x, y]) & 0xFF < 0x80 {
            ink.push((x, y));
        }
    }
    assert!(!ink.is_empty(), "the glyph is drawn");
    let (left, right) = (ink.iter().map(|p| p.0).min().unwrap(), ink.iter().map(|p| p.0).max().unwrap());
    let (top, bottom) = (ink.iter().map(|p| p.1).min().unwrap(), ink.iter().map(|p| p.1).max().unwrap());
    // (Windows, without smoothing: 20,22 to 29,32, 31 pixels.)
    assert!(left >= 20 && right <= 30 && top >= 21 && bottom <= 33, "{left},{top} to {right},{bottom}");
    // The figures DirectWrite hands on: the charstring's own curves.
    let font = dc_font(&ctx, hdc).unwrap().0;
    let figures = glyph_figures(&font.data, 2, &[], |x, y| (x, -y));
    assert_eq!(figures.len(), 1);
    assert_eq!(figures[0].start, (50.0, 0.0));
    assert_eq!(figures[0].segments[0], Segment::Bezier((150.0, 0.0), (250.0, -50.0), (300.0, -150.0)));
    assert_eq!(figures[0].segments.len(), 9);
}
