//! DirectWrite with a face of CFF outlines against Windows (#2443): the
//! sample font of otw-win32-core's `fonts::cff::build`, asked what
//! scripts/windows-oracle/cff2443.c asked Windows' DirectWrite (run
//! 52295464975, `testdata/cff2443-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::core_tests::Sink;
use super::face_tests::x64_call;
use super::loader_tests::{dw, factory_with_loaders, Given, Program, COLLECTION_LOADER};
use crate::win32::fonts::cff::build;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/cff2443-windows.txt");

/// The numbers of the kept lines that start with `dw KIND`.
fn lines(kind: &str) -> Vec<Vec<i64>> {
    WINDOWS
        .lines()
        .filter_map(|l| l.strip_prefix("dw ")?.strip_prefix(kind)?.strip_prefix(' '))
        .map(|rest| rest.split(' ').map(|v| v.parse::<i64>().or_else(|_| i64::from_str_radix(v, 16)).expect("a number")).collect())
        .collect()
}

/// A face of the sample font, in a set of its own.
fn sample_face(ctx: &ApiContext, m: &mut Sparse) -> u64 {
    let set = add_set(ctx, vec![("CFF2443.OTF".to_string(), std::sync::Arc::new(build::sample()), Origin::Local)]);
    u64::from(face_object(ctx, m, set, 0, 0))
}

#[test]
fn a_cff_face_says_its_type_metrics_glyphs_and_tables_as_windows() {
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let face = sample_face(&ctx, &mut m);
    // dw face TYPE ...: DWRITE_FONT_FACE_TYPE_CFF.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetType", &[face]) as i64, lines("face")[0][0]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphCount", &[face]) as i64, lines("face")[0][4]);
    // DWRITE_FONT_METRICS: ten 16-bit numbers.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetMetrics", &[face, 0x200]), S_OK);
    let bytes = m.read_bytes(0x200, 20).unwrap();
    let signed = [false, false, false, true, false, false, true, false, true, false];
    let ours: Vec<i64> = bytes.chunks(2).zip(signed).map(|(c, s)| if s { i64::from(i16::from_le_bytes([c[0], c[1]])) } else { i64::from(u16::from_le_bytes([c[0], c[1]])) }).collect();
    assert_eq!(ours, lines("metrics")[0]);
    // The glyphs of A B C D Á ´ space and Z (which it lacks).
    let codes: Vec<u8> = [65u32, 66, 67, 68, 193, 180, 32, 90].iter().flat_map(|c| c.to_le_bytes()).collect();
    let _ = m.write_bytes(0x300, &codes);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphIndices", &[face, 0x300, 8, 0x340]), S_OK);
    let glyphs: Vec<i64> = m.read_bytes(0x340, 16).unwrap().chunks(2).map(|c| i64::from(u16::from_le_bytes([c[0], c[1]]))).collect();
    assert_eq!(glyphs, lines("glyphs")[0]);
    // The design metrics of each glyph: the box of its control points.
    // GetGdiCompatibleGlyphMetrics says the same for a CFF face.
    let indices: Vec<u8> = (0u16..8).flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes(0x400, &indices);
    for (kind, name, args) in [
        ("design", "DW_Face_GetDesignGlyphMetrics", vec![face, 0x400, 8, 0x500, 0]),
        ("gdi", "DW_Face_GetGdiCompatibleGlyphMetrics", vec![face, 0, 0, 0, 0, 0x400, 8, 0x500, 0]),
    ] {
        let _ = m.write_bytes(0x500, &[0xEE; 8 * 28]);
        assert_eq!(x64_call(&ctx, &mut m, name, &args), S_OK);
        let bytes = m.read_bytes(0x500, 8 * 28).unwrap();
        for line in lines(kind) {
            let at = line[0] as usize * 28;
            let ours: Vec<i64> = bytes[at..at + 28].chunks(4).map(|c| i64::from(i32::from_le_bytes([c[0], c[1], c[2], c[3]]))).collect();
            assert_eq!(ours, line[1..], "{kind} metrics of glyph {}", line[0]);
        }
    }
    // dw table TAG HR EXISTS SIZE: the `CFF ` table whole, no `glyf`.
    for mut line in lines("table") {
        // (The tag is printed in hexadecimal.)
        line[0] = i64::from_str_radix(&line[0].to_string(), 16).unwrap();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_TryGetFontTable", &[face, line[0] as u64, 0x600, 0x608, 0x610, 0x618]), S_OK);
        assert_eq!(i64::from(m.read_u32(0x618).unwrap()), line[2], "table {:08x} exists", line[0]);
        assert_eq!(i64::from(m.read_u32(0x608).unwrap()), line[3], "table {:08x}'s size", line[0]);
    }
}

/// A sink's memory with the em size in XMM1 (as `variable_tests`').
struct EmSink(Sink, f32);

impl GuestMemory for EmSink {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn xmm(&mut self, index: usize) -> u64 {
        if index == 1 { u64::from(self.1.to_bits()) } else { 0 }
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.0.call_guest_wide(func, args)
    }
}

#[test]
fn a_cff_glyphs_outline_is_its_own_lines_and_cubics_in_the_fonts_order() {
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let face = sample_face(&ctx, &mut m);
    let mut sink = EmSink(Sink { memory: m, calls: Vec::new() }, 1000.0);
    let (object, table) = (0x5000u32, 0x6000u32);
    let _ = sink.write_bytes(object, &(table as u64).to_le_bytes());
    for slot in 0..10u32 {
        let _ = sink.write_bytes(table + slot * 8, &(slot as u64).to_le_bytes());
    }
    // What the sink hears, as the probe prints it. (Windows hands over
    // one line or curve a call; OTW a run of them a call: the same
    // segments, printed one a line here.)
    let number = |bits: &[u8]| format!("{:.4}", f32::from_le_bytes([bits[0], bits[1], bits[2], bits[3]]) + 0.0);
    let mut ours = Vec::new();
    for glyph in 0u16..8 {
        sink.0.calls.clear();
        let _ = sink.write_bytes(0x400, &glyph.to_le_bytes());
        // (em, indices, advances, offsets, count, sideways, rtl, sink)
        let result = super::call(&ctx, &mut sink, "DW_Face_GetGlyphRunOutline", &[face, 0, 0x400, 0, 0, 1, 0, 0, u64::from(object)]);
        assert_eq!(result.and_then(|o| o.wide), Some(S_OK));
        for (func, args, points) in &sink.0.calls {
            match func {
                3 => ours.push(format!("dw fill {}", args[1])),
                5 => {
                    let start = args[1].to_le_bytes();
                    ours.push(format!("dw begin {} {} {}", number(&start[..4]), number(&start[4..]), args[2]));
                }
                6 => ours.extend(points.chunks(8).map(|p| format!("dw lines 1 {} {}", number(&p[..4]), number(&p[4..])))),
                7 => ours.extend(points.chunks(24).map(|p| format!("dw beziers 1 {}", p.chunks(4).map(number).collect::<Vec<_>>().join(" ")))),
                8 => ours.push(format!("dw end {}", args[1])),
                other => panic!("the sink's method {other}"),
            }
        }
        ours.push(format!("dw outline 1000 {glyph} 00000000"));
    }
    let windows: Vec<&str> = WINDOWS.lines().skip_while(|l| !l.starts_with("dw mode 100 ")).skip(1).collect();
    assert_eq!(ours, windows);
}

#[test]
fn a_file_of_cff_outlines_is_analyzed_as_a_cff_file_and_face() {
    // The probe's way: the font behind a program's file loader.
    let (ctx, _) = crate::win32::nt6::testing::x64();
    let mut m = Program::new(8, vec![build::sample()], vec![Given::Key(0)]);
    let factory = factory_with_loaders(&ctx, &mut m);
    let _ = m.write_bytes(0x180, b"cff");
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &[factory, u64::from(COLLECTION_LOADER), 0x180, 3, 0x108]), S_OK);
    let collection = m.read_ptr(0x108).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[collection]), 1);
    assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamily", &[collection, 0, 0x218]), S_OK);
    let family = m.read_ptr(0x218).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Family_GetFirstMatchingFont", &[family, 400, 5, 0, 0x220]), S_OK);
    let font = m.read_ptr(0x220).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Font_CreateFontFace", &[font, 0x238]), S_OK);
    let face = m.read_ptr(0x238).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Face_GetType", &[face]), 0);
    assert_eq!(dw(&ctx, &mut m, "DW_Face_GetFiles", &[face, 0x260, 0x268]), S_OK);
    let file = m.read_ptr(0x268).unwrap();
    // dw analyze HR SUPPORTED FILETYPE FACETYPE FACES
    assert_eq!(dw(&ctx, &mut m, "DW_File_Analyze", &[file, 0x290, 0x294, 0x298, 0x29C]), S_OK);
    let ours: Vec<i64> = [0x290, 0x294, 0x298, 0x29C].iter().map(|&at| i64::from(m.read_u32(at).unwrap())).collect();
    assert_eq!(ours, lines("analyze")[0][1..]);
    // CreateFontFace of the file, as CFF and as TrueType (Windows makes
    // the face either way).
    let _ = m.write_ptr(0x170, file);
    for kind in [0, 1] {
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFace", &[factory, kind, 1, 0x170, 0, 0, 0x178]), S_OK);
        assert_ne!(m.read_ptr(0x178), Some(0));
    }
}
