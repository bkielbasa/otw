//! ClearType: text drawn by its subpixels (#1766).
//!
//! Measured on Windows Server 2025 and 2022 (scripts/windows-oracle/fontink.c
//! rounds `smooth1756`, runs 51390973833 and 51391913716, and
//! `cleartype1766`, run 51411068667; ClearType on, SPI_GETFONTSMOOTHINGTYPE
//! 2, contrast 1200, orientation 1: red, green, blue from the left), with
//! Selawik, whose outline no program fits, so that what Windows covers is
//! the design outline at the size:
//!
//! - DEFAULT_QUALITY draws as CLEARTYPE_QUALITY, pixel for pixel;
//! - across, the outline is sampled six times a pixel (at the centres of
//!   sixths), and a subpixel takes the share of the six samples of the
//!   pixel's width centred on it that are inside: Selawik's 'l' at -16
//!   (83..165 64ths) is 2 4 6 | 5 3 1 sixths in its two pixels, 'I' (a
//!   stem centred on a subpixel) 1 3 5 | 6 5 3 | 1, both stems of 'H' alike
//!   (one sampling, not the stems' exact areas);
//! - up the page smoothed too: a subpixel's share is its samples across
//!   times the part of the row inside (`ROWS` samples up a row), rounded
//!   to sixths (the top bar of 'F' over two rows four sixths in each);
//! - a face made bold: each subpixel also given the one a pixel left of
//!   it, as standard smoothing does it (`bolder`);
//! - each channel blends on its own with gamma 1.2 (`cleartype_blend`):
//!   white on black a third is 102, two thirds 182; black on white 182
//!   and 102; every channel of the seven pairs of colours of smooth1756
//!   within 1 of it given the share black on white shows (a blend by a
//!   table towards lighter and darker colours, as standard smoothing's,
//!   fits only 75 to 91 in a hundred of the coloured pairs');
//! - into a 32-bit DIB with an alpha (0, 0x80 or 0xFF) the same colours,
//!   the pixels drawn left with alpha 0, as standard smoothing leaves
//!   them: GDI does not fall back to grey there.
//!
//! The glyph is the same outline standard smoothing draws (OTW's fit of
//! Selawik where it stands in for Segoe UI, `autofit`, to thirds of a
//! pixel), its widths and box untouched.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::ttscan::{self, Levels};

/// Samples across a pixel.
pub const ACROSS: i32 = 6;

/// Samples up a row (`subpixel_tests.rs`: with one, 11977 of 12700 of
/// Windows' glyph pixels and 16690 of 22718 of its lines'; with 16,
/// 12187 and 19570; with 8, 12190 and 19346).
pub const ROWS: i32 = 16;

/// How a subpixel's samples round to sixths (tenths added: to the
/// nearest; 6 tenths fits fewer).
pub const BIAS: i32 = 5;

/// The subpixel levels of an outline whose x is in 64ths of a sixth of a
/// pixel (a sample column) and y in 64ths of a pixel, y up: `Levels` of
/// subpixel columns (three a pixel, from `left`, a multiple of three), each
/// the samples of the pixel's width centred on it that are inside, of
/// `ACROSS * rows`.
pub fn levels(contours: &[Vec<(i32, i32, bool)>], rule: Option<u8>, rows: i32) -> Option<Levels> {
    levels_rounded(contours, rule, rows, BIAS)
}

/// `levels` with each subpixel's samples (`ACROSS` across, `rows` up)
/// made sixths as `floor(count / rows + bias / 10)`.
pub(crate) fn levels_rounded(contours: &[Vec<(i32, i32, bool)>], rule: Option<u8>, rows: i32, bias: i32) -> Option<Levels> {
    let rows = rows.clamp(1, 32);
    let taller: Vec<Vec<(i32, i32, bool)>> = contours.iter().map(|c| c.iter().map(|&(x, y, on)| (x, y * rows, on)).collect()).collect();
    let fine = ttscan::scan(&taller, rule)?;
    // Sample columns k and subpixel columns j: j holds 2j and 2j + 1, and
    // takes 2j - 2 ..= 2j + 3.
    let first = (fine.left - 3).div_euclid(6) * 3;
    let last = (fine.left + fine.width as i32 + 2).div_euclid(2);
    let (bottom, top) = ((fine.top - fine.height as i32).div_euclid(rows), (fine.top + rows - 1).div_euclid(rows));
    let (width, height) = ((last - first + 1).max(0) as usize, (top - bottom) as usize);
    let mut counts = vec![0i32; width * height];
    for (x, y) in fine.pixels() {
        // (`pixels` counts rows down from the baseline.)
        let row = (y.div_euclid(rows) + top) as usize;
        // Every subpixel whose window holds sample x: 2j - 2 <= x <= 2j + 3.
        for j in (x - 2).div_euclid(2)..=(x + 2).div_euclid(2) {
            if (2 * j - 2..=2 * j + 3).contains(&x) && j >= first && j <= last {
                counts[row * width + (j - first) as usize] += 1;
            }
        }
    }
    let levels = counts.into_iter().map(|c| ((c * 10 + bias * rows) / (10 * rows)).clamp(0, ACROSS) as u8).collect();
    Some(Levels { left: first, top, width, height, full: ACROSS as u8, levels })
}

/// A face made bold: a pixel (three subpixels) wider, each subpixel also
/// what the one a pixel left of it has, as standard smoothing does it.
pub fn bolder(levels: &Levels) -> Levels {
    let width = levels.width + 3;
    let mut out = vec![0u8; width * levels.height];
    for row in 0..levels.height {
        for column in 0..width {
            let at = |c: usize| if c < levels.width { levels.levels[row * levels.width + c] } else { 0 };
            let before = if column >= 3 { at(column - 3) } else { 0 };
            out[row * width + column] = (at(column) + before).min(levels.full);
        }
    }
    Levels { left: levels.left, top: levels.top, width, height: levels.height, full: levels.full, levels: out }
}

/// One channel of a subpixel of share `level` of `full` in the text colour
/// `text` over `back`: blended with gamma 1.2 (SPI_GETFONTSMOOTHINGCONTRAST
/// 1200), `((back/255)^1.2 (1 - s) + (text/255)^1.2 s)^(1/1.2)`. Black on
/// white a third is 182, white on black 102.
pub fn cleartype_blend(text: u8, back: u8, level: u8, full: u8) -> u8 {
    if full == 0 || level == 0 {
        return back;
    }
    let share = f64::from(level.min(full)) / f64::from(full);
    let linear = |v: u8| (f64::from(v) / 255.0).powf(1.2);
    let mixed = linear(back) * (1.0 - share) + linear(text) * share;
    (mixed.powf(1.0 / 1.2) * 255.0 + 0.5) as u8
}

#[cfg(test)]
#[path = "subpixel_tests.rs"]
mod tests;
