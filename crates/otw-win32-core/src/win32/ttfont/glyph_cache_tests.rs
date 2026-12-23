#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::Cell;
use std::sync::Mutex;

use super::super::*;
use super::*;

fn key(glyph: u16) -> Key {
    Key { glyph, ppem: 15f32.to_bits(), kind: Kind::Subpixels { rows: 16, bias: 5 }, bold: false, cell: (14, 4), fitted_face: true }
}

fn levels(left: i32) -> Levels {
    Levels { left, top: 3, width: 2, height: 1, full: 6, levels: vec![3, 6] }
}

#[test]
fn a_glyph_is_made_once_and_then_taken_from_its_face() {
    let drawn = Mutex::new(Drawn::default());
    let made = Cell::new(0);
    let make = || {
        made.set(made.get() + 1);
        Some(levels(1))
    };
    assert_eq!(get_or(&drawn, key(5), make), Some(levels(1)));
    assert_eq!(get_or(&drawn, key(5), make), Some(levels(1)));
    assert_eq!(made.get(), 1, "rasterised once");
    // A glyph without pixels (a space) is kept as none.
    let space = Cell::new(0);
    let none = || {
        space.set(space.get() + 1);
        None
    };
    assert_eq!(get_or(&drawn, key(3), none), None);
    assert_eq!(get_or(&drawn, key(3), none), None);
    assert_eq!(space.get(), 1);
}

#[test]
fn each_thing_that_changes_the_pixels_keeps_its_own() {
    let drawn = Mutex::new(Drawn::default());
    let base = key(5);
    let others = [
        Key { glyph: 6, ..base },
        Key { ppem: 15.5f32.to_bits(), ..base },
        Key { ppem: 16f32.to_bits(), ..base },
        Key { kind: Kind::Subpixels { rows: 1, bias: 5 }, ..base },
        Key { kind: Kind::Subpixels { rows: 16, bias: 6 }, ..base },
        Key { kind: Kind::Pixels { parts: 4, fit: true }, ..base },
        Key { kind: Kind::Pixels { parts: 4, fit: false }, ..base },
        Key { kind: Kind::Pixels { parts: 1, fit: false }, ..base },
        Key { bold: true, ..base },
        Key { cell: (13, 4), ..base },
        Key { cell: (14, 3), ..base },
        Key { fitted_face: false, ..base },
    ];
    get_or(&drawn, base, || Some(levels(0)));
    for (i, other) in others.iter().enumerate() {
        assert_eq!(get_or(&drawn, *other, || Some(levels(i as i32 + 1))), Some(levels(i as i32 + 1)), "{other:?}");
    }
    assert_eq!(get_or(&drawn, base, || panic!("kept")), Some(levels(0)));
    assert_eq!(drawn.lock().unwrap().len(), others.len() + 1);
}

#[test]
fn a_face_keeps_a_bounded_number_of_glyphs() {
    let mut drawn = Drawn::default();
    for g in 0..MOST as u16 {
        drawn.keep(key(g), None);
    }
    assert_eq!(drawn.len(), MOST);
    drawn.keep(key(MOST as u16), None);
    assert_eq!(drawn.len(), 1, "let go and started again");
}

#[test]
fn only_upright_plain_fonts_are_kept() {
    assert!(cacheable(0.0, 1.0, false, false, false));
    assert!(!cacheable(0.5, 1.0, false, false, false), "turned");
    assert!(!cacheable(0.0, 1.5, false, false, false), "a LOGFONT width");
    assert!(!cacheable(0.0, 1.0, true, false, false), "stretched on the device");
    assert!(!cacheable(0.0, 1.0, false, true, false), "slanted");
    assert!(!cacheable(0.0, 1.0, false, false, true), "CLEARTYPE_NATURAL_QUALITY");
}

/// Through a font: drawn the second time from the face, the same pixels
/// as rasterised now; made bold or cut at another cell, its own.
#[test]
fn a_fonts_glyphs_drawn_again_are_the_ones_rasterised() {
    let db = fonts::db();
    let state = State::default();
    let lf = LogFont { height: -15, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 1, pitch: 0, quality: 5, orientation: 0, out_precision: 0, clip_precision: 0, face: b"Segoe UI".to_vec() };
    let Some(mut font) = Font::realize_in(db, &state, &lf) else { return };
    let cell = font.device_cell();
    for c in ['H', 'e', 'g', ' '] {
        let g = font.glyph(c as u32);
        let made = (font.subpixels_made(g, cell, subpixel::ROWS, subpixel::BIAS), font.pixels_made(g, 4, cell, true));
        for _ in 0..2 {
            assert_eq!(font.subpixels(g, cell), made.0.clone().filter(|_| font.subpixel), "{c}");
            assert_eq!(font.drawn_pixels(g, 4, cell), made.1, "{c}");
        }
    }
    let g = font.glyph('H' as u32);
    let regular = font.drawn_pixels(g, 4, cell);
    font.bold = true;
    assert_eq!(font.drawn_pixels(g, 4, cell), font.pixels_made(g, 4, cell, true));
    assert_ne!(font.drawn_pixels(g, 4, cell), regular, "made bold: a pixel wider");
    font.bold = false;
    let cut = (cell.0 - 4, cell.1);
    assert_eq!(font.drawn_pixels(g, 4, cut), font.pixels_made(g, 4, cut, true));
}
