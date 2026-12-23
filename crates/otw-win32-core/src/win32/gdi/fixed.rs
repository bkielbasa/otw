//! Windows' fixed-pitch raster fonts, Terminal, Fixedsys and Courier
//! (#1455): each strike's cell, ascent, advance and default character
//! (#1514), and which of Terminal's strikes the mapper gives a height and
//! a width, stretched how many times (Courier's and Fixedsys' are
//! `strikes::pick`'s). The faces are `gfx::fixed_face`'s.
//!
//! Measured on Windows Server 2025 and 2022 (the same line for line):
//! scripts/windows-oracle/raster1290.c round fix1455 (run 51237736581,
//! `testdata/fix1455-windows.txt`: EnumFontFamiliesExW's strikes,
//! TEXTMETRIC at lfHeight -60 to 100 regular and bold, Terminal at widths
//! 1 to 40), round def1395 (run 51232253089, the default characters),
//! hfont1255.c's `pick` lines (`testdata/hfont1255-windows.txt`).
//!
//! Terminal has eleven strikes (10 sizes, its 12 by 8 in two files), four
//! of them in files of their own aspect (48 by 80, 48 by 160, 72 by 192,
//! 72 by 96) which no height alone gives, only a width. Its mapper's costs
//! are its own (Courier's and the proportional faces' are `strikes`'):
//! in tenths of a pixel, each pixel the cell is short of the height 10 and
//! 4 more over the times it is stretched, a cell over it 40, and 5 each
//! pixel and 30 over the times stretched; 10 each time it is stretched up
//! (2 to 5), its strike of 6 never; with no width the same times along
//! the page; asked bold, 12 more for a strike GDI has to embolden. This
//! gives all 161 of hfont1255's `pick` lines with no width and round
//! fix1455's, its bold lines but at 30 and -30, and 151 of its 160 lines
//! with a width (`fixed_tests.rs`). The costs were fitted to those lines
//! (a search over them, as `strikes`' were); Windows' own are not known.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::strikes::{Stretch, Strike};
use crate::win32::gfx::default_glyph::Ink;
use crate::win32::gfx::fixed_face::{Default, FixedStrike};

const fn ink(advance: i32, left: i32, top: i32, right: i32, bottom: i32) -> Ink {
    Ink { advance, left, top, right, bottom }
}

const fn fixed(cell: i32, ascent: i32, advance: i32, default: Default, lacks_high: bool) -> FixedStrike {
    FixedStrike { cell, ascent, advance, heavy: false, default, lacks_high }
}

/// Courier's strikes (cell 13, 16, 20 and 25; no internal leading): the
/// default character a filled box the cell wide (round def1395's ink box
/// of TextOutW of U+03B1), but '@' at 25.
const COURIER: [FixedStrike; 4] = [
    fixed(13, 11, 8, Default::Filled(ink(8, 3, 3, 6, 12)), true),
    fixed(16, 13, 9, Default::Filled(ink(9, 3, 3, 6, 13)), true),
    fixed(20, 16, 12, Default::Filled(ink(12, 4, 4, 9, 16)), true),
    fixed(25, 20, 15, Default::Byte(b'@'), false),
];

/// Fixedsys' one strike, 15 high and 8 wide.
const FIXEDSYS: FixedStrike = fixed(15, 12, 8, Default::Filled(ink(8, 1, 3, 7, 12)), true);

/// One of Terminal's strikes: its face, its digitized aspect (x, y) and
/// TEXTMETRICA's first, last, default and break characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalStrike {
    pub face: FixedStrike,
    pub aspect: (i32, i32),
    pub chars: [u8; 4],
}

/// The characters of Terminal's strikes: those of its 8 and 16 (0 255
/// 96 0), of its 12 by 8 (1 254 32 32) and of its 18 (0 255 31 31).
const GRAVE: [u8; 4] = [0, 255, 96, 0];
const BLANK: [u8; 4] = [1, 254, 32, 32];
const UNIT: [u8; 4] = [0, 255, 31, 31];

const fn terminal(cell: i32, ascent: i32, advance: i32, heavy: bool, aspect: (i32, i32), chars: [u8; 4], default: Default) -> TerminalStrike {
    TerminalStrike { face: FixedStrike { cell, ascent, advance, heavy, default, lacks_high: false }, aspect, chars }
}

/// Terminal's strikes in the order EnumFontFamiliesExW gives them (the
/// first of equal costs is taken). The default character drawn: the
/// grave accent's glyph where it is 96, blank where 32; where 31 (which
/// TextOutA draws blank) the ink box of TextOutW of a character it lacks
/// (U+03B1), filled: 0 3 5 8 by 5, 0 1 7 9 by 7, 1 4 9 12 at 18 (round
/// fix1455b, run 51239361712).
pub const TERMINAL: [TerminalStrike; 11] = [
    terminal(12, 10, 8, false, (96, 96), BLANK, Default::Byte(b' ')),
    terminal(6, 5, 4, false, (96, 96), GRAVE, Default::Byte(b'`')),
    terminal(12, 10, 5, false, (96, 96), UNIT, Default::Filled(ink(5, 0, 3, 5, 8))),
    terminal(8, 7, 6, true, (96, 96), GRAVE, Default::Byte(b'`')),
    terminal(12, 9, 7, false, (96, 96), UNIT, Default::Filled(ink(7, 0, 1, 7, 9))),
    terminal(18, 16, 10, false, (96, 96), UNIT, Default::Filled(ink(10, 1, 4, 9, 12))),
    terminal(16, 14, 12, false, (96, 96), GRAVE, Default::Byte(b'`')),
    terminal(8, 7, 16, false, (48, 160), BLANK, Default::Byte(b' ')),
    terminal(8, 7, 8, false, (48, 80), BLANK, Default::Byte(b' ')),
    terminal(12, 10, 16, false, (72, 192), BLANK, Default::Byte(b' ')),
    terminal(12, 10, 8, false, (72, 96), BLANK, Default::Byte(b' ')),
];

/// Whether the face is Terminal.
pub fn is_terminal(face: &str) -> bool {
    face.trim().eq_ignore_ascii_case("Terminal")
}

/// Whether the face is one of the fixed-pitch raster fonts here.
pub fn is_fixed(face: &str) -> bool {
    let face = face.trim();
    ["Terminal", "Fixedsys", "Courier"].iter().any(|f| f.eq_ignore_ascii_case(face))
}

/// The strike as `strikes` describes it (no internal leading, the
/// advance its average width).
fn strike_of(face: &FixedStrike) -> Strike {
    Strike { cell: face.cell, internal: 0, average: face.advance }
}

/// Terminal's strikes as `strikes::Strike`s.
pub fn terminal_strikes() -> [Strike; 11] {
    TERMINAL.map(|t| strike_of(&t.face))
}

/// The Terminal strike of a `Strike` (the first of the same size).
pub fn terminal_strike(strike: Strike) -> &'static TerminalStrike {
    TERMINAL.iter().find(|t| strike_of(&t.face) == strike).unwrap_or(&TERMINAL[0])
}

/// The fixed-pitch face of a strike of Courier, Fixedsys or Terminal;
/// None for another face or a strike not theirs.
pub fn face_of(face: &str, strike: Strike) -> Option<FixedStrike> {
    let face = face.trim();
    if is_terminal(face) {
        return TERMINAL.iter().find(|t| strike_of(&t.face) == strike).map(|t| t.face);
    }
    let strikes: &[FixedStrike] = if face.eq_ignore_ascii_case("Courier") {
        &COURIER
    } else if face.eq_ignore_ascii_case("Fixedsys") {
        core::slice::from_ref(&FIXEDSYS)
    } else {
        return None;
    };
    strikes.iter().find(|s| s.cell == strike.cell && s.advance == strike.average).copied()
}

/// The most times Terminal's strikes are stretched up and along.
const MOST: i32 = 5;
/// Its strikes under this many rows are never stretched.
const SMALLEST_STRETCHED: i32 = 7;

/// With a width (each in tenths of a pixel, as the height's): each pixel
/// the average width is short of it, over it (and each pixel more), and a
/// stretch along not the one up (and each time more or less), fitted to
/// round fix1455's 160 lines with a width (all but 9: the 8 by 8 asked 8
/// by 7, its 16 stretched for 32 by 15 to 17, 29, 38 and 39, `fixed_tests`).
const NARROWER: f64 = 6.0;
const WIDER: f64 = 12.0;
const WIDER_EACH: f64 = 2.0;
const UNEVEN: f64 = 30.0;
const UNEVEN_EACH: f64 = 40.0;

/// What a strike costs asked bold where it is not bold of its own (GDI
/// emboldens it): so asked bold 24 to 29 is the 8 by 6 three times, not
/// the 12 by 8 twice (all but 30 and -30 of round fix1455's 161 bold
/// lines with no width; there Windows emboldens the 12 by 8).
const EMBOLDENED: f64 = 12.0;

/// What a strike stretched `up` times (and `along`) costs for a height
/// and a width in device pixels, asked bold or not.
fn cost(t: &TerminalStrike, up: i32, along: i32, height: i32, width: i32, bold: bool) -> f64 {
    let want = f64::from(if height == 0 { super::DEFAULT_RASTER_CELL } else { height.abs() });
    let cell = f64::from(t.face.cell * up);
    let times = f64::from(up);
    let mut cost = if cell <= want { 10.0 * (want - cell) + 4.0 * (want - cell) / times } else { 40.0 + 5.0 * (cell - want) + 30.0 * (cell - want) / times };
    if up > 1 {
        cost += 10.0 * times;
    }
    if bold && !t.face.heavy {
        cost += EMBOLDENED;
    }
    if width == 0 {
        return cost;
    }
    let (average, width) = (t.face.advance * along, width.abs());
    cost += if average <= width { NARROWER * f64::from(width - average) } else { WIDER + WIDER_EACH * f64::from(average - width) };
    if along != up {
        cost += UNEVEN + UNEVEN_EACH * f64::from((along - up).abs());
    }
    cost
}

/// The Terminal strike and stretch Windows' mapper gives a height and a
/// width in device pixels, asked bold or not (`stretched` false:
/// PROOF_QUALITY, never stretched).
pub fn pick_terminal(height: i32, width: i32, bold: bool, stretched: bool) -> Stretch {
    let mut best: Option<(f64, Stretch)> = None;
    for t in &TERMINAL {
        // (With no width only the strikes of the 96 dpi aspect.)
        if width == 0 && t.aspect.0 != 96 {
            continue;
        }
        let most = if !stretched || t.face.cell < SMALLEST_STRETCHED { 1 } else { MOST };
        for up in 1..=most {
            let along = match width {
                _ if !stretched => 1,
                0 => up,
                w => ((f64::from(w.unsigned_abs()) / f64::from(t.face.advance) + 0.5) as i32).clamp(1, MOST),
            };
            let cost = cost(t, up, along, height, width, bold);
            if best.is_none_or(|(least, _)| cost < least - 1e-9) {
                best = Some((cost, Stretch { strike: strike_of(&t.face), along, up }));
            }
        }
    }
    best.map_or(Stretch { strike: strike_of(&TERMINAL[0].face), along: 1, up: 1 }, |(_, s)| s)
}

#[cfg(test)]
#[path = "fixed_tests.rs"]
mod tests;
