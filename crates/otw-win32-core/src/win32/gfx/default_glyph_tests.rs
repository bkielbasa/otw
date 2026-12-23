//! The bitmap faces' default character (#1395), and the guard that the
//! characters the faces have keep every pixel.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{draw_symbols, draw_underscore, font_faces, parse_font, FontFace, FONT_BLOB};
use super::*;

/// The glyph's ink box: (left, top, right, bottom), None where it has
/// no pixel.
fn ink_box(face: &FontFace, byte: u8) -> Option<(i32, i32, i32, i32)> {
    let mut found: Option<(i32, i32, i32, i32)> = None;
    for y in 0..face.height {
        for x in 0..face.advance(byte) {
            if face.pixel(byte, x, y) {
                let (l, t, r, b) = found.unwrap_or((x, y, x + 1, y + 1));
                found = Some((l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)));
            }
        }
    }
    found
}

/// Every face's default glyph (`FontFace::default_glyph`, OTW's own slot) is the default character at its cell's width and
/// ink box (Windows' MS Sans Serif at that cell, round def1395), bold a
/// column wider; its 0x95 the same but in the face of 11, the System
/// font's the 4 wide one in every byte it lacks.
#[test]
fn every_face_has_windows_default_character() {
    let mut checked = 0;
    for face in font_faces() {
        let bold = i32::from(face.bold && !face.system);
        let ink = if face.system { SYSTEM } else { default_ink(face.height).expect("a face of a cell in DEFAULTS") };
        let want = Some((ink.left, ink.top, ink.right + bold, ink.bottom));
        assert_eq!((face.default_glyph().advance, ink_box(&face.as_default(), 0x81)), (ink.advance + bold, want), "the {} face's default glyph", face.height);
        // (The five undefined bytes draw nothing, at its width: #1513.)
        for byte in UNDEFINED {
            assert_eq!((face.advance(byte), ink_box(face, byte)), (ink.advance + bold, None), "the {} face's {byte:#x}", face.height);
        }
        let bullets: Vec<u8> = if face.system { SYSTEM_LACKS.to_vec() } else { vec![0x95] };
        for byte in bullets {
            let ink = if face.height == 11 && !face.system { BULLET_11 } else { ink };
            let want = Some((ink.left, ink.top, ink.right + bold, ink.bottom));
            assert_eq!((face.advance(byte), ink_box(face, byte)), (ink.advance + bold, want), "the {} face's {byte:#x}", face.height);
        }
        checked += 1;
    }
    assert_eq!(checked, 17);
    // (The 16 pixel face's 0x95, 5 wide in Wine's MS Sans Serif, is 4 as
    // Windows'.)
    assert_eq!(super::super::pick_face(16, false).advance(0x95), 4);
}

/// Text of the characters the faces have does not move a pixel: every
/// glyph but the default character's bytes is the font file's.
#[test]
fn the_faces_other_glyphs_are_the_font_files() {
    let mut raw = parse_font(FONT_BLOB);
    let faces = font_faces();
    assert_eq!(raw.len(), faces.len());
    let mut compared = 0;
    for (file, face) in raw.iter_mut().zip(faces) {
        draw_symbols(file);
        draw_underscore(file);
        // (The face has the default glyph after the symbols.)
        assert_eq!(file.glyphs.len() + 1, face.glyphs.len());
        for (index, (a, b)) in file.glyphs.iter().zip(&face.glyphs).enumerate() {
            let byte = index + 32;
            let changed = UNDEFINED.contains(&(byte as u8)) || (!face.system && byte == 0x95) || (face.system && SYSTEM_LACKS.contains(&(byte as u8)));
            if changed && byte < 256 {
                continue;
            }
            assert_eq!((a.advance, &a.bits), (b.advance, &b.bits), "the {} face's glyph {index}", face.height);
            compared += 1;
        }
    }
    // (17 faces of 224 bytes and OTW's symbols and the default glyph; 16
    // change 6, System 31.)
    assert_eq!(compared, faces.iter().map(|f| f.glyphs.len()).sum::<usize>() - 17 - 16 * 6 - 31);
}

#[test]
fn a_default_character_is_its_ink_box_filled() {
    let glyph = filled(ink(4, 1, 3, 3, 13), 16, false);
    assert_eq!((glyph.advance, glyph.stride), (4, 1));
    let rows: Vec<u8> = glyph.bits.clone();
    assert_eq!(rows[..3], [0, 0, 0]);
    assert!(rows[3..13].iter().all(|&r| r == 0b0110_0000));
    assert_eq!(rows[13..], [0, 0, 0]);
    let bold = filled(ink(4, 1, 3, 3, 13), 16, true);
    assert_eq!(bold.advance, 5);
    assert_eq!(bold.bits[5], 0b0111_0000);
}

/// MS Serif's and Small Fonts' own default character (#1514): their face
/// of a cell `FAMILIES` names is the font file's face with its default
/// glyph (`FontFace::default_glyph`) and 0x95 their measured boxes filled
/// (bold a column wider), the five undefined bytes blank at the default's
/// width (#1513), and every other glyph the same; another family, or a cell not named, is the face
/// itself.
#[test]
fn a_family_with_its_own_default_character_has_its_face() {
    let mut checked = 0;
    for face in font_faces().iter().filter(|f| !f.system) {
        for (family, cell, default, bullet) in FAMILIES {
            let own = family_face(face, family);
            if face.height != cell {
                let named = FAMILIES.iter().any(|(f, c, ..)| *f == family && *c == face.height);
                assert_eq!(core::ptr::eq(own, face), !named, "{family} {}", face.height);
                continue;
            }
            let extra = i32::from(face.bold);
            let boxed = |ink: Ink| Some((ink.left, ink.top, ink.right + extra, ink.bottom));
            assert_eq!((ink_box(&own.as_default(), 0x81), own.default_glyph().advance), (boxed(default), default.advance + extra), "{family} {cell}");
            for byte in UNDEFINED {
                assert_eq!((ink_box(own, byte), own.advance(byte)), (None, default.advance + extra), "{family} {cell} {byte:#x}");
            }
            assert_eq!((ink_box(own, 0x95), own.advance(0x95)), (boxed(bullet), bullet.advance + extra), "{family} {cell}");
            for byte in (32..=255u8).filter(|b| *b != 0x95 && !UNDEFINED.contains(b)) {
                assert_eq!(own.glyph(byte).bits, face.glyph(byte).bits, "{family} {cell} {byte:#x}");
            }
            assert!(core::ptr::eq(family_face(face, family), own), "made once");
            checked += 1;
        }
        assert!(core::ptr::eq(family_face(face, "MS Sans Serif"), face));
    }
    // (13, 16 and 20 of MS Serif, 13 of Small Fonts; regular and bold.)
    assert_eq!(checked, 8);
}
