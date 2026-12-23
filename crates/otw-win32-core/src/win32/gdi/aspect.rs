//! Which file a raster font's strike is from, and so its TEXTMETRIC's
//! tmDigitizedAspectX and Y (#1494).
//!
//! Windows' raster fonts come in a 96 dpi and a 120 dpi file, and a
//! strike's digitized aspect is its file's: 96 or 120, times the times
//! it is stretched up (X) and along (Y) (round fon1473, run 51202673563,
//! `enum` and `asp` lines). A strike in both files (MS Sans Serif's 16
//! and 20, Courier's 16 and 20, MS Serif's 16, Small Fonts' 3, 6 and 8)
//! is taken from the 96 dpi one at every height and width asked.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::strikes::{Strike, Stretch};

const fn strike(cell: i32, internal: i32, average: i32) -> Strike {
    Strike { cell, internal, average }
}

/// The strikes only the 120 dpi file has.
const ONLY_120: [(&str, &[Strike]); 4] = [
    ("MS Sans Serif", &[strike(25, 5, 10), strike(29, 6, 12), strike(36, 6, 15), strike(46, 6, 20)]),
    ("MS Serif", &[strike(20, 4, 8), strike(23, 3, 10), strike(27, 4, 12), strike(33, 3, 14), strike(43, 3, 19)]),
    ("Courier", &[strike(25, 0, 15)]),
    ("Small Fonts", &[strike(10, 2, 5), strike(12, 2, 5), strike(13, 2, 6)]),
];

/// The dpi (96 or 120) of the file a face's strike is taken from.
pub fn file_dpi(face: &str, strike: Strike) -> i32 {
    let only_120 = ONLY_120.iter().any(|(name, strikes)| name.eq_ignore_ascii_case(face.trim()) && strikes.contains(&strike));
    if only_120 { 120 } else { 96 }
}

/// A stretched strike's (tmDigitizedAspectX, Y): its file's dpi times the
/// stretch up (X) and along (Y), as Windows gives them: all 45 lines of
/// fon1473 whose two differ have X the times up and Y the times along
/// (Small Fonts 8 stretched 4 up, 2 along is 384 192).
pub fn digitized(face: &str, stretch: Stretch) -> (i32, i32) {
    // (Terminal's strikes have their files' aspects, 96 96, 48 80, 48
    // 160, 72 192: round fix1455, #1455.)
    if super::fixed::is_terminal(face) {
        let (x, y) = super::fixed::terminal_strike(stretch.strike).aspect;
        return (x * stretch.up, y * stretch.along);
    }
    let dpi = file_dpi(face, stretch.strike);
    (dpi * stretch.up, dpi * stretch.along)
}

/// The dpi of the file the `index`th size of an enumerated raster family
/// is from (`enum_fonts::RASTER` lists the 96 dpi file's sizes, then the
/// 120 dpi file's, then MS Serif's last two of the 96 dpi file).
pub fn enum_dpi(face: &str, index: usize) -> i32 {
    let second = match face.trim().to_ascii_lowercase().as_str() {
        "ms sans serif" | "ms serif" | "small fonts" => 6..12,
        "courier" => 3..6,
        _ => 0..0,
    };
    if second.contains(&index) { 120 } else { 96 }
}
