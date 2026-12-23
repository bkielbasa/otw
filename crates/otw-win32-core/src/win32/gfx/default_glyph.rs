//! The bitmap faces' default character (#1395): the glyph GDI draws a
//! character a raster font lacks as (`FontFace::default_glyph`, a slot of
//! its own: the bytes 0x81, 0x8D, 0x8F, 0x90 and 0x9D draw nothing at its
//! width, #1513), at Windows' width and ink box for each cell height, drawn OTW's own
//! way: the ink box filled.
//!
//! Measured on Windows (scripts/windows-oracle/raster1290.c round
//! def1395, run 51232253089, Server 2025 and 2022 the same; kept as
//! `gdi/testdata/def1395-windows.txt`): MS Sans Serif asked for each
//! cell OTW has a face of (13, 16, 20, 24, 32, 40, 52; its 32, 40 and 52
//! are Windows' 16, 20 and 13 stretched) draws a character it lacks as
//! its 0x95, which has the default character's width (GetCharWidth32W
//! of U+2022 and of U+03B1 alike) and ink box; bold, the regular one
//! emboldened, a column more. OTW's 11 pixel face, which MS Sans Serif
//! never takes (its smallest cell is 13), has MS Serif's and Small
//! Fonts' of 11: the default character 2 wide, their 0x95 3. The System
//! font draws every byte of 0x80-0x9F it lacks as its default character,
//! 4 wide: all but the undefined five and the single quotes (0x91,
//! 0x92), and 0x7F.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{FontFace, Glyph, GLYPHS};

/// An advance and the ink box in it: columns `left..right`, rows
/// `top..bottom` of the cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ink {
    pub advance: i32,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

const fn ink(advance: i32, left: i32, top: i32, right: i32, bottom: i32) -> Ink {
    Ink { advance, left, top, right, bottom }
}

/// Each regular face's default character by its cell height (MS Sans
/// Serif's at that cell on Windows, MS Serif's at 11).
pub const DEFAULTS: [(i32, Ink); 8] = [
    (11, ink(2, 1, 3, 2, 10)),
    (13, ink(3, 1, 3, 3, 12)),
    (16, ink(4, 1, 3, 3, 13)),
    (20, ink(5, 1, 4, 4, 16)),
    (24, ink(6, 1, 5, 5, 19)),
    (32, ink(8, 2, 6, 6, 26)),
    (40, ink(10, 2, 8, 8, 32)),
    (52, ink(12, 4, 12, 12, 48)),
];

/// The 0x95 of the face of 11 (MS Serif's and Small Fonts' of 11); the
/// other faces' 0x95 is their default character.
pub const BULLET_11: Ink = ink(3, 1, 5, 3, 7);

/// The System font's default character.
pub const SYSTEM: Ink = ink(4, 1, 4, 3, 13);

/// The bytes the System font draws as its default character (besides
/// 0x81, OTW's default byte).
pub const SYSTEM_LACKS: [u8; 26] = [
    0x7F, 0x80, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x8B, 0x8C, 0x8E, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0x9B, 0x9C,
    0x9E, 0x9F,
];

/// The default character of a regular face of this cell, None for a cell
/// OTW has no face of.
pub fn default_ink(cell: i32) -> Option<Ink> {
    DEFAULTS.iter().find(|(c, _)| *c == cell).map(|(_, ink)| *ink)
}

/// `ink` drawn in a cell `height` rows high: the box filled; `bold`
/// emboldened as GDI does a raster font (a column more, the advance one
/// wider).
pub fn filled(ink: Ink, height: i32, bold: bool) -> Glyph {
    let extra = i32::from(bold);
    let advance = ink.advance + extra;
    let stride = (advance as usize).div_ceil(8);
    let mut bits = vec![0u8; stride * height.max(0) as usize];
    for y in ink.top.max(0)..ink.bottom.min(height) {
        for x in ink.left.max(0)..(ink.right + extra).min(advance) {
            bits[y as usize * stride + x as usize / 8] |= 0x80 >> (x % 8);
        }
    }
    Glyph { advance, stride, bits }
}

/// The bytes of Windows-1252 left undefined: TextOutA of one in a
/// raster font draws nothing, at the default character's width (raster1290.c
/// round def1395, #1513).
pub const UNDEFINED: [u8; 5] = [0x81, 0x8D, 0x8F, 0x90, 0x9D];

/// Give `face` (as the font file has it) Windows' default character:
/// kept as the glyph after its symbols (`FontFace::default_glyph`), the
/// System font's bytes it lacks and the other faces' 0x95 the filled ink
/// box too; the five undefined bytes (`UNDEFINED`) blank at its width.
pub fn draw_default(face: &mut FontFace) {
    let put = |face: &mut FontFace, byte: u8, glyph: &Glyph| {
        if let Some(slot) = face.glyphs.get_mut(usize::from(byte - 32)) {
            *slot = glyph.clone();
        }
    };
    let ink = default_ink(face.height);
    let default = if face.system {
        filled(SYSTEM, face.height, false)
    } else if let Some(ink) = ink {
        filled(ink, face.height, face.bold)
    } else {
        face.glyph(0x81).clone()
    };
    let blank = Glyph { advance: default.advance, stride: default.stride, bits: vec![0u8; default.bits.len()] };
    for byte in UNDEFINED {
        put(face, byte, &blank);
    }
    if face.system {
        for byte in SYSTEM_LACKS {
            put(face, byte, &default);
        }
    } else if ink.is_some() {
        let bullet = if face.height == 11 { filled(BULLET_11, face.height, face.bold) } else { default.clone() };
        put(face, 0x95, &bullet);
    }
    debug_assert_eq!(face.glyphs.len(), 224 + crate::win32::unicode::SYMBOLS.len());
    face.glyphs.push(default);
}

/// The families whose default character is their own at a cell OTW has a
/// face of, Windows' strike of that cell (round def1395, #1514): the
/// default character's ink and its 0x95's. MS Serif's 4 wide at 13 and
/// 16 (rows 3 to 12, 4 to 13) and a 2 by 2 dot at 20 (1 14 3 16), its
/// 0x95 the same; Small Fonts' at 13 MS Sans Serif's, its 0x95 its own,
/// 4 wide (1 6 4 9). (Their cell of 11 is the face of 11's own.)
pub const FAMILIES: [(&str, i32, Ink, Ink); 4] = [
    ("MS Serif", 13, ink(4, 1, 3, 3, 12), ink(4, 1, 3, 3, 12)),
    ("MS Serif", 16, ink(4, 1, 4, 3, 13), ink(4, 1, 4, 3, 13)),
    ("MS Serif", 20, ink(4, 1, 14, 3, 16), ink(4, 1, 14, 3, 16)),
    ("Small Fonts", 13, ink(3, 1, 3, 3, 12), ink(4, 1, 6, 4, 9)),
];

/// `face` (a regular or bold face of the font file, unstretched) with the
/// default character and 0x95 of `family` where that family has its own
/// at the face's cell (`FAMILIES`), else `face` itself. Made once each.
pub fn family_face(face: &'static FontFace, family: &str) -> &'static FontFace {
    let Some(&(name, _, default, bullet)) = FAMILIES.iter().find(|(f, cell, ..)| f.eq_ignore_ascii_case(family.trim()) && *cell == face.height) else {
        return face;
    };
    if face.system || face.stretch != (1, 1) || face.italic.is_some() {
        return face;
    }
    type Key = (usize, &'static str);
    static MADE: std::sync::Mutex<Vec<(Key, &'static FontFace)>> = std::sync::Mutex::new(Vec::new());
    let key = (face as *const FontFace as usize, name);
    let mut made = MADE.lock().expect("family faces");
    if let Some(&(_, done)) = made.iter().find(|(k, _)| *k == key) {
        return done;
    }
    let mut glyphs = face.glyphs.clone();
    let default = filled(default, face.height, face.bold);
    // (The five undefined bytes blank at its width, #1513.)
    let blank = Glyph { advance: default.advance, stride: default.stride, bits: vec![0u8; default.bits.len()] };
    for byte in UNDEFINED {
        glyphs[usize::from(byte - 32)] = blank.clone();
    }
    glyphs[usize::from(0x95u8 - 32)] = filled(bullet, face.height, face.bold);
    // (Its default glyph in the slot after the symbols, `FontFace::default_glyph`.)
    let slot = GLYPHS + crate::win32::unicode::SYMBOLS.len();
    if glyphs.len() > slot {
        glyphs[slot] = default;
    } else {
        glyphs.push(default);
    }
    let own: &'static FontFace = Box::leak(Box::new(FontFace { glyphs, ..*face }));
    made.push((key, own));
    own
}

#[cfg(test)]
#[path = "default_glyph_tests.rs"]
mod tests;
