//! What the five fonts of NONCLIENTMETRICS make of the frame's sizes
//! (#1580), as measured on Windows Server 2025 and 2022
//! (`scripts/windows-oracle/spi1590.c` round `fonts`, run 51343604689,
//! kept as `testdata/spi1590-windows.txt`; ncm1538.c round r2):
//!
//! - SPI_SETNONCLIENTMETRICS raises iCaptionHeight to the caption font's
//!   tmHeight and 2, iSmCaptionHeight to the small caption font's and 2,
//!   iMenuHeight to the menu font's tmHeight, tmExternalLeading and 2
//!   (Segoe UI -16, 21 high: a caption of 23; Arial -16 in the menu, 18
//!   high with a leading of 1: 21); iCaptionWidth follows the height as
//!   for a height given.
//! - SM_CXMIN after a SET: 3 x the iCaptionWidth given, iCaptionHeight,
//!   two frames and 4 x (the caption font's average width of "a".."z" and
//!   "A".."Z", to the nearest) + 4. All 100 caption fonts of the probe
//!   (Segoe UI, Tahoma, Arial, Courier New and Times New Roman at ten
//!   heights, normal and bold) fit it: 32 for Segoe UI 9.
//! - SM_CXMENUCHECK and SM_CYMENUCHECK: the menu font's tmHeight and
//!   tmExternalLeading made odd downward (15 for Segoe UI 9, 27 for -20).
//! - SM_CXSMICON and SM_CYSMICON: 14 with iCaptionHeight 17 (the least
//!   it is held to), 16 from 18 up.
//! - The status and message fonts change no metric.
//!
//! OTW measures the fonts as its GDI does (`ttfont`: Windows' own cells
//! and widths for the faces it has them for), and draws the caption's
//! title and the menu bar in its face nearest their cells
//! (`FrameMetrics::caption_face`, `menu_face`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[cfg(test)]
#[path = "fontmetrics_tests.rs"]
mod tests;

/// What the frame takes from a font: tmHeight, tmExternalLeading, the
/// average width of the 52 Latin letters (to the nearest), and whether
/// it is bold (lfWeight 600 or more), for the face OTW draws it in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontMeasure {
    pub height: i32,
    pub leading: i32,
    pub letter_width: i32,
    pub bold: bool,
}

/// Segoe UI 9, Windows' font for all five (Windows Server 2025).
pub const SYSTEM_FONT_MEASURE: FontMeasure = FontMeasure { height: 15, leading: 0, letter_width: 7, bold: false };

/// The offsets of lfCaptionFont, lfSmCaptionFont and lfMenuFont in a
/// NONCLIENTMETRICSA.
pub const CAPTION_FONT_AT: usize = 24;
pub const SMALL_FONT_AT: usize = 92;
pub const MENU_FONT_AT: usize = 160;

/// A LOGFONTA's 60 bytes as GDI keeps them.
pub fn logfont_of(bytes: &[u8]) -> crate::win32::gdi::LogFont {
    let mut bytes = bytes.to_vec();
    bytes.resize(60, 0);
    let v = |i: usize| i32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    let face = &bytes[28..60];
    let end = face.iter().position(|&b| b == 0).unwrap_or(32);
    crate::win32::gdi::LogFont {
        height: v(0),
        width: v(4),
        escapement: v(8),
        orientation: v(12),
        weight: v(16),
        italic: bytes[20] != 0,
        underline: bytes[21] != 0,
        strike: bytes[22] != 0,
        charset: bytes[23],
        out_precision: bytes[24],
        clip_precision: bytes[25],
        quality: bytes[26],
        pitch: bytes[27],
        face: face[..end].to_vec(),
    }
}

/// The 52 letters whose widths make the average.
const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// `logfont` (a LOGFONTA) measured as OTW's GDI makes it: a TrueType
/// font's text metrics and advances, else its raster face's.
pub fn measure(shared: &crate::win32::SharedState, logfont: &[u8]) -> FontMeasure {
    use crate::win32::{fonts, ttfont};
    let lf = logfont_of(logfont);
    let bold = lf.weight >= 600;
    let truetype = ttfont::names_truetype(fonts::db(), &shared.ttfont, &lf).then(|| ttfont::Font::realize(&shared.ttfont, &lf)).flatten();
    let (height, leading, sum) = match truetype {
        Some(font) => {
            let tm = font.text_metrics();
            (tm.height, tm.external_leading, LETTERS.iter().map(|&b| font.char_advance(u32::from(b))).sum::<i32>())
        }
        None => {
            let face = lf.face();
            (face.height, 0, LETTERS.iter().map(|&b| face.advance(b)).sum::<i32>())
        }
    };
    let count = LETTERS.len() as i32;
    FontMeasure { height, leading, letter_width: (sum + count / 2) / count, bold }
}

/// The caption, small caption and menu fonts of `ansi` (a
/// NONCLIENTMETRICSA) measured.
pub fn nonclient_fonts(shared: &crate::win32::SharedState, ansi: &[u8]) -> [FontMeasure; 3] {
    [CAPTION_FONT_AT, SMALL_FONT_AT, MENU_FONT_AT].map(|at| measure(shared, &ansi[at..at + 60]))
}

/// The heights of `ansi` (a NONCLIENTMETRICSA, held already) raised by
/// its fonts (above), the caption's width following its height.
pub fn raised_by_fonts(ansi: &mut [u8], [caption, small, menu]: [FontMeasure; 3]) {
    let mut raise = |at: usize, least: i32| {
        let value = i32::from_le_bytes([ansi[at], ansi[at + 1], ansi[at + 2], ansi[at + 3]]);
        ansi[at..at + 4].copy_from_slice(&value.max(least).to_le_bytes());
    };
    raise(20, caption.height + 2);
    raise(88, small.height + 2);
    raise(156, menu.height + menu.leading + 2);
    let height = i32::from_le_bytes([ansi[20], ansi[21], ansi[22], ansi[23]]);
    ansi[16..20].copy_from_slice(&caption_width_of(height).to_le_bytes());
}

/// A caption button's width for its height, to the nearest: about 1.65
/// times it. Every height measured (17 to 256: ncm1538.c, spi1590.c
/// round `fonts`) bounds the factor between 1.6465 (41: 68, 256: 422)
/// and 1.6489 (47: 77, 30: 49); OTW takes 1.6475.
pub fn caption_width_of(height: i32) -> i32 {
    (height * 6590 + 2000) / 4000
}

/// SM_CXMENUCHECK (and SM_CYMENUCHECK) of a menu font.
pub fn menu_check_of(menu: FontMeasure) -> i32 {
    (menu.height + menu.leading - 1) | 1
}

/// The face OTW draws a font of `measure` in: its bitmap face as high as
/// the font's cell less its two pixels of leading (Segoe UI 9's 15: the
/// 13 pixel face OTW has always drawn the frame in).
pub fn face_for(measure: FontMeasure) -> &'static crate::win32::gfx::FontFace {
    crate::win32::gfx::pick_face(measure.height - 2, measure.bold)
}
