//! Which strike of a raster font Windows' mapper gives a height and a
//! width, and how many times it stretches it up and along the page
//! (#1269, #1436).
//!
//! Fitted to what Windows Server 2025 and 2022 give in MM_TEXT
//! (scripts/windows-oracle/hfont1255.c: the `pick` lines of
//! `testdata/hfont1255-windows.txt`, lfHeight -60 to 100 and lfWidth 1 to
//! 40 at heights 0 and 32, and round wid1269's, `testdata/
//! wid1269-windows.txt`, widths 1 to 30 at thirteen heights), every line
//! of which is one of the face's strikes stretched a whole number of
//! times up and along. Each strike is tried stretched 1 to 8 times up the
//! page; along it as many times (5 at most) or, where a width is asked,
//! the multiple of its average width nearest the width (1 to 5). Each
//! costs, in tenths of a pixel:
//!
//! | what | cost |
//! | --- | --- |
//! | each pixel the cell is short of the height | 10 |
//! | a cell over the height | 30, and 20 each pixel |
//! | a stretch `up` times (2 and more) | 6 + 2 `up` |
//! | with no width, a stretch along not the stretch up | 15, and 10 each time more or less |
//! | with a width, each pixel the average is short of it | 5 |
//! | with a width, an average over it | 6, and 4 each pixel |
//! | with a width, a stretch along not the stretch up | 44, and 10 each time more or less |
//! | with a width, a strike of fewer than 6 rows | 60 |
//!
//! and the cheapest is the font, the first of equals (strikes from the
//! smallest, then the fewest times up). A negative height is an em: the
//! height a candidate is held to is the em at its cell's proportion,
//! em x cell / (cell - internal leading). This gives all but 24 of the
//! 966 lines with no width of the six faces it covers and 2166 of the
//! 2430 with one (`raster_tests.rs`, #1473); Terminal's strikes and costs
//! are its own (`fixed::pick_terminal`, #1455) and it is not here.
//! PROOF_QUALITY is never stretched (`LogFont::stretch`; the fixed-pitch
//! faces' strike then `pick_unstretched`).
//!
//! (#1473: Windows' own penalty weights for Windows 3.x, Microsoft's
//! "Windows Font Mapping" (Ron Gery, 1992), Table 1, with the stretch
//! along the nearest multiple, give 2281 of the 2430 but lose 84 these
//! costs give, and refitted at most about 2385, still losing 15 or more;
//! the cost of a strike under 6 rows is the one change found that gains
//! lines and loses none. Each face's strikes are those EnumFontFamiliesEx
//! gives, some of them in both a 96 and a 120 dpi file:
//! `testdata/fon1473-windows.txt`.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// A strike of a raster font as Windows' TEXTMETRIC gives it: its cell,
/// internal leading and average width in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Strike {
    pub cell: i32,
    pub internal: i32,
    pub average: i32,
}

const fn strike(cell: i32, internal: i32, average: i32) -> Strike {
    Strike { cell, internal, average }
}

/// Each raster face's strikes on Windows at 96 dpi, smallest first (the
/// `pick` lines no stretch of a smaller one gives; two of a height where
/// the internal leading differs, as MS Sans Serif's 29 of 5 and of 6).
/// Small Fonts has two of 10, 4 and 5 wide (the second only a width
/// gives: hfont1255.c round wid1269).
const STRIKES: [(&str, &[Strike]); 6] = [
    (
        "MS Sans Serif",
        &[strike(13, 2, 5), strike(16, 3, 7), strike(20, 4, 8), strike(24, 6, 9), strike(25, 5, 10), strike(29, 5, 12), strike(29, 6, 12), strike(36, 6, 15), strike(37, 5, 16), strike(46, 6, 20)],
    ),
    (
        "MS Serif",
        &[
            strike(10, 2, 4),
            strike(11, 2, 5),
            strike(13, 2, 5),
            strike(16, 3, 6),
            strike(19, 3, 8),
            strike(20, 4, 8),
            strike(21, 3, 9),
            strike(23, 3, 10),
            strike(27, 3, 12),
            strike(27, 4, 12),
            strike(33, 3, 14),
            strike(35, 3, 16),
            strike(43, 3, 19),
        ],
    ),
    ("Courier", &[strike(13, 0, 8), strike(16, 0, 9), strike(20, 0, 12), strike(25, 0, 15)]),
    ("System", &[strike(16, 3, 7)]),
    ("Fixedsys", &[strike(15, 3, 8)]),
    (
        "Small Fonts",
        &[strike(3, 0, 1), strike(5, 1, 3), strike(6, 1, 3), strike(8, 1, 4), strike(10, 2, 4), strike(10, 2, 5), strike(11, 2, 5), strike(12, 2, 5), strike(13, 2, 6)],
    ),
];

/// The face's strikes, None for a face not in the table.
pub fn strikes(face: &str) -> Option<&'static [Strike]> {
    STRIKES.iter().find(|(name, _)| name.eq_ignore_ascii_case(face.trim())).map(|(_, strikes)| *strikes)
}

/// What the mapper gives: a strike stretched `along` times along the
/// page and `up` times up it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stretch {
    pub strike: Strike,
    pub along: i32,
    pub up: i32,
}

/// What a stretch along not the stretch up costs with no width asked (the
/// stretch up past the most along), and each time more or less: so a
/// strike stretched as many times both ways is taken over a smaller one
/// stretched more up the page than along it, as Windows takes MS Sans
/// Serif's cell of 25 five times both ways for an em of 104 pixels, not
/// its 16 eight times up and five along (ext1454.c round 1441b, #1489).
const UNEVEN: f64 = 15.0;
const UNEVEN_STEP: f64 = 10.0;
/// With a width asked: each pixel the average is short of it, over it
/// (and each pixel), and a stretch along not the one up (and each time
/// more or less).
const NARROWER: f64 = 5.0;
const WIDER: f64 = 6.0;
const WIDER_EACH: f64 = 4.0;
const UNEVEN_TO_WIDTH: f64 = 44.0;
const UNEVEN_EACH: f64 = 10.0;
/// With a width asked, what a strike of fewer than `TINY_ROWS` rows (Small
/// Fonts' 3 and 5) costs more (#1473).
const TINY: f64 = 60.0;
const TINY_ROWS: i32 = 6;

/// The most times Windows stretches a strike up the page and along it.
const MOST_UP: i32 = 8;
const MOST_ALONG: i32 = 5;

/// The strike and stretch Windows gives the face (`strikes`) for a
/// LOGFONT's lfHeight and lfWidth in device pixels (no height: the cell
/// of 16).
pub fn pick(strikes: &[Strike], height: i32, width: i32) -> Stretch {
    pick_within(strikes, height, width, true)
}

/// The strike `pick`'s costs give unstretched, as the mapper gives a
/// font of PROOF_QUALITY (`LogFont::fixed_stretch`).
pub fn pick_unstretched(strikes: &[Strike], height: i32, width: i32) -> Stretch {
    pick_within(strikes, height, width, false)
}

fn pick_within(strikes: &[Strike], height: i32, width: i32, stretched: bool) -> Stretch {
    let mut best: Option<(f64, Stretch)> = None;
    for &strike in strikes {
        for up in 1..=if stretched { MOST_UP } else { 1 } {
            let along = match width {
                _ if !stretched => 1,
                0 => up.min(MOST_ALONG),
                _ => ((f64::from(width.unsigned_abs()) / f64::from(strike.average) + 0.5) as i32).clamp(1, MOST_ALONG),
            };
            let cell = f64::from(strike.cell * up);
            let want = match height {
                0 => f64::from(super::DEFAULT_RASTER_CELL),
                h if h < 0 => f64::from(h.unsigned_abs()) * f64::from(strike.cell) / f64::from(strike.cell - strike.internal),
                h => f64::from(h),
            };
            let mut cost = if cell <= want { 10.0 * (want - cell) } else { 30.0 + 20.0 * (cell - want) };
            if up > 1 {
                cost += f64::from(6 + 2 * up);
            }
            if width == 0 {
                cost += if along != up { UNEVEN + UNEVEN_STEP * f64::from((along - up).abs()) } else { 0.0 };
            } else {
                let average = strike.average * along;
                let width = width.abs();
                cost += if average <= width { NARROWER * f64::from(width - average) } else { WIDER + WIDER_EACH * f64::from(average - width) };
                if along != up {
                    cost += UNEVEN_TO_WIDTH + UNEVEN_EACH * f64::from((along - up).abs());
                }
                if strike.cell < TINY_ROWS {
                    cost += TINY;
                }
            }
            if best.is_none_or(|(least, _)| cost < least - 1e-9) {
                best = Some((cost, Stretch { strike, along, up }));
            }
        }
    }
    best.map_or(Stretch { strike: strikes[0], along: 1, up: 1 }, |(_, stretch)| stretch)
}
