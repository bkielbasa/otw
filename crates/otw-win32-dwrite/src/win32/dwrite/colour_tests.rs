//! Tests of colour glyphs (#369): palettes, colour glyph runs and glyph image data.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::wide32_tests::{OK, call32};
use super::loader_tests::committed_font;
use super::face_tests::{face_of, x64_call};
use crate::win32::nt6::testing::Sparse;

// ── Colour glyphs, font resources and face references (#369) ──

/// A font with these tables added to its directory (offsets moved,
/// checksums left: nothing reads them).
fn with_tables(font: &[u8], extra: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let count = be16(font, 4) as usize;
    let shift = (16 * extra.len()) as u32;
    let mut out = font[..12].to_vec();
    out[4..6].copy_from_slice(&((count + extra.len()) as u16).to_be_bytes());
    for i in 0..count {
        let record = &font[12 + i * 16..28 + i * 16];
        out.extend(&record[..8]);
        out.extend((be32(record, 8) + shift).to_be_bytes());
        out.extend(&record[12..]);
    }
    let mut end = (font.len() as u32 + shift).next_multiple_of(4);
    let mut tables = Vec::new();
    for (tag, table) in extra {
        out.extend(tag.as_slice());
        out.extend(0u32.to_be_bytes());
        out.extend(end.to_be_bytes());
        out.extend((table.len() as u32).to_be_bytes());
        tables.extend(table);
        tables.resize(tables.len().next_multiple_of(4), 0);
        end += table.len().next_multiple_of(4) as u32;
    }
    out.extend(&font[12 + count * 16..]);
    out.resize(out.len().next_multiple_of(4), 0);
    out.extend(tables);
    out
}

const RED: [u8; 4] = [255, 0, 0, 255];
const TEAL: [u8; 4] = [0, 128, 128, 102];

/// Caladea Regular made a colour font: 'A' is 'B' in entry 0 under
/// 'C' in the text's colour, 'D' is 'E' in entry 1; two palettes of
/// two entries.
fn colour_face<M: GuestMemory>(ctx: &ApiContext, m: &mut M, svg: Option<Vec<u8>>) -> (u64, std::sync::Arc<fonts::FaceData>, [u16; 5]) {
    let font = committed_font("Caladea-Regular.ttf");
    let plain = fonts::FaceData::parse(std::sync::Arc::new(font.clone()), 0);
    let g = ['A', 'B', 'C', 'D', 'E'].map(|c| plain.glyph_index(c as u32));
    assert!(g[0] < g[3], "base glyphs sorted");
    let colr = colr::tests::colr(&[(g[0], &[(g[1], 0), (g[2], colr::FOREGROUND)]), (g[3], &[(g[4], 1)])]);
    let cpal = colr::tests::cpal(&[&[RED, TEAL], &[[0, 0, 255, 255], [0, 255, 0, 255]]]);
    let mut extra = vec![(b"COLR", colr), (b"CPAL", cpal)];
    if let Some(svg) = svg {
        extra.push((b"SVG ", svg));
    }
    let bytes = std::sync::Arc::new(with_tables(&font, &extra));
    let set = add_set(ctx, vec![("COLOUR.TTF".into(), bytes.clone(), Origin::Local)]);
    (u64::from(face_object(ctx, m, set, 0, 0)), std::sync::Arc::new(fonts::FaceData::parse(bytes, 0)), g)
}

#[test]
fn a_colour_face_has_its_palettes_and_says_which_glyphs_have_layers() {
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (face, _, g) = colour_face(&ctx, &mut m, None);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_IsColorFont", &[face]), 1);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetColorPaletteCount", &[face]), 2);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetPaletteEntryCount", &[face]), 2);
    // (palette, first, count, &DWRITE_COLOR_F)
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetPaletteEntries", &[face, 0, 0, 2, 0x100]), S_OK);
    let entry = |m: &mut Sparse, at: u32| (0..4).map(|i| f32::from_bits(m.read_u32(at + i * 4).unwrap())).collect::<Vec<_>>();
    assert_eq!(entry(&mut m, 0x100), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(entry(&mut m, 0x110), [0.0, 128.0 / 255.0, 128.0 / 255.0, 0.4]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetPaletteEntries", &[face, 1, 1, 1, 0x200]), S_OK);
    assert_eq!(entry(&mut m, 0x200), [0.0, 1.0, 0.0, 1.0]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetPaletteEntries", &[face, 2, 0, 1, 0x200]), DWRITE_E_NOCOLOR, "no such palette");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetPaletteEntries", &[face, 0, 1, 2, 0x200]), E_INVALIDARG, "past the entries");
    // TrueType outlines and COLR layers; per glyph, layers only where
    // they are.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageFormats", &[face]), 1 | 4);
    for (glyph, formats) in [(g[0], 5), (g[1], 1), (g[3], 5)] {
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageFormatsOfGlyph", &[face, u64::from(glyph), 0, 100, 0x300]), S_OK);
        assert_eq!(m.read_u32(0x300), Some(formats), "glyph {glyph}");
    }
}

/// A DWRITE_GLYPH_RUN of `face` at `at` for pointers of `ps` bytes:
/// its glyphs, advances and offsets after it.
fn glyph_run<M: GuestMemory>(m: &mut M, ps: u32, at: u32, face: u64, em: f32, glyphs: &[u16], advances: &[f32], rtl: bool) {
    let n = glyphs.len() as u32;
    let (indices, adv) = (at + 0x100, at + 0x200);
    let _ = m.write_bytes(indices, &glyphs.iter().flat_map(|g| g.to_le_bytes()).collect::<Vec<u8>>());
    let _ = m.write_bytes(adv, &advances.iter().flat_map(|a| a.to_le_bytes()).collect::<Vec<u8>>());
    let _ = m.write_bytes(at, &vec![0; glyph_run_size(ps) as usize]);
    let _ = m.write_ptr(at, face);
    let _ = m.write_u32(at + ps, em.to_bits());
    let _ = m.write_u32(at + ps + 4, n);
    let _ = m.write_ptr(at + ps + 8, u64::from(indices));
    let _ = m.write_ptr(at + 2 * ps + 8, if advances.is_empty() { 0 } else { u64::from(adv) });
    let _ = m.write_u32(at + 4 * ps + 12, u32::from(rtl));
}

/// A DWRITE_COLOR_GLYPH_RUN1 as a program reads it: glyphs, advances,
/// origin, colour, palette entry, format, measuring mode.
#[derive(Debug, PartialEq)]
struct ColourRun {
    glyphs: Vec<u16>,
    advances: Vec<f32>,
    origin: (f32, f32),
    colour: [f32; 4],
    entry: u16,
    format: u32,
    measuring: u32,
}

fn read_colour_run<M: GuestMemory>(m: &mut M, ps: u32, at: u32, face: u64) -> ColourRun {
    assert_eq!(m.read_ptr(at), Some(face), "the original run's face");
    let n = m.read_u32(at + ps + 4).unwrap() as usize;
    let indices = m.read_ptr(at + ps + 8).unwrap() as u32;
    let advances = m.read_ptr(at + 2 * ps + 8).unwrap() as u32;
    let f = |m: &mut M, a: u32| f32::from_bits(m.read_u32(a).unwrap());
    let g = at + glyph_run_size(ps);
    assert_eq!(m.read_ptr(g), Some(0), "no description");
    let base = colour_run_base(ps);
    ColourRun {
        glyphs: m.read_bytes(indices, n * 2).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect(),
        advances: (0..n as u32).map(|i| f(m, advances + 4 * i)).collect(),
        origin: (f(m, g + ps), f(m, g + ps + 4)),
        colour: [0, 1, 2, 3].map(|i| f(m, g + ps + 8 + 4 * i)),
        entry: m.read_bytes(g + ps + 24, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap(),
        format: m.read_u32(at + base).unwrap(),
        measuring: m.read_u32(at + base + 4).unwrap(),
    }
}

#[test]
fn colour_run_structures_are_laid_out_as_windows_has_them() {
    // DWRITE_COLOR_GLYPH_RUN1's x64 _pad after paletteIndex (mingw's
    // dwrite_3.idl): the format at 88; on x86 at 64.
    assert_eq!((glyph_run_size(8), colour_run_base(8), colour_run_size(8)), (48, 88, 96));
    assert_eq!((glyph_run_size(4), colour_run_base(4), colour_run_size(4)), (32, 64, 72));
}

/// A 64-bit program's memory and its XMM registers.
struct Floats {
    m: Sparse,
    xmm: [u64; 4],
}

impl GuestMemory for Floats {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.xmm[index]
    }
}

#[test]
fn a_run_with_colour_glyphs_becomes_its_plain_glyphs_then_each_layer() {
    let (ctx, m) = crate::win32::nt6::testing::x64();
    let mut m = Floats { m, xmm: [0; 4] };
    let x64_call = |ctx: &ApiContext, m: &mut Floats, name: &str, args: &[u64]| super::call(ctx, m, name, args).and_then(|o| o.wide).unwrap();
    let (face, _, g) = colour_face(&ctx, &mut m, None);
    assert_eq!(x64_call(&ctx, &mut m, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
    let factory = m.read_u64(0x100).unwrap();
    // 'E', 'A' (colour), 'B', at (100, 50): the FLOATs in XMM1, XMM2.
    glyph_run(&mut m, 8, 0x1000, face, 20.0, &[g[4], g[0], g[1]], &[10.0, 12.0, 9.0], false);
    m.xmm[1] = u64::from(100.0f32.to_bits());
    m.xmm[2] = u64::from(50.0f32.to_bits());
    // (x, y, run, description, measuring, transform, palette, &enum)
    assert_eq!(x64_call(&ctx, &mut m, "DW_Factory_TranslateColorGlyphRun", &[factory, 0, 0, 0x1000, 0, 1, 0, 0, 0x180]), S_OK);
    let runs = m.read_u64(0x180).unwrap();
    let _ = m.write_bytes(0x200, &guid_bytes("7c5f86da-c7a1-4f05-b8e1-55a179fe5a35"));
    assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_QueryInterface", &[runs, 0x200, 0x208]), S_OK, "an IDWriteColorGlyphRunEnumerator1");
    assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun", &[runs, 0x210]), E_NOT_VALID_STATE, "before MoveNext");
    let mut got = Vec::new();
    loop {
        assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_MoveNext", &[runs, 0x218]), S_OK);
        if m.read_u32(0x218) == Some(0) {
            break;
        }
        assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun1", &[runs, 0x210]), S_OK);
        let at = m.read_u64(0x210).unwrap() as u32;
        assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun", &[runs, 0x220]), S_OK);
        assert_eq!(m.read_u64(0x220), Some(u64::from(at)), "the same run for both");
        got.push(read_colour_run(&mut m, 8, at, face));
    }
    let red = [1.0, 0.0, 0.0, 1.0];
    assert_eq!(
        got,
        [
            // The plain glyphs, E taking A's advance to keep B's place.
            ColourRun { glyphs: vec![g[4], g[1]], advances: vec![22.0, 9.0], origin: (100.0, 50.0), colour: [0.0; 4], entry: 0xFFFF, format: 1, measuring: 1 },
            ColourRun { glyphs: vec![g[1]], advances: vec![12.0], origin: (110.0, 50.0), colour: red, entry: 0, format: 4, measuring: 1 },
            ColourRun { glyphs: vec![g[2]], advances: vec![12.0], origin: (110.0, 50.0), colour: [0.0; 4], entry: 0xFFFF, format: 4, measuring: 1 },
        ]
    );
    assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_MoveNext", &[runs, 0x218]), S_OK);
    assert_eq!(m.read_u32(0x218), Some(0), "still at the end");
    assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun", &[runs, 0x210]), E_NOT_VALID_STATE);
    // The second palette; no advances given: the design ones at 20.
    glyph_run(&mut m, 8, 0x1000, face, 20.0, &[g[0], g[3]], &[], false);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Factory_TranslateColorGlyphRun", &[factory, 0, 0, 0x1000, 0, 0, 0, 1, 0x188]), S_OK);
    let second = m.read_u64(0x188).unwrap();
    let set = ctx.shared.borrow().ext.get::<State>().objects[&(face as u32)].2;
    let data = face_data(&ctx, &db_of(&ctx, set), 0);
    let a_advance = data.glyph_metrics(g[0])[1] as f32 * 20.0 / f32::from(data.units_per_em);
    let mut origins = Vec::new();
    while x64_call(&ctx, &mut m, "DW_ColorRuns_MoveNext", &[second, 0x218]) == S_OK && m.read_u32(0x218) == Some(1) {
        x64_call(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun", &[second, 0x210]);
        let at = m.read_u64(0x210).unwrap() as u32;
        let run = read_colour_run(&mut m, 8, at, face);
        origins.push((run.glyphs[0], run.origin.0, run.colour));
    }
    let blue = [0.0, 0.0, 1.0, 1.0];
    assert_eq!(origins, [(g[1], 100.0, blue), (g[2], 100.0, [0.0; 4]), (g[4], 100.0 + a_advance, [0.0, 1.0, 0.0, 1.0])]);
    // Released for the last time: its runs go.
    let used = ctx.shared.borrow().heap.blocks().len();
    assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_Release", &[second]), 0);
    assert_eq!(ctx.shared.borrow().heap.blocks().len(), used - 2, "the runs and the object");
    assert!(object_in(&ctx, second).is_none());
    // Kept while a reference is left.
    assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_AddRef", &[runs]), 2);
    assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_Release", &[runs]), 1);
    assert!(object_in(&ctx, runs).is_some());
}

#[test]
fn a_run_without_colour_glyphs_or_of_a_plain_font_is_nocolor() {
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (face, _, g) = colour_face(&ctx, &mut m, None);
    let (plain, _) = face_of(&ctx, &mut m, "Caladea-Regular.ttf");
    assert_eq!(x64_call(&ctx, &mut m, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
    let factory = m.read_u64(0x100).unwrap();
    let translate = |m: &mut Sparse, palette: u64| {
        let _ = m.write_u64(0x180, 0xEE);
        let hr = x64_call(&ctx, m, "DW_Factory_TranslateColorGlyphRun", &[factory, 0, 0, 0x1000, 0, 0, 0, palette, 0x180]);
        (hr, m.read_u64(0x180))
    };
    glyph_run(&mut m, 8, 0x1000, face, 20.0, &[g[1], g[2]], &[1.0, 1.0], false);
    assert_eq!(translate(&mut m, 0), (DWRITE_E_NOCOLOR, Some(0)));
    glyph_run(&mut m, 8, 0x1000, plain, 20.0, &[g[0]], &[1.0], false);
    assert_eq!(translate(&mut m, 0), (DWRITE_E_NOCOLOR, Some(0)));
    glyph_run(&mut m, 8, 0x1000, face, 20.0, &[g[0]], &[1.0], false);
    assert_eq!(translate(&mut m, 2), (E_INVALIDARG, Some(0)), "no third palette");
}

#[test]
fn a_32_bit_program_translates_a_run_with_its_floats_in_slots() {
    assert_eq!(arg_count32("DW_Factory_TranslateColorGlyphRun"), Some(9));
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let (face, _, g) = colour_face(&ctx, &mut m, None);
    assert_eq!(call32(&ctx, &mut m, "DWriteCreateFactory", &[0, 0, 0x100]), (OK, 3));
    let factory = m.read_u32(0x100).unwrap();
    glyph_run(&mut m, 4, 0x1000, face, 16.0, &[g[0]], &[8.0], true);
    let (x, y) = (5.0f32.to_bits(), 7.0f32.to_bits());
    assert_eq!(call32(&ctx, &mut m, "DW_Factory_TranslateColorGlyphRun", &[factory, x, y, 0x1000, 0, 0, 0, 0, 0x180]), (OK, 9));
    let runs = m.read_u32(0x180).unwrap();
    assert_eq!(call32(&ctx, &mut m, "DW_ColorRuns_MoveNext", &[runs, 0x188]), (OK, 2));
    assert_eq!(call32(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun1", &[runs, 0x18C]), (OK, 2));
    let at = m.read_u32(0x18C).unwrap();
    let run = read_colour_run(&mut m, 4, at, u64::from(face as u32));
    assert_eq!(run, ColourRun { glyphs: vec![g[1]], advances: vec![8.0], origin: (5.0, 7.0), colour: [1.0, 0.0, 0.0, 1.0], entry: 0, format: 4, measuring: 0 });
    assert_eq!(m.read_u32(at + 28), Some(1), "the bidi level kept");
    assert_eq!(call32(&ctx, &mut m, "DW_ColorRuns_MoveNext", &[runs, 0x188]), (OK, 2));
    assert_eq!(call32(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun", &[runs, 0x18C]), (OK, 2));
    assert_eq!(m.read_u32(0x18C), Some(at + 72), "72 bytes a run");
}

#[test]
fn glyph_image_data_is_svg_or_bitmaps_only_and_empty_when_missing() {
    let doc = b"<svg xmlns='http://www.w3.org/2000/svg'/>";
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let plain = fonts::FaceData::parse(std::sync::Arc::new(committed_font("Caladea-Regular.ttf")), 0);
    let a = plain.glyph_index('A' as u32);
    let mut svg = vec![0, 0, 0, 0, 0, 10, 0, 0, 0, 0, 0, 1];
    svg.extend([a.to_be_bytes(), a.to_be_bytes()].concat());
    svg.extend(14u32.to_be_bytes());
    svg.extend((doc.len() as u32).to_be_bytes());
    svg.extend(doc);
    let (face, data, g) = colour_face(&ctx, &mut m, Some(svg));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageFormats", &[face]), 1 | 4 | 8);
    let image = |m: &mut Sparse, glyph: u16, format: u64| {
        let _ = m.write_bytes(0x400, &[0xEE; 72]);
        let _ = m.write_u64(0x480, 0xEE);
        x64_call(&ctx, m, "DW_Face_GetGlyphImageData", &[face, u64::from(glyph), 32, format, 0x400, 0x480])
    };
    // Outlines and layers are drawn, not handed out; one format at a time.
    for format in [1, 2, 4, 8 | 16, 0] {
        assert_eq!(image(&mut m, g[0], format), E_INVALIDARG, "{format}");
        assert_eq!((m.read_bytes(0x400, 64), m.read_u64(0x480)), (Some(vec![0; 64]), Some(0)));
    }
    // A format the glyph has not: empty data, no context.
    assert_eq!(image(&mut m, g[0], 16), S_OK);
    assert_eq!((m.read_bytes(0x400, 64), m.read_u64(0x480)), (Some(vec![0; 64]), Some(0)));
    assert_eq!(image(&mut m, g[1], 8), S_OK);
    assert_eq!(m.read_bytes(0x400, 64), Some(vec![0; 64]));
    // 'A's SVG document, in design units.
    assert_eq!(image(&mut m, g[0], 8), S_OK);
    let at = m.read_u64(0x400).unwrap() as u32;
    assert_eq!(m.read_bytes(at, doc.len()), Some(doc.to_vec()));
    let upem = u32::from(data.units_per_em);
    assert_eq!([0x408, 0x40C, 0x410, 0x414, 0x418].map(|a| m.read_u32(a).unwrap()), [doc.len() as u32, 0, upem, upem, upem]);
    assert_ne!(m.read_u64(0x480), Some(0), "a context to release");
    assert_eq!(m.read_bytes(0x440, 8), Some(vec![0xEE; 8]), "nothing past the 64 bytes");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_ReleaseGlyphImageData", &[face, at as u64]), 0);
    assert_eq!(image(&mut m, g[0], 8), S_OK);
    assert_eq!(m.read_u64(0x400), Some(u64::from(at)), "the same copy again");
}

/// Firefox's own colour emoji font, as OTW reads it: set
/// OTW_FIREFOX_DIR to Firefox's program folder.
#[test]
#[ignore = "needs Firefox's program folder (OTW_FIREFOX_DIR)"]
fn twemoji_mozilla_is_a_colour_font_whose_emoji_translate_to_layers() {
    let Some(dir) = std::env::var_os("OTW_FIREFOX_DIR") else { return };
    let bytes = std::fs::read(std::path::Path::new(&dir).join("fonts").join("TwemojiMozilla.ttf")).expect("TwemojiMozilla.ttf");
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let set = add_set(&ctx, vec![("TWEMOJIMOZILLA.TTF".into(), std::sync::Arc::new(bytes), Origin::Local)]);
    let face = u64::from(face_object(&ctx, &mut m, set, 0, 0));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_IsColorFont", &[face]), 1);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetColorPaletteCount", &[face]), 1);
    let entries = x64_call(&ctx, &mut m, "DW_Face_GetPaletteEntryCount", &[face]);
    assert!(entries > 100, "{entries} entries");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageFormats", &[face]), 1 | 4);
    // U+1F600 GRINNING FACE: its glyph and its layers.
    let _ = m.write_u32(0x100, 0x1F600);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphIndices", &[face, 0x100, 1, 0x110]), S_OK);
    let glyph = m.read_bytes(0x110, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap();
    assert_ne!(glyph, 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageFormatsOfGlyph", &[face, u64::from(glyph), 0, 100, 0x120]), S_OK);
    assert_eq!(m.read_u32(0x120), Some(1 | 4));
    assert_eq!(x64_call(&ctx, &mut m, "DWriteCreateFactory", &[0, 0, 0x130]), S_OK);
    let factory = m.read_u64(0x130).unwrap();
    glyph_run(&mut m, 8, 0x1000, face, 32.0, &[glyph], &[], false);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Factory_TranslateColorGlyphRun", &[factory, 0, 0, 0x1000, 0, 0, 0, 0, 0x140]), S_OK);
    let runs = m.read_u64(0x140).unwrap();
    let mut layers = Vec::new();
    while x64_call(&ctx, &mut m, "DW_ColorRuns_MoveNext", &[runs, 0x148]) == S_OK && m.read_u32(0x148) == Some(1) {
        x64_call(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun1", &[runs, 0x150]);
        let at = m.read_u64(0x150).unwrap() as u32;
        let run = read_colour_run(&mut m, 8, at, face);
        assert_eq!((run.format, run.glyphs.len()), (4, 1));
        assert!(run.entry == 0xFFFF || run.colour[3] > 0.0, "{run:?}");
        layers.push(run.glyphs[0]);
    }
    eprintln!("U+1F600: glyph {glyph}, layers {layers:?}");
    assert!(layers.len() >= 2, "{layers:?}");
}
