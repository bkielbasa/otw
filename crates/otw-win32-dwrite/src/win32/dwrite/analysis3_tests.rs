//! IDWriteFactory3's CreateGlyphRunAnalysis (#2894): cairo 1.18, which
//! GTK 3 and 4 programs draw their text with, asks it for each glyph and
//! stops the program without an answer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::wide32_tests::{call32, OK};
use super::*;
use crate::win32::nt6::testing::{x64, x86, High};

/// DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC and its downsampled form.
const NATURAL_SYMMETRIC: u64 = 5;
const DOWNSAMPLED: u64 = 7;
/// DWRITE_GRID_FIT_MODE_ENABLED, as cairo asks.
const GRID_FIT: u64 = 2;

fn face_with_an_h() -> (usize, u16) {
    let db = fonts::db();
    let face = (0..db.faces.len()).find(|&f| db.face_data(f).glyph_index(u32::from('H')) != 0).expect("a font with an H");
    (face, db.face_data(face).glyph_index(u32::from('H')))
}

#[test]
fn a_64_bit_programs_run_above_4_gib_is_analysed_as_the_older_method_does() {
    const RUN: u64 = 0x2_0000_4000;
    const OUT: u64 = 0x2_0000_5000;
    let (ctx, _) = x64();
    let mut m = High::new();
    let call = |m: &mut High, name: &str, args: &[u64]| super::call(&ctx, m, name, args).and_then(|o| o.wide).unwrap();
    let factory = u64::from(singleton(&ctx, &mut m, SYSTEM, Object::Factory));
    let (index, glyph) = face_with_an_h();
    let face = face_object(&ctx, &mut m, SYSTEM, index, 0);
    let _ = m.write_bytes_at(RUN, &u64::from(face).to_le_bytes());
    let _ = m.write_bytes_at(RUN + 8, &32.0f32.to_bits().to_le_bytes());
    let _ = m.write_bytes_at(RUN + 12, &1u32.to_le_bytes());
    let _ = m.write_bytes_at(RUN + 16, &(RUN + 0x40).to_le_bytes());
    let _ = m.write_bytes_at(RUN + 0x40, &glyph.to_le_bytes());
    let mut drawn = Vec::new();
    for (method, mode, antialias) in [
        ("DW_Factory_CreateGlyphRunAnalysis2", NATURAL_SYMMETRIC, 0),
        ("DW_Factory_CreateGlyphRunAnalysis3", NATURAL_SYMMETRIC, 0),
        ("DW_Factory_CreateGlyphRunAnalysis3", DOWNSAMPLED, 0),
        ("DW_Factory_CreateGlyphRunAnalysis3", NATURAL_SYMMETRIC, 1),
    ] {
        let _ = m.write_bytes_at(OUT, &[0; 8]);
        assert_eq!(call(&mut m, method, &[factory, RUN, 0, mode, 0, GRID_FIT, antialias, 0, 0, OUT]), S_OK, "{method} {mode}");
        let made = m.read_bytes_at(OUT, 8).unwrap();
        let object = u64::from_le_bytes(made.try_into().unwrap());
        let Some((Object::Analysis { rendered, aliased }, _)) = object_in(&ctx, object) else { panic!("{method}: no analysis") };
        assert_eq!(aliased, antialias == 1, "grayscale coverage is a 1x1 texture");
        drawn.push((rendered.left, rendered.top, rendered.right, rendered.bottom));
    }
    assert!(drawn[0].2 > drawn[0].0 && drawn[0].3 > drawn[0].1, "an H 32 DIPs high has ink: {:?}", drawn[0]);
    assert!(drawn.iter().all(|bounds| *bounds == drawn[0]), "{drawn:?}");
}

#[test]
fn a_32_bit_program_gets_the_analysis_too() {
    let (ctx, mut m) = x86();
    assert_eq!(call32(&ctx, &mut m, "DWriteCreateFactory", &[0, 0x50, 0x100]).0, OK);
    let factory = m.read_u32(0x100).unwrap();
    let (index, glyph) = face_with_an_h();
    let face = face_object(&ctx, &mut m, SYSTEM, index, 0);
    let _ = m.write_u32(0x300, face);
    let _ = m.write_u32(0x304, 32.0f32.to_bits());
    let _ = m.write_u32(0x308, 1);
    let _ = m.write_u32(0x30C, 0x340);
    let _ = m.write_bytes(0x340, &glyph.to_le_bytes());
    let args = [factory, 0x300, 0, NATURAL_SYMMETRIC as u32, 0, GRID_FIT as u32, 0, 0, 0, 0x200];
    assert_eq!(call32(&ctx, &mut m, "DW_Factory_CreateGlyphRunAnalysis3", &args), (OK, 10));
    let analysis = u64::from(m.read_u32(0x200).unwrap());
    assert!(matches!(object_in(&ctx, analysis), Some((Object::Analysis { aliased: false, .. }, _))));
}
