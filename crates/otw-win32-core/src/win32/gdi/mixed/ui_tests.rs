//! #1989: OTW's own text (captions, `FaceLine`) and the stand-ins for
//! fonts that are TrueType on Windows draw cp1252's punctuation as that
//! font does: a byte the bitmap face draws as its default character
//! (MS Sans Serif's bar at 0x95, U+2022) comes from TrueType; Windows'
//! raster fonts keep the bar.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The LOGFONT `FaceLine` lays OTW's own text out with: no face name, so
/// no raster font on Windows.
fn ui_logfont(face: &FontFace) -> LogFont {
    LogFont { height: face.height, width: 0, escapement: 0, weight: if face.bold { 700 } else { 400 }, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: Vec::new() }
}

/// cp1252's characters at 0x80-0x9F (the undefined five left out).
const PUNCTUATION: [(u32, u8); 27] = [
    (0x20AC, 0x80), (0x201A, 0x82), (0x0192, 0x83), (0x201E, 0x84), (0x2026, 0x85), (0x2020, 0x86), (0x2021, 0x87), (0x02C6, 0x88), (0x2030, 0x89),
    (0x0160, 0x8A), (0x2039, 0x8B), (0x0152, 0x8C), (0x017D, 0x8E), (0x2018, 0x91), (0x2019, 0x92), (0x201C, 0x93), (0x201D, 0x94), (0x2022, 0x95),
    (0x2013, 0x96), (0x2014, 0x97), (0x02DC, 0x98), (0x2122, 0x99), (0x0161, 0x9A), (0x203A, 0x9B), (0x0153, 0x9C), (0x017E, 0x9E), (0x0178, 0x9F),
];

fn is_default(face: &FontFace, byte: u8) -> bool {
    let (glyph, default) = (face.glyph(byte), face.default_glyph());
    glyph.advance == default.advance && glyph.bits == default.bits
}

#[test]
fn ui_text_draws_no_cp1252_punctuation_as_the_default_bar() {
    for bold in [false, true] {
        for cell in [11, 13, 16, 20, 24, 32] {
            let face = gfx::pick_face(cell, bold);
            let ui = ui_logfont(face);
            // (The bar is the 13, 24 and 32's 0x95; the 16 and 20's 0x83,
            // 0x88, 0x95 and 0x98: ƒ, ˆ, • and ˜; none of the 11's.)
            let bars: Vec<u8> = PUNCTUATION.iter().map(|&(_, b)| b).filter(|&b| is_default(face, b)).collect();
            let expected: &[u8] = match face.height {
                11 => &[],
                16 | 20 => &[0x83, 0x88, 0x95, 0x98],
                _ => &[0x95],
            };
            assert_eq!(bars, expected, "{} {bold}", face.height);
            for (code, byte) in PUNCTUATION {
                assert_eq!(bitmap_byte(code), Some(byte));
                assert!(face.glyph(byte).bits.iter().any(|&b| b != 0), "{cell} {bold}: {byte:#x} has ink");
                // The face's own glyph, or TrueType's: never the bar.
                assert_eq!(face_byte(face, &ui, code), (!is_default(face, byte)).then_some(byte), "{cell} {bold}: {byte:#x}");
            }
            // (MS Sans Serif's 0x95 is its default character on Windows,
            // `gfx::default_glyph`, in every face but the 11's dot.)
            assert_eq!(face_byte(face, &ui, 0x2022).is_none(), face.height != 11, "{}", face.height);
        }
    }
}

#[test]
fn a_byte_the_face_draws_as_its_default_comes_from_truetype_in_a_truetype_font() {
    let face = gfx::pick_face(16, false);
    let ui = ui_logfont(face);
    let shell = LogFont::named(b"MS Shell Dlg", 16, 400);
    let raster = LogFont::named(b"MS Sans Serif", 16, 400);
    assert!(!ui.raster() && !shell.raster() && raster.raster());
    for (code, byte) in PUNCTUATION {
        let truetype = (!is_default(face, byte)).then_some(byte);
        assert!(code != 0x2022 || truetype.is_none());
        assert_eq!(face_byte(face, &ui, code), truetype, "{code:#x}");
        assert_eq!(face_byte(face, &shell, code), truetype, "{code:#x}");
        assert_eq!(face_byte(face, &raster, code), Some(byte), "{code:#x}: a raster font's bar");
    }
    assert_eq!(face_byte(face, &ui, 'A' as u32), Some(b'A'));
    assert_eq!(face_byte(face, &ui, 0x017B), None);
    // The System face draws most of 0x80-0x9F as its default character:
    // all of those from TrueType, its single quotes its own.
    let system = gfx::system_face();
    let ui = ui_logfont(system);
    for (code, byte) in PUNCTUATION {
        let lacks = gfx::default_glyph::SYSTEM_LACKS.contains(&byte);
        assert_eq!(face_byte(system, &ui, code).is_none(), lacks, "{code:#x}");
    }
    assert_eq!(face_byte(system, &LogFont::named(b"System", 16, 700), 0x2022), Some(0x95));
}

/// GetCharWidth32W and GetTextExtentPoint32W of U+2022 on a memory DC
/// with the font `face` at lfHeight 16 (made by CreateFontIndirectA).
fn bullet_widths(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, face: &[u8]) -> (i32, i32) {
    use crate::kernel::pe::ImportName;
    let gdi = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
    };
    let mut logfont = vec![0u8; 60];
    logfont[0..4].copy_from_slice(&16i32.to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[28..28 + face.len()].copy_from_slice(face);
    let _ = memory.write_bytes(0x200, &logfont);
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(memory, "CreateCompatibleDC", &[screen]);
    let font = gdi(memory, "CreateFontIndirectA", &[0x200]);
    gdi(memory, "SelectObject", &[hdc, font]);
    let _ = memory.write_bytes(0x300, &[0x22, 0x20, 0, 0]);
    assert_eq!(gdi(memory, "GetTextExtentPoint32W", &[hdc, 0x300, 1, 0x400]), 1);
    assert_eq!(gdi(memory, "GetCharWidth32W", &[hdc, 0x2022, 0x2022, 0x410]), 1);
    let read = |memory: &mut crate::win32::nt6::testing::Sparse, va: u32| i32::from_le_bytes(memory.read_bytes(va, 4).unwrap().try_into().unwrap());
    (read(memory, 0x410), read(memory, 0x400))
}

#[test]
fn a_stand_ins_bullet_is_measured_as_truetypes_and_a_raster_fonts_as_its_bar() {
    if crate::win32::fonts::db().family_index(FIRST).is_none() {
        eprintln!("skipping: no DejaVu Sans");
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let face = gfx::pick_face(16, false);
    // MS Sans Serif, a raster font: the bar's width, the face's 0x95.
    assert_eq!(bullet_widths(&ctx, &mut memory, b"MS Sans Serif"), (face.advance(0x95), face.advance(0x95)));
    // MS Shell Dlg, TrueType: its own bullet (its cell of 16 is the em of
    // 13, width1377.c round 1261), alike both ways.
    assert_eq!(bullet_widths(&ctx, &mut memory, b"MS Shell Dlg"), (7, 7));
    // A bitmap face in a font that is TrueType on Windows (OTW's own
    // text): the linked bullet.
    let shared = ctx.shared.borrow();
    let linked = layout_in(&shared, face, &ui_logfont(face), 0, &[0x2022]);
    assert!(matches!(linked.pieces[0], Piece::Outline { .. }));
}

#[test]
fn a_captions_bullet_is_truetypes_and_measured_as_drawn() {
    if crate::win32::fonts::db().family_index(FIRST).is_none() {
        eprintln!("skipping: no DejaVu Sans");
        return;
    }
    let ctx = ApiContext::default();
    let units: Vec<u16> = "untitled \u{2022} - Sublime Text".encode_utf16().collect();
    let bullet = 9;
    for bold in [false, true] {
        let face = gfx::pick_face(16, bold);
        let mixed = layout(&ctx, face, &ui_logfont(face), 0, &units);
        let Piece::Outline { font, glyph } = mixed.pieces[bullet] else { panic!("the bullet from TrueType: {:?}", mixed.pieces[bullet]) };
        assert_eq!(mixed.fonts[font].face.family, FIRST);
        assert_eq!(glyph, mixed.fonts[font].glyph(0x2022));
        assert_eq!(mixed.advances[bullet], mixed.fonts[font].advance(glyph));
        // Every other character the face's own.
        for (k, piece) in mixed.pieces.iter().enumerate().filter(|&(k, _)| k != bullet) {
            assert_eq!(*piece, Piece::Bitmap(units[k] as u8), "{k}");
        }
        // In OTW's own text the same (a caption's `FaceLine`).
        let shared = ctx.shared.borrow();
        let line = layout_in(&shared, face, &ui_logfont(face), 0, &units);
        assert_eq!((line.pieces, line.advances), (mixed.pieces.clone(), mixed.advances.clone()));
        // A raster font keeps the face's bar.
        let raster = layout(&ctx, face, &LogFont::named(b"MS Sans Serif", 16, if bold { 700 } else { 400 }), 0, &units);
        assert_eq!(raster.pieces[bullet], Piece::Bitmap(0x95));
    }
}
