//! The smallest TrueType fonts: an em that comes to less than a pixel and
//! a half on the device (#1282), and the em of a cell outside a VDMX
//! table (`cell_em`).
//!
//! Measured on Windows: scripts/windows-oracle/hfont1254.c round 1282
//! (DejaVu Sans, DejaVu Serif, Liberation Sans, Carlito and Selawik in
//! MM_TEXT at heights of 1 to 5, where a logical unit is a tenth and a
//! hundredth of a pixel, MM_HIMETRIC, MM_TWIPS and MM_HIENGLISH, with and
//! without widths; kept as `gdi/testdata/hfont1282-windows.txt`, replayed
//! by `gdi/truetype_small_tests.rs`), and hfont1228.c's and hfont1254.c's
//! explicit heights in those metric modes.
//!
//! - An em (lfHeight negative) or the em a cell makes (positive, at the
//!   cell's 16.16 scale) under 1.5 device pixels is the 2 pixel em, as
//!   if asked for: its cell, internal leading, average and greatest width
//!   and advances are the 2 pixel em's (DejaVu Sans of -16 in MM_HIMETRIC,
//!   0.6 pixels: 53 53 0 0 0 27 149, "Hello, World" 370 long; in MM_TEXT
//!   lfHeight -1, 1 and -2 are the same font). From 1.5 on the em is the
//!   one asked for (MM_HIENGLISH's -16, 1.54 pixels: 10 10 0 -6, a pixel
//!   high, its glyphs at the 2 pixel em).
//! - A width given grows with the em: its 16.16 scale times the 2 pixel
//!   em's over the one asked for, rounded (DejaVu Sans of -16 and 5 in
//!   MM_TWIPS: the em of 34/32 pixels to 64/32, the width's 21 to 40,
//!   average width 10 twips, greatest 53) — where the em asked for has an
//!   average width of half a pixel or more; under it the width is left out
//!   (MM_HIMETRIC's -16 with any width is the 2 pixel em, square).
//! - The internal leading is the cell over the em asked for as its 16.16
//!   scale keeps it (lfHeight -152 where a logical unit is a hundredth of
//!   a pixel: 100 high, the em of 49/32 pixels 153 units, -53).
//! - A width whose 16.16 scale (grown with the em) is 16 or less, about a
//!   quarter of a pixel, makes a cell of its own, a little higher than
//!   the font's (`Font::thin_cell`; round 1440, kept as
//!   `gdi/testdata/hfont1440-windows.txt`, #1440); its widths are the
//!   width's as any other's (most advances 0).
//! - Not like Windows yet: measures scaled back that come to a half
//!   exactly where a logical unit is a tenth of a pixel, which Windows
//!   rounds down (#1487; at two thirds they follow `gdi::mapping::Back`,
//!   #1441).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::Font;

/// The least em Windows makes a TrueType font at, in device pixels.
const LEAST_EM: f64 = 2.0;

/// The greatest 16.16 scale of a LOGFONT width (`Font::width_metric`, as
/// grown with the em) that makes a cell of its own (`Font::thin_cell`,
/// #1440): 16/65536 of a device pixel per font unit, a width of about a
/// quarter of a pixel (DejaVu Sans' average of 1038 units: 0.26 pixels
/// are 16.4, 0.27 are 17.05; at ems of 1.6 to 30 pixels alike).
const THIN_WIDTH: i32 = 16;

/// What `Font::at_least_two_pixels` did to the em.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Grown {
    /// Left it as asked.
    No,
    /// Made it the 2 pixel em, from and to these 16.16 scales: a width
    /// given grows as much.
    By(i32, i32),
    /// Made it the 2 pixel em where the em asked for has an average
    /// width under half a pixel: a width given is left out.
    Square,
}

impl Font {
    /// Makes a font whose em is under 1.5 device pixels the 2 pixel em,
    /// where no VDMX record sized it. `cell`: the LOGFONT height on the
    /// device, unrounded (an em negative, a cell positive).
    ///
    /// Where a width given is left out, measured: DejaVu Sans keeps it at
    /// the em of a pixel and leaves it out at 0.95 (an average width of
    /// 1038 units in 2048: 0.507 and 0.481 pixels), Liberation Sans (1187)
    /// keeps it at 0.9 (0.522) and leaves it out at 0.85 (0.493), its
    /// bold (1248) at 0.85 and 0.8 (0.518, 0.488), DejaVu Serif, Carlito
    /// and Selawik alike, cells too: kept where the average width at the
    /// em asked for is half a pixel or more (a whole pixel, rounded).
    pub(super) fn at_least_two_pixels(&mut self, cell: f64) -> Grown {
        if self.vdmx.is_some() {
            return Grown::No;
        }
        let upem = f64::from(self.upem().max(1.0));
        let (ascent, descent) = self.win_metrics();
        let asked = if cell > 0.0 { cell * upem / f64::from(ascent + descent).max(1.0) } else { -cell };
        // (1.5 pixels to a millionth: a hundredth of a pixel 150 times.)
        if asked >= 1.5 - 1e-6 {
            return Grown::No;
        }
        let before = self.metric;
        self.ppem = LEAST_EM as f32;
        self.metric = (LEAST_EM * 65536.0 / upem + 0.5) as i32;
        self.fitted_em = None;
        let average = f64::from(self.average_units()) * asked / upem;
        if average < 0.5 {
            Grown::Square
        } else {
            Grown::By(before, self.metric)
        }
    }

    /// Stretches the font to a LOGFONT width of `width` device pixels
    /// along the page, unrounded (0: none), its 16.16 scale grown as the
    /// em was. Whether there is a width to stretch to.
    pub(super) fn set_width(&mut self, width: f64, grown: Grown) -> bool {
        if width == 0.0 || grown == Grown::Square {
            return false;
        }
        let units = f64::from(self.average_units());
        if units <= 0.0 {
            return true;
        }
        let mut metric = (width * 65536.0 / units + 0.5) as i32;
        let mut width = width;
        if let Grown::By(before, after) = grown {
            let (before, after) = (i64::from(before.max(1)), i64::from(after));
            metric = ((i64::from(metric) * after * 2 + before) / (before * 2)) as i32;
            width = f64::from(metric) * units / 65536.0;
        }
        if metric <= THIN_WIDTH && self.vdmx.is_none() {
            let asked = if let Grown::By(before, _) = grown { before } else { self.metric };
            self.vdmx = Some(self.thin_cell(asked));
            self.thin = true;
        }
        self.width_metric = metric;
        self.x_scale = width as f32 / (units as f32 * self.ppem / self.upem());
        true
    }

    /// The cell of a width of `THIN_WIDTH` or less, in device pixels: the
    /// Windows ascent and descent at the 16.16 scale of the em asked for
    /// (`metric`, before it grew to the 2 pixel em) in 64ths of a pixel,
    /// cut down, each with a 64th of that em more (cut down too), rounded
    /// up. Measured (hfont1254.c round 1440): DejaVu Sans of -30 pixels
    /// 29 and 8 where its own cell is 28 and 7 (1901 and 483 units of
    /// 2048: 27.85 and 7.07), Carlito 30 and 9 (1950 and 550: 28.56 and
    /// 8.06), Selawik 33 and 8 (2210 and 514: 32.37, 7.53); the em of a
    /// pixel 1 and 1, of 1.6 2 and 1; DejaVu Sans' em of 1.0625 pixels in
    /// MM_TWIPS 1 and 1 (0.986: 63 64ths and one more).
    fn thin_cell(&self, metric: i32) -> (i32, i32) {
        let (ascent, descent) = self.win_metrics();
        let metric = i64::from(metric.max(0));
        let margin = (i64::from(self.upem() as i32) * metric) >> 16;
        let side = |units: f32| ((((i64::from(units as i32) * metric) >> 10) + margin + 63) >> 6) as i32;
        (side(ascent), side(descent))
    }
}

/// The em of a cell `height` pixels high that a font with a VDMX table
/// has no record for (lower than the first record's cell or higher than
/// the last's), for a font of `upem` units per em and a design cell of
/// `cell` units: the height's em at the cell's scale, rounded, or the one
/// below it when that em's own cell, rounded (a half up), is higher than
/// the height. Measured on Segoe UI (scripts/windows-oracle/segoe1083.c,
/// #1181), a cell of 2724 units in an em of 2048: a cell of 6 is the 4
/// pixel em (4.51 scaled; 5 pixels per em are 6.65 of cell) and one of
/// 340 the 255 pixel em (255.62 scaled; 256 are 340.5), where 344 is the
/// 259 pixel one (258.63; 344.49). A font without the table keeps the
/// rounded em (fontadv.c: Liberation Sans' cell of 14 is its 13 pixel em,
/// 12.53 scaled, whose cell is 14.52).
pub(super) fn cell_em(height: i32, upem: i64, cell: i64) -> i32 {
    let (upem, cell) = (upem.max(1), cell.max(1));
    let scale = (height as i64 * 65536 + cell / 2) / cell;
    let mut em = (upem * scale + 0x8000) >> 16;
    while em > 1 && (cell * em * 2 + upem) / (upem * 2) > height as i64 {
        em -= 1;
    }
    em.clamp(1, 16384) as i32
}
