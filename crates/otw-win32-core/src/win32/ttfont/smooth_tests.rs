//! Smoothed text on light and dark backgrounds, against Windows (#1756):
//! `testdata/smooth1756-windows.txt`, scripts/windows-oracle/fontink.c's
//! `smooth1756` round (Windows Server 2025, run 51391913716; Server 2022
//! the same): "Firefox Browser 80%" in Selawik 400 at -15 and 600 at -13,
//! lfQuality 4, drawn by TextOutW at (4, 4) over a fill in five pairs of
//! text and background colours, each pixel of the ink's box as RRGGBB.
//!
//! Windows blends each channel on its own, towards a darker text colour
//! by `smoothed_alpha`'s table and towards a lighter one by the lighter
//! table of `text_alpha`: white text on black is as heavy as black on
//! white. A linear blend by the dark table drew light text on a dark
//! background thin and uneven (half a pixel covered: 66 of 255 where
//! Windows has 189).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::{kernel::pe::ImportName, win32::nt6::testing::Sparse};

const WINDOWS: &str = include_str!("testdata/smooth1756-windows.txt");
const TEXT: &str = "Firefox Browser 80%";
const WIDTH: i32 = 160;
const HEIGHT: i32 = 24;

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

/// One kept line: weight, height, text and background colours (RRGGBB),
/// and its rows of pixels from (x0, y0).
struct Line {
    weight: i32,
    height: i32,
    text: u32,
    back: u32,
    x0: i32,
    y0: i32,
    rows: Vec<Vec<u32>>,
}

fn lines() -> Vec<Line> {
    WINDOWS
        .lines()
        .filter(|l| l.starts_with("s "))
        .map(|l| {
            let p: Vec<&str> = l.split(' ').collect();
            let hex = |s: &str| u32::from_str_radix(s, 16).unwrap();
            let rows = p[7].split('/').map(|r| (0..r.len()).step_by(6).map(|i| hex(&r[i..i + 6])).collect()).collect();
            Line { weight: p[1].parse().unwrap(), height: p[2].parse().unwrap(), text: hex(p[3]), back: hex(p[4]), x0: p[5].parse().unwrap(), y0: p[6].parse().unwrap(), rows }
        })
        .collect()
}

/// RRGGBB to a COLORREF and back.
fn colorref(rgb: u32) -> u32 {
    (rgb >> 16 & 0xFF) | (rgb & 0xFF00) | (rgb & 0xFF) << 16
}

/// OTW's pixels (RRGGBB) of the line's text drawn as the probe drew it.
fn drawn(ctx: &ApiContext, memory: &mut Sparse, line: &Line) -> Vec<Vec<u32>> {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, WIDTH as u32, HEIGHT as u32]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&line.height.to_le_bytes());
    logfont[16..20].copy_from_slice(&line.weight.to_le_bytes());
    logfont[23] = 1; // DEFAULT_CHARSET
    logfont[26] = 4; // ANTIALIASED_QUALITY
    logfont[28..35].copy_from_slice(b"Selawik");
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    let brush = gdi(ctx, memory, "CreateSolidBrush", &[colorref(line.back)]);
    gdi(ctx, memory, "SelectObject", &[hdc, brush]);
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, WIDTH as u32, HEIGHT as u32, 0x00F0_0021]);
    gdi(ctx, memory, "SetBkMode", &[hdc, 1]);
    gdi(ctx, memory, "SetTextColor", &[hdc, colorref(line.text)]);
    let text: Vec<u8> = TEXT.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes(0x600, &text);
    assert_eq!(gdi(ctx, memory, "TextOutW", &[hdc, 4, 4, 0x600, TEXT.len() as u32]), 1);
    let rows = line.rows.len() as i32;
    let columns = line.rows[0].len() as i32;
    (line.y0..line.y0 + rows).map(|y| (line.x0..line.x0 + columns).map(|x| colorref(gdi(ctx, memory, "GetPixel", &[hdc, x as u32, y as u32]))).collect()).collect()
}

fn channels(rgb: u32) -> [i32; 3] {
    [(rgb >> 16 & 0xFF) as i32, (rgb >> 8 & 0xFF) as i32, (rgb & 0xFF) as i32]
}

/// Wherever OTW covers a pixel as Windows does (the same black-on-white
/// pixel), it has Windows' pixel in every other pair of colours too:
/// white on black, light grey on near black and the pairs where some
/// channels go lighter and others darker, each channel within 1.
#[test]
fn smoothed_text_is_blended_as_windows_on_light_and_dark_backgrounds() {
    if !fonts::db().faces.iter().any(|f| f.win_family == "Selawik") {
        eprintln!("skipping: Selawik is not in the fonts folder");
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let lines = lines();
    assert_eq!(lines.len(), 10);
    for (weight, height) in [(400, -15), (600, -13)] {
        let of = |text: u32, back: u32| lines.iter().find(|l| (l.weight, l.height, l.text, l.back) == (weight, height, text, back)).unwrap();
        let black = of(0x000000, 0xFFFFFF);
        let ours_black = drawn(&ctx, &mut memory, black);
        let (mut same, mut inked) = (0, 0);
        for other in lines.iter().filter(|l| (l.weight, l.height) == (weight, height) && l.back != 0xFFFFFF) {
            let ours = drawn(&ctx, &mut memory, other);
            for (y, row) in black.rows.iter().enumerate() {
                for (x, &windows_black) in row.iter().enumerate() {
                    if windows_black == 0xFFFFFF {
                        continue;
                    }
                    inked += 1;
                    if ours_black[y][x] != windows_black {
                        continue;
                    }
                    same += 1;
                    let (o, w) = (channels(ours[y][x]), channels(other.rows[y][x]));
                    assert!(o.iter().zip(&w).all(|(a, b)| (a - b).abs() <= 1), "Selawik {weight} {height}, {:06x} on {:06x}, ({x}, {y}): ours {:06x}, Windows {:06x}", other.text, other.back, ours[y][x], other.rows[y][x]);
                }
            }
        }
        // (OTW's Selawik covers most pixels as Windows' does; made bold,
        // fewer: Windows emboldens it otherwise, #1763. Enough pixels
        // compared either way.)
        let share = if weight == 400 { 8 } else { 1 };
        assert!(same * 10 >= inked * share && same >= 300, "Selawik {weight} {height}: {same} of {inked} pixels covered as on Windows");
    }
}

/// The two tables: towards a darker colour Windows' darkness of each
/// sixteenth, towards a lighter one about `(level/16)^(1/2.3)`; a
/// sixteenth stays the background either way; a share that is not a
/// sixteenth blends as it is.
#[test]
fn a_smoothed_level_lightens_as_windows_does() {
    let lighter: Vec<u8> = (0..=16).map(|level| text_alpha(smoothed_coverage(level, 16), true)).collect();
    assert_eq!(lighter, [0, 0, 104, 124, 140, 154, 167, 178, 189, 199, 208, 217, 225, 233, 240, 248, 255]);
    for level in 2..=16u8 {
        let about = 255.0 * (f64::from(level) / 16.0).powf(1.0 / 2.3);
        assert!((f64::from(lighter[usize::from(level)]) - about).abs() < 1.0, "{level}: {about}");
        assert_eq!(text_alpha(smoothed_coverage(level, 16), false), smoothed_alpha(level, 16));
    }
    assert_eq!((smoothed_coverage(8, 16), smoothed_coverage(1, 1), smoothed_coverage(3, 0)), (128, 255, 0));
    assert_eq!((text_alpha(100, true), text_alpha(100, false)), (100, 100));
}
