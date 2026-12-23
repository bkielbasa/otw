//! `fixed_face` (#1455): a fixed-pitch strike's glyphs, OTW's own fitted
//! into Windows' cell.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const fn strike(cell: i32, ascent: i32, advance: i32, heavy: bool, default: Default, lacks_high: bool) -> FixedStrike {
    FixedStrike { cell, ascent, advance, heavy, default, lacks_high }
}

const BOX: Default = Default::Filled(Ink { advance: 9, left: 3, top: 3, right: 6, bottom: 13 });

fn ink(face: &FontFace, byte: u8) -> Option<[i32; 4]> {
    let mut found: Option<[i32; 4]> = None;
    for y in 0..face.height {
        for x in 0..face.advance(byte) {
            if face.pixel(byte, x, y) {
                let [l, t, r, b] = found.unwrap_or([x, y, x + 1, y + 1]);
                found = Some([l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)]);
            }
        }
    }
    found
}

/// Every character of a strike is its one advance, the cell its height
/// and ascent; bold a column wider, the average one more; a strike bold
/// of its own is never emboldened.
#[test]
fn every_character_is_the_strikes_width() {
    let courier = strike(16, 13, 9, false, BOX, true);
    for (bold, advance) in [(false, 9), (true, 10)] {
        let face = fixed_face(courier, bold);
        assert_eq!((face.height, face.ascent, face.average, face.bold, face.heavy), (16, 13, advance, bold, false));
        assert!((32..=255u8).all(|b| face.advance(b) == advance), "bold {bold}");
        assert_eq!(face.max_width(), advance);
    }
    let heavy = strike(8, 7, 6, true, Default::Byte(b'`'), false);
    let face = fixed_face(heavy, true);
    assert_eq!((face.bold, face.heavy, face.average, face.overhang()), (false, true, 6, 0));
    assert!(core::ptr::eq(face, fixed_face(heavy, false)));
}

/// The default character (`FontFace::default_glyph`, its own slot) is
/// the strike's: its ink box filled (a column wider bold), or the glyph
/// of its own byte; where the strike lacks the high bytes, 0x7F-0x9F's
/// (as `default_glyph::SYSTEM_LACKS`) are it too, 0x91 and 0x92 not; the
/// five undefined bytes draw nothing at its width (#1513).
#[test]
fn the_default_character_is_the_strikes() {
    let face = fixed_face(strike(16, 13, 9, false, BOX, true), false);
    assert_eq!(ink(&face.as_default(), 0x81), Some([3, 3, 6, 13]));
    assert_eq!(ink(&fixed_face(strike(16, 13, 9, false, BOX, true), true).as_default(), 0x81), Some([3, 3, 7, 13]));
    for byte in LACKS_HIGH {
        assert_eq!(face.glyph(byte).bits, face.default_glyph().bits, "{byte:#x}");
    }
    assert_ne!(face.glyph(0x91).bits, face.default_glyph().bits);
    for byte in UNDEFINED {
        assert_eq!((ink(face, byte), face.advance(byte)), (None, 9), "{byte:#x}");
    }
    let at = fixed_face(strike(25, 20, 15, false, Default::Byte(b'@'), false), false);
    assert_eq!(at.default_glyph().bits, at.glyph(b'@').bits);
    assert_ne!(at.glyph(0x93).bits, at.default_glyph().bits);
    assert_eq!(ink(at, 0x81), None);
    let blank = fixed_face(strike(12, 10, 8, false, Default::Byte(b' '), false), false);
    assert_eq!(ink(&blank.as_default(), 0x81), None);
    // (No symbols: they draw as the space.)
    let symbol = *crate::win32::unicode::SYMBOL_BYTES.start();
    assert_eq!(face.glyph(symbol).bits, face.glyph(b' ').bits);
}

/// Where OTW has a face of the strike's cell and ascent its glyphs are
/// that face's, each one's ink centred in the advance where it fits, and
/// squeezed into it where it is wider; the source is the face nearest the
/// cell, the taller of two as near.
#[test]
fn the_glyphs_are_otws_own_fitted_into_the_cell() {
    let from = source(13);
    assert_eq!(from.height, 13);
    let face = fixed_face(strike(13, from.ascent, 8, false, BOX, false), false);
    let mut centred = 0;
    for byte in (33..=126u8).chain(0xC0..=0xFF) {
        let Some([l, _, r, _]) = ink(from, byte) else { continue };
        let width = r - l;
        if width > 8 {
            // ('W', 'M' and their like: squeezed into the cell's columns.)
            assert!(ink(face, byte).is_some_and(|[fl, _, fr, _]| fl == 0 && fr == 8), "{}", byte as char);
            continue;
        }
        let shift = (8 - width) / 2 - l;
        for y in 0..13 {
            for x in 0..8 {
                assert_eq!(face.pixel(byte, x, y), from.pixel(byte, x - shift, y), "{} at {x} {y}", byte as char);
            }
        }
        centred += 1;
    }
    assert!(centred > 150, "{centred}");
    assert_eq!([source(6).height, source(8).height, source(12).height, source(15).height, source(18).height, source(25).height], [11, 11, 13, 16, 20, 24]);
    // A cell under the source's: the baselines meet, the ink inside it.
    let small = fixed_face(strike(8, 7, 6, true, Default::Byte(b'`'), false), false);
    let h = ink(small, b'H').unwrap();
    assert!(h[3] <= 7 && h[2] <= 6, "{h:?}");
    assert!(ink(small, b'g').unwrap()[3] > 7);
}
