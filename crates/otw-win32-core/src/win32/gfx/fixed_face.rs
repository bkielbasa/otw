//! The faces of Windows' fixed-pitch raster fonts (Terminal, Fixedsys,
//! Courier, #1455): each strike's cell, ascent and advance as Windows'
//! TEXTMETRIC gives them, every character the strike's one width, its
//! default character as Windows draws it (#1514).
//!
//! Only the metrics are Windows' (measured: scripts/windows-oracle/
//! raster1290.c rounds def1395 and fix1455, `gdi/testdata/
//! fix1455-windows.txt`). The pixels are OTW's own: each glyph is the one
//! of OTW's proportional bitmap face (`font_faces`: Wine's MS Sans Serif
//! and DejaVu Sans rendered without smoothing, scripts/build-font.py) of
//! the height nearest the cell (the taller of two as near), fitted into
//! the strike's cell: rows above the baseline taken by the ascents'
//! proportion and those below it by the descents', nearest row, so the
//! baselines meet; the glyph's ink columns centred in the advance where
//! they fit, else squeezed into it column by nearest column.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::default_glyph::{filled, Ink, UNDEFINED};
use super::{font_faces, FontFace, Glyph, GLYPHS};

/// What a strike draws a character it lacks as (its default glyph,
/// `FontFace::default_glyph`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Default {
    /// Its ink box filled.
    Filled(Ink),
    /// The glyph of one of its own characters (Courier's '@' at 25,
    /// Terminal's '`' and space).
    Byte(u8),
}

/// A fixed-pitch strike: its cell, ascent and advance in pixels, whether
/// it is bold of its own (Terminal's 8 by 6, tmWeight 700 and no
/// overhang), its default character, and whether it draws the bytes
/// Windows-1252 has and it lacks (0x7F-0x9F but the five undefined ones
/// and the single quotes) as that (Courier's and Fixedsys' do).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FixedStrike {
    pub cell: i32,
    pub ascent: i32,
    pub advance: i32,
    pub heavy: bool,
    pub default: Default,
    pub lacks_high: bool,
}

/// The OTW face a strike's glyphs are taken from: the regular one of the
/// height nearest the cell, the taller of two as near.
fn source(cell: i32) -> &'static FontFace {
    let faces = font_faces();
    faces
        .iter()
        .filter(|face| !face.bold && !face.system)
        .min_by_key(|face| ((face.height - cell).abs(), -face.height))
        .unwrap_or(&faces[0])
}

/// The source row nearest target row `y` of a cell `cell` high with its
/// baseline under row `ascent - 1`, the source's `from` high with
/// `from_ascent`; None past the source.
fn source_row(y: i32, cell: i32, ascent: i32, from: i32, from_ascent: i32) -> Option<i32> {
    let row = if y < ascent {
        // (Rows up from the baseline, 1 the one on it.)
        let up = ascent - y;
        from_ascent - (up * from_ascent + ascent - 1) / ascent
    } else {
        let (below, from_below) = (cell - ascent, from - from_ascent);
        if from_below <= 0 {
            return None;
        }
        from_ascent + (y - ascent) * from_below / below
    };
    (0..from).contains(&row).then_some(row)
}

/// `glyph` of `from` fitted into a cell `cell` high (`ascent` above the
/// baseline) and `advance` wide.
fn fit(glyph: &Glyph, from: &FontFace, cell: i32, ascent: i32, advance: i32) -> Glyph {
    let stride = (advance.max(1) as usize).div_ceil(8);
    let mut bits = vec![0u8; stride * cell.max(0) as usize];
    let on = |x: i32, y: i32| x >= 0 && x < glyph.advance && glyph.bits[y as usize * glyph.stride + x as usize / 8] & (0x80 >> (x % 8)) != 0;
    let inked: Vec<i32> = (0..glyph.advance).filter(|&x| (0..from.height).any(|y| on(x, y))).collect();
    if let (Some(&left), Some(&right)) = (inked.first(), inked.last()) {
        let width = right + 1 - left;
        let column = |x: i32| if width <= advance { left + x - (advance - width) / 2 } else { left + ((2 * x + 1) * width) / (2 * advance) };
        for y in 0..cell {
            let Some(row) = source_row(y, cell, ascent, from.height, from.ascent) else { continue };
            for x in 0..advance {
                let sx = column(x);
                if (left..=right).contains(&sx) && on(sx, row) {
                    bits[y as usize * stride + x as usize / 8] |= 0x80 >> (x % 8);
                }
            }
        }
    }
    Glyph { advance, stride, bits }
}

/// `glyph` emboldened as GDI emboldens a raster font: drawn again a pixel
/// to the right, a column wider.
fn embolden(glyph: &Glyph, height: i32) -> Glyph {
    let advance = glyph.advance + 1;
    let stride = (advance as usize).div_ceil(8);
    let mut bits = vec![0u8; stride * height.max(0) as usize];
    let on = |x: i32, y: i32| x >= 0 && x < glyph.advance && glyph.bits[y as usize * glyph.stride + x as usize / 8] & (0x80 >> (x % 8)) != 0;
    for y in 0..height {
        for x in 0..advance {
            if on(x, y) || on(x - 1, y) {
                bits[y as usize * stride + x as usize / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    Glyph { advance, stride, bits }
}

/// The bytes Windows' Courier and Fixedsys draw as their default
/// character (round def1395's `same` flags, as the System font's).
pub const LACKS_HIGH: [u8; 26] = super::default_glyph::SYSTEM_LACKS;

/// The face of a fixed-pitch strike, emboldened (`bold`, GDI's raster
/// bold: each glyph a column wider, the average one more, an overhang of
/// 1) where asked bold and not bold of its own. Made once each.
pub fn fixed_face(strike: FixedStrike, bold: bool) -> &'static FontFace {
    type Key = (FixedStrike, bool);
    static MADE: std::sync::Mutex<Vec<(Key, &'static FontFace)>> = std::sync::Mutex::new(Vec::new());
    let bold = bold && !strike.heavy;
    let key = (strike, bold);
    let mut made = MADE.lock().expect("fixed faces");
    if let Some(&(_, done)) = made.iter().find(|(k, _)| *k == key) {
        return done;
    }
    let from = source(strike.cell);
    let (cell, ascent, advance) = (strike.cell, strike.ascent, strike.advance);
    let mut glyphs: Vec<Glyph> = from.glyphs[..GLYPHS.min(from.glyphs.len())].iter().map(|g| fit(g, from, cell, ascent, advance)).collect();
    let default = match strike.default {
        Default::Filled(ink) => filled(ink, cell, false),
        Default::Byte(byte) => glyphs[usize::from(byte.max(32) - 32)].clone(),
    };
    // (The five bytes Windows-1252 leaves undefined draw nothing at the
    // default's width, #1513; Terminal is OEM, they are its characters,
    // but OTW's source face has them blank too.)
    let blank = Glyph { advance: default.advance, stride: default.stride, bits: vec![0u8; default.bits.len()] };
    for byte in UNDEFINED {
        glyphs[usize::from(byte - 32)] = blank.clone();
    }
    if strike.lacks_high {
        LACKS_HIGH.into_iter().for_each(|byte| glyphs[usize::from(byte - 32)] = default.clone());
    }
    // (No symbols: they draw as the space, `FontFace::glyph`; the default
    // glyph in its slot after them, `FontFace::default_glyph`.)
    let space = glyphs[0].clone();
    glyphs.resize(GLYPHS + crate::win32::unicode::SYMBOLS.len(), space);
    glyphs.push(default);
    if bold {
        glyphs = glyphs.iter().map(|g| embolden(g, cell)).collect();
    }
    let face: &'static FontFace = Box::leak(Box::new(FontFace {
        bold,
        system: false,
        heavy: strike.heavy,
        height: cell,
        ascent,
        average: advance + i32::from(bold),
        glyphs,
        stretch: (1, 1),
        widest: 0,
        italic: None,
    }));
    made.push((key, face));
    face
}

#[cfg(test)]
#[path = "fixed_face_tests.rs"]
mod tests;
