//! Tests of IDWriteFontFace1 to IDWriteFontFace5 (#358): metrics, GDI-compatible advances and boxes, kerning.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::wide32_tests::{OK, call32};
use super::loader_tests::committed_font;
use crate::win32::nt6::testing::Sparse;

// ── IDWriteFontFace1 to IDWriteFontFace5 (#358) ──

/// A face of one committed font, in a set of its own: (face, its data).
pub(super) fn face_of<M: GuestMemory>(ctx: &ApiContext, m: &mut M, name: &str) -> (u64, std::sync::Arc<fonts::FaceData>) {
    let bytes = std::sync::Arc::new(committed_font(name));
    let set = add_set(ctx, vec![(name.to_uppercase(), bytes.clone(), Origin::Local)]);
    (u64::from(face_object(ctx, m, set, 0, 0)), std::sync::Arc::new(fonts::FaceData::parse(bytes, 0)))
}

pub(super) fn x64_call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    super::call(ctx, m, name, args).and_then(|o| o.wide).unwrap_or_else(|| panic!("{name} not handled"))
}

/// The first kerning pair of a font's kern table and its value.
fn first_kern_pair(data: &fonts::FaceData) -> (u16, u16, i32) {
    let kern = data.table(b"kern").unwrap();
    let (first, count) = kern_subtables(kern)[0];
    assert!(count > 0);
    (be16(kern, first), be16(kern, first + 2), i32::from(be16(kern, first + 4) as i16))
}

#[test]
fn a_face_answers_idwritefontface1_to_5_with_the_methods_in_their_slots() {
    // Firefox asks every face for IDWriteFontFace1 and 5 (#358).
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (face, _) = face_of(&ctx, &mut m, "Caladea-Regular.ttf");
    for iid in [
        "a71efdb4-9fdb-4838-ad90-cfc3be8c3daf",
        "d8b768ff-64bc-4e66-982b-ec8e87f693f7",
        "d37d7598-09be-4222-a236-2081341cc1f2",
        "27f2a904-4eb8-441d-9678-0563f53e3e2f",
        "98eff3a5-b667-479a-b145-e2fa5b9fdc29",
    ] {
        let _ = m.write_bytes(0x200, &guid_bytes(iid));
        let _ = m.write_u64(0x300, 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_QueryInterface", &[face, 0x200, 0x300]), S_OK, "{iid}");
        assert_eq!(m.read_u64(0x300), Some(face));
    }
    // IUnknown's 3, IDWriteFontFace's 15, then 12, 5, 14, 4 and 5 more.
    let slot = |name: &str| 3 + methods(Kind::Face).iter().position(|m| *m == name).unwrap();
    assert_eq!(slot("GetGdiCompatibleGlyphMetrics"), 17);
    assert_eq!(slot("GetMetrics1"), 18);
    assert_eq!(slot("GetRecommendedRenderingMode1"), 27);
    assert_eq!(slot("HasVerticalGlyphVariants"), 29);
    assert_eq!(slot("IsColorFont"), 30);
    assert_eq!(slot("GetRecommendedRenderingMode2"), 34);
    assert_eq!(slot("GetFontFaceReference"), 35);
    assert_eq!(slot("HasCharacter"), 43);
    assert_eq!(slot("AreGlyphsLocal"), 48);
    // IDWriteFontFace4's overloads: the one of a glyph first, as MSVC
    // calls them (`dwvt1906.cpp`, #1906).
    assert_eq!(slot("GetGlyphImageFormatsOfGlyph"), 49);
    assert_eq!(slot("GetGlyphImageFormats"), 50);
    assert_eq!(slot("ReleaseGlyphImageData"), 52);
    assert_eq!(slot("GetFontAxisValueCount"), 53);
    assert_eq!(slot("Equals"), 57);
    assert_eq!(methods(Kind::Face).len() + 3, 58);
    // The vtable in memory has an entry for each, the method's own.
    let table = ctx.shared.borrow().ext.get::<State>().vtables[&Kind::Face];
    assert_eq!(m.read_u64(face as u32), Some(u64::from(table)));
    for name in ["GetMetrics1", "GetGlyphImageFormatsOfGlyph", "Equals"] {
        let entry = m.read_u64(table + 8 * slot(name) as u32).unwrap();
        assert_eq!(entry, u64::from(ctx.builtin_proc(&format!("DW_Face_{name}"))), "{name}");
    }
}

#[test]
fn a_faces_metrics1_caret_and_ranges_are_its_fonts() {
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (face, data) = face_of(&ctx, &mut m, "DejaVuSans.ttf");
    let db = db_of(&ctx, ctx.shared.borrow().ext.get::<State>().objects[&(face as u32)].2);
    let want = font_metrics1(&db.faces[0], data.table(b"head"), data.table(b"OS/2"), |_| 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetMetrics1", &[face, 0x400]), S_OK);
    assert_eq!(m.read_bytes(0x400, want.len()).unwrap(), want);
    // GetGdiCompatibleMetrics1 (em size, pixels per dip in XMM1, XMM2).
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGdiCompatibleMetrics1", &[face, 0, 0, 0, 0x500]), S_OK);
    assert_eq!(m.read_bytes(0x500, want.len()).unwrap(), want);
    // The caret: hhea's slope rise, run and offset (DejaVu Sans upright).
    let hhea = data.table(b"hhea").unwrap();
    x64_call(&ctx, &mut m, "DW_Face_GetCaretMetrics", &[face, 0x600]);
    let caret: Vec<i16> = m.read_bytes(0x600, 6).unwrap().chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
    assert_eq!(caret, [be16(hhea, 18) as i16, be16(hhea, 20) as i16, be16(hhea, 22) as i16]);
    assert_eq!(caret[0], 1, "upright");
    assert_eq!(caret_metrics(None), [1, 0, 0]);
    // Unicode ranges as the font's: one, first to last mapped.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetUnicodeRanges", &[face, 1, 0x700, 0x710]), S_OK);
    assert_eq!(m.read_u32(0x710), Some(1));
    assert_eq!((m.read_u32(0x700).unwrap(), m.read_u32(0x704).unwrap()), mapped_range(&data));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetUnicodeRanges", &[face, 0, 0x700, 0x710]), E_NOT_SUFFICIENT_BUFFER);
    // Monospaced: DejaVu Sans Mono, not DejaVu Sans.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_IsMonospacedFont", &[face]), 0);
    let (mono, _) = face_of(&ctx, &mut m, "DejaVuSansMono.ttf");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_IsMonospacedFont", &[mono]), 1);
}

#[test]
fn a_faces_design_and_gdi_advances_are_its_glyphs() {
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (face, data) = face_of(&ctx, &mut m, "DejaVuSans.ttf");
    let glyphs: Vec<u16> = "AWo".chars().map(|c| data.glyph_index(c as u32)).collect();
    let _ = m.write_bytes(0x100, &glyphs.iter().flat_map(|g| g.to_le_bytes()).collect::<Vec<u8>>());
    let read = |m: &mut Sparse, at: u32| (0..3).map(|i| m.read_u32(at + 4 * i).unwrap() as i32).collect::<Vec<i32>>();
    // (count, indices, &advances, sideways)
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetDesignGlyphAdvances", &[face, 3, 0x100, 0x200, 0]), S_OK);
    assert_eq!(read(&mut m, 0x200), glyphs.iter().map(|&g| data.glyph_metrics(g)[1]).collect::<Vec<_>>());
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetDesignGlyphAdvances", &[face, 3, 0x100, 0x200, 1]), S_OK);
    assert_eq!(read(&mut m, 0x200), glyphs.iter().map(|&g| data.glyph_metrics(g)[4]).collect::<Vec<_>>(), "sideways: heights");
    // GDI-compatible at 13 px: GDI's 9, 11 and 8 pixels (Windows'; W
    // is 12.86 of them by its design width), in design units.
    let mut x = Xmm { inner: m, xmm: [0, 13.0f32.to_bits() as u64, 1.0f32.to_bits() as u64] };
    let hr = super::call(&ctx, &mut x, "DW_Face_GetGdiCompatibleGlyphAdvances", &[face, 0, 0, 0, 0, 0, 3, 0x100, 0x300]);
    assert_eq!(hr.and_then(|o| o.wide), Some(S_OK));
    assert_eq!(read(&mut x.inner, 0x300), [1418, 1733, 1260]);
    // GetGdiCompatibleGlyphMetrics (em size, pixels per dip,
    // transform, natural, indices, count, &metrics, sideways): the
    // same advance widths, the side bearings and heights GDI's at 13
    // pixels (`gdi_box`), the advance height and vertical origin the
    // design's.
    let hr = super::call(&ctx, &mut x, "DW_Face_GetGdiCompatibleGlyphMetrics", &[face, 0, 0, 0, 0, 0x100, 3, 0x800, 0]);
    assert_eq!(hr.and_then(|o| o.wide), Some(S_OK));
    let mut m = x.inner;
    for (i, &g) in glyphs.iter().enumerate() {
        let got: Vec<i32> = (0..7).map(|k| m.read_u32(0x800 + i as u32 * 28 + k * 4).unwrap() as i32).collect();
        let mut design = data.glyph_metrics(g);
        design[1] = [1418, 1733, 1260][i];
        let [left, top, right, bottom] = gdi_box(&data, g, 13, [9, 11, 8][i], false).unwrap();
        (design[0], design[2], design[3], design[5]) = (left, right, top, bottom);
        assert_eq!(got, design);
    }
    // Vertical variants: each glyph its own.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetVerticalGlyphVariants", &[face, 3, 0x100, 0x400]), S_OK);
    assert_eq!(m.read_bytes(0x400, 6), m.read_bytes(0x100, 6));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_HasVerticalGlyphVariants", &[face]), 0);
}

#[test]
fn gdi_advances_are_whole_pixels_in_design_units() {
    let data = fonts::FaceData::parse(std::sync::Arc::new(committed_font("DejaVuSans.ttf")), 0);
    let (t, m) = (data.glyph_index('T' as u32), data.glyph_index('m' as u32));
    // 2048 units per em at 16 px: T's 1251 units are 9.77 px, and 9
    // by the font's instructions (GDI's width): 1152 units. Not
    // fitted, or GDI natural: 10 px.
    assert_eq!(gdi_advance(&data, t, 1251, 16.0, false, true), 1152);
    assert_eq!(gdi_advance(&data, t, 1251, 16.0, false, false), 1280);
    assert_eq!(gdi_advance(&data, t, 1251, 16.0, true, true), 1280);
    // GDI natural rounds up from 30 64ths of a pixel: v's 9.46 px
    // are 10 (9 by the instructions).
    let v = data.glyph_index('v' as u32);
    assert_eq!((gdi_advance(&data, v, 1211, 16.0, true, true), gdi_advance(&data, v, 1211, 16.0, false, true)), (1280, 1152));
    assert_eq!(gdi_advance(&data, m, 1995, 16.0, false, true), 15 * 128);
    // A size that is not whole: the pixels of the whole size nearest
    // (12.5: 13), in its design units.
    let at13 = data.device_advance(13, t);
    assert_eq!(gdi_advance(&data, t, 1251, 12.5, false, true), (at13 as f32 * 2048.0 / 13.0 + 0.5).floor() as i32);
    assert_eq!(gdi_advance(&data, t, 1251, 0.0, false, true), 1251, "no size: the design advance");
    assert_eq!(gdi_advance(&data, t, 1251, f32::NAN, false, true), 1251);
}

/// Windows' IDWriteFontFace::GetGdiCompatibleGlyphMetrics advances
/// (GDI_CLASSIC) of U+0020 to U+007E for each of 17 fonts at 31
/// sizes, whole and not, at 1, 1.25, 1.5 and 2 pixels per DIP
/// (scripts/windows-oracle/dwgdi.cpp, run 50471923468; the `c` lines:
/// whole pixels, or `dN` design units where the pixels are not
/// whole, as that program tells them apart): all 50065.
#[test]
fn gdi_classic_advances_are_windows() {
    let (mut data, mut ppem, mut checked) = (None, 0.0f32, 0);
    for line in include_str!("testdata/dwgdi-windows.txt").lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("font") => data = Some(fonts::FaceData::parse(std::sync::Arc::new(committed_font(words.next().unwrap())), 0)),
            Some("size") => ppem = words.map(|w| w.parse::<f32>().unwrap()).product(),
            Some("c") => {
                let data = data.as_ref().unwrap();
                for (code, word) in (0x20u32..).zip(words) {
                    let glyph = data.glyph_index(code);
                    let ours = gdi_advance(data, glyph, data.glyph_metrics(glyph)[1], ppem, false, true);
                    match word.strip_prefix('d') {
                        Some(units) => assert_eq!(ours, units.parse::<i32>().unwrap(), "U+{code:04X} at {ppem}: {line}"),
                        None => {
                            let pixels = ours as f32 * ppem / f32::from(data.units_per_em);
                            assert!((pixels - word.parse::<f32>().unwrap()).abs() < 0.0025, "U+{code:04X} at {ppem}: {pixels} in {line}");
                        }
                    }
                    checked += 1;
                }
            }
            _ => {}
        }
    }
    assert_eq!(checked, 17 * 31 * 95);
}

/// GDI_NATURAL's advances (#967): the `n` lines of the same run, `n =
/// c` where they are GDI_CLASSIC's.
#[test]
fn gdi_natural_advances_are_windows() {
    let (mut data, mut ppem, mut classic, mut checked, mut wrong) = (None, 0.0f32, String::new(), 0, Vec::new());
    for line in include_str!("testdata/dwgdi-windows.txt").lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("font") => data = Some(fonts::FaceData::parse(std::sync::Arc::new(committed_font(words.next().unwrap())), 0)),
            Some("size") => ppem = words.map(|w| w.parse::<f32>().unwrap()).product(),
            Some("c") => classic = line[2..].to_string(),
            Some("n") => {
                let data = data.as_ref().unwrap();
                let values = if line == "n = c" { classic.clone() } else { line[2..].to_string() };
                for (code, word) in (0x20u32..).zip(values.split(' ')) {
                    let glyph = data.glyph_index(code);
                    let ours = gdi_advance(data, glyph, data.glyph_metrics(glyph)[1], ppem, true, true);
                    let same = match word.strip_prefix('d') {
                        Some(units) => ours == units.parse::<i32>().unwrap(),
                        None => (ours as f32 * ppem / f32::from(data.units_per_em) - word.parse::<f32>().unwrap()).abs() < 0.0025,
                    };
                    if !same {
                        wrong.push(format!("U+{code:04X} at {ppem}: {ours}, Windows {word}"));
                    }
                    checked += 1;
                }
            }
            _ => {}
        }
    }
    assert_eq!(checked, 17 * 31 * 95);
    // DejaVu Sans' X at 24, as GDI's CLEARTYPE_NATURAL_QUALITY
    // (`ttfont/advance_tests.rs`).
    assert_eq!(wrong, ["U+0058 at 24: 1365, Windows d1451"]);
}

/// GetGdiCompatibleGlyphMetrics' side bearings and heights (#967):
/// Windows Server 2025's for U+0020 to U+007E of each of OTW's fonts at
/// 31 sizes, GDI_CLASSIC (`C`) and GDI_NATURAL (`N`)
/// (scripts/windows-oracle/dwgdi.cpp `boxes`, run 50496470681), against
/// `gdi_box`: the outline fitted for ClearType (#1113). Its rule is
/// the whole of Caladea's, and every font's rows but two of Gelasio's.
/// Across, DejaVu's GDI_NATURAL boxes are Windows' (all but one) and
/// most of its GDI_CLASSIC ones; Liberation's GDI_CLASSIC boxes are
/// not: with the black-and-white widths Windows fits the glyph into
/// that advance in a way that is not measured through yet (#1203). The others' remaining glyphs are a sixth off at the
/// edges. What each font still has wrong, left, top, right, bottom,
/// out of its 5890 boxes.
#[test]
fn gdi_boxes_are_windows() {
    let (mut data, mut ppem) = (None, 0.0f32);
    let mut wrong: Vec<(String, [usize; 4])> = Vec::new();
    for line in include_str!("testdata/dwgdi-boxes-windows.txt").lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("font") => {
                let name = words.next().unwrap();
                data = Some(fonts::FaceData::parse(std::sync::Arc::new(committed_font(name)), 0));
                wrong.push((name.to_string(), [0; 4]));
            }
            Some("size") => ppem = words.map(|w| w.parse::<f32>().unwrap()).product(),
            Some("box") => {
                let data = data.as_ref().unwrap();
                let natural = words.next() == Some("N");
                for (code, word) in (0x20u32..).zip(words) {
                    let windows: Vec<i32> = word.split(',').map(|v| v.parse().unwrap()).collect();
                    let glyph = data.glyph_index(code);
                    let (pixels, whole) = gdi_advance_pixels(data, glyph, data.glyph_metrics(glyph)[1], ppem, natural, true).unwrap();
                    let ours = gdi_box(data, glyph, whole, pixels, natural).unwrap();
                    let counts = &mut wrong.last_mut().unwrap().1;
                    for side in 0..4 {
                        counts[side] += usize::from(ours[side] != windows[side]);
                    }
                }
            }
            _ => {}
        }
    }
    let wrong: Vec<String> = wrong.iter().map(|(font, c)| format!("{font} {} {} {} {}", c[0], c[1], c[2], c[3])).collect();
    assert_eq!(
        wrong,
        [
            "DejaVuSans.ttf 301 0 381 0",
            "DejaVuSans-Bold.ttf 333 0 369 0",
            "DejaVuSans-Oblique.ttf 42 0 84 0",
            "DejaVuSerif.ttf 41 0 146 0",
            "DejaVuSansMono.ttf 238 0 345 0",
            "LiberationSans-Regular.ttf 547 0 2383 0",
            "LiberationSans-Bold.ttf 431 0 2422 0",
            "LiberationSans-Italic.ttf 399 0 2157 0",
            "LiberationSerif-Regular.ttf 732 0 2092 0",
            "LiberationMono-Regular.ttf 721 0 2498 0",
            "Carlito-Regular.ttf 36 0 46 0",
            "Carlito-Bold.ttf 18 0 31 0",
            "Carlito-Italic.ttf 38 0 45 0",
            "Caladea-Regular.ttf 0 0 0 0",
            "Gelasio-Regular.ttf 60 0 82 2",
            "selawk.ttf 8 0 41 0",
            "Inconsolata-SemiExpanded.ttf 4 0 8 0",
        ]
    );
}

/// A 64-bit caller with FLOAT arguments in XMM registers.
struct Xmm {
    inner: Sparse,
    xmm: [u64; 3],
}

impl GuestMemory for Xmm {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.inner.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.inner.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.xmm.get(index).copied().unwrap_or(0)
    }
}

/// A kern table of version 0 with these subtables (coverage, pairs).
fn kern_table(subtables: &[(u16, &[(u16, u16, i16)])]) -> Vec<u8> {
    let mut t = Vec::new();
    t.extend_from_slice(&0u16.to_be_bytes());
    t.extend_from_slice(&(subtables.len() as u16).to_be_bytes());
    for (coverage, pairs) in subtables {
        let length = 14 + 6 * pairs.len();
        t.extend_from_slice(&0u16.to_be_bytes());
        t.extend_from_slice(&(length as u16).to_be_bytes());
        t.extend_from_slice(&coverage.to_be_bytes());
        t.extend_from_slice(&(pairs.len() as u16).to_be_bytes());
        t.extend_from_slice(&[0; 6]); // search range, entry selector, range shift
        for (l, r, v) in pairs.iter() {
            t.extend_from_slice(&l.to_be_bytes());
            t.extend_from_slice(&r.to_be_bytes());
            t.extend_from_slice(&v.to_be_bytes());
        }
    }
    t
}

#[test]
fn kerning_sums_the_horizontal_format_0_subtables_pairs() {
    let pairs: &[(u16, u16, i16)] = &[(3, 7, -40), (3, 9, -10), (5, 1, 25), (40, 2, -1)];
    let t = kern_table(&[(1, pairs), (1, &[(3, 7, -2)]), (0x0101, &[(3, 7, -1000)]), (3, &[(3, 7, -1000)])]);
    assert_eq!(kern_adjustment(&t, 3, 7), -42, "two horizontal subtables; format 1 and minimum values skipped");
    assert_eq!(kern_adjustment(&t, 5, 1), 25);
    assert_eq!(kern_adjustment(&t, 40, 2), -1);
    assert_eq!(kern_adjustment(&t, 7, 3), 0, "pairs have an order");
    assert_eq!(kern_adjustment(&t, 4, 4), 0);
    assert_eq!(kern_subtables(&t).len(), 2);
    // A count past the table's end is cut to the pairs there.
    let mut short = kern_table(&[(1, pairs)]);
    short.truncate(short.len() - 6);
    assert_eq!(kern_subtables(&short), [(18, 3)]);
    assert_eq!(kern_adjustment(&short, 40, 2), 0);
    assert!(kern_subtables(&[0, 1, 0, 0]).is_empty(), "Apple's version 1");
    assert!(kern_subtables(&[]).is_empty());
}

#[test]
fn a_faces_kerning_is_each_glyph_with_the_next_across_pieces() {
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (face, data) = face_of(&ctx, &mut m, "DejaVuSans.ttf");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_HasKerningPairs", &[face]), 1);
    let (left, right, value) = first_kern_pair(&data);
    assert_ne!(value, 0);
    let _ = m.write_bytes(0x100, &[left.to_le_bytes(), right.to_le_bytes(), left.to_le_bytes()].concat());
    // (count, indices, &adjustments): the pair's, the next none, the
    // last 0 whatever follows it.
    let _ = m.write_bytes(0x106, &right.to_le_bytes());
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetKerningPairAdjustments", &[face, 3, 0x100, 0x200]), S_OK);
    let got: Vec<i32> = (0..3).map(|i| m.read_u32(0x200 + 4 * i).unwrap() as i32).collect();
    assert_eq!(got, [value, kern_adjustment(data.table(b"kern").unwrap(), right, left), 0]);
    // A pair split between two pieces of 4096 glyphs.
    let (indices, out) = (0x10_0000u32, 0x20_0000u32);
    let _ = m.write_bytes(indices + 2 * 4095, &[left.to_le_bytes(), right.to_le_bytes()].concat());
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetKerningPairAdjustments", &[face, 5000, indices.into(), out.into()]), S_OK);
    assert_eq!(m.read_u32(out + 4 * 4095).map(|v| v as i32), Some(value));
    assert_eq!(m.read_u32(out + 4 * 4999), Some(0));
    // A font without a kern table.
    let (mono, _) = face_of(&ctx, &mut m, "DejaVuSansMono.ttf");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_HasKerningPairs", &[mono]), 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetKerningPairAdjustments", &[mono, 3, 0x100, 0x200]), S_OK);
    assert_eq!(m.read_bytes(0x200, 12), Some(vec![0; 12]));
}

#[test]
fn a_face_has_no_colour_no_axes_and_its_fonts_properties() {
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (face, data) = face_of(&ctx, &mut m, "Caladea-Bold.ttf");
    let set = ctx.shared.borrow().ext.get::<State>().objects[&(face as u32)].2;
    let db = db_of(&ctx, set);
    // IDWriteFontFace2: no colour (no COLR or CPAL table).
    for name in ["IsColorFont", "GetColorPaletteCount", "GetPaletteEntryCount"] {
        assert_eq!(x64_call(&ctx, &mut m, &format!("DW_Face_{name}"), &[face]), 0, "{name}");
    }
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetPaletteEntries", &[face, 0, 0, 1, 0x100]), DWRITE_E_NOCOLOR);
    // IDWriteFontFace3: the font's weight, names and characters.
    assert_eq!(db.faces[0].weight, 700);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetWeight", &[face]), 700);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetStretch", &[face]), u64::from(db.faces[0].stretch));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetStyle", &[face]), 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFamilyNames", &[face, 0x100]), S_OK);
    let names = m.read_u64(0x100).unwrap();
    assert_eq!(x64_call(&ctx, &mut m, "DW_Strings_GetString", &[names, 0, 0x200, 64]), S_OK);
    assert_eq!(crate::win32::nt6::testing::read_wide(&mut m, 0x200), "Caladea");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFaceNames", &[face, 0x100]), S_OK);
    let names = m.read_u64(0x100).unwrap();
    assert_eq!(x64_call(&ctx, &mut m, "DW_Strings_GetString", &[names, 0, 0x200, 64]), S_OK);
    assert_eq!(crate::win32::nt6::testing::read_wide(&mut m, 0x200), db.faces[0].face_name);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetInformationalStrings", &[face, 17, 0x100, 0x108]), S_OK);
    assert_eq!(m.read_u32(0x108), Some(1), "the PostScript name");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_HasCharacter", &[face, 'A' as u64]), 1);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_HasCharacter", &[face, 0x10_FFFD]), 0);
    let panose = data.table(b"OS/2").unwrap()[32..42].to_vec();
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetPanose", &[face, 0x300]), S_OK);
    assert_eq!(m.read_bytes(0x300, 10), Some(panose));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_IsCharacterLocal", &[face, 'A' as u64]), 1);
    let _ = m.write_u32(0x310, 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_AreGlyphsLocal", &[face, 0x100, 1, 0, 0x310]), S_OK);
    assert_eq!(m.read_u32(0x310), Some(1));
    // IDWriteFontFace4: TrueType outlines, no glyph images.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageFormats", &[face]), 1);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageFormatsOfGlyph", &[face, 3, 0, 100, 0x320]), S_OK);
    assert_eq!(m.read_u32(0x320), Some(1));
    let _ = m.write_bytes(0x400, &[0xEE; 72]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageData", &[face, 3, 16, 1, 0x400, 0x480]), E_INVALIDARG, "outlines are not images");
    assert_eq!(m.read_bytes(0x400, 64), Some(vec![0; 64]));
    assert_eq!(m.read_bytes(0x440, 8), Some(vec![0xEE; 8]), "nothing past DWRITE_GLYPH_IMAGE_DATA");
    // IDWriteFontFace5: no axes of a font without fvar (those of a
    // variable font: `a_variable_fonts_face_has_its_axes...`); equal
    // to itself only.
    let (emoji, _) = face_of(&ctx, &mut m, "NotoEmoji-Regular.ttf");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontAxisValueCount", &[face]), 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_HasVariations", &[face]), 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontAxisValues", &[face, 0x500, 0]), S_OK);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_Equals", &[face, face]), 1);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_Equals", &[face, emoji]), 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_Equals", &[face, 0]), 0);
    let simulated = u64::from(face_object(&ctx, &mut m, set, 0, 1));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_Equals", &[face, simulated]), 0, "other simulations");
}

#[test]
fn rendering_modes_2_and_3_write_the_mode_and_grid_fitting_after_three_floats() {
    // 64-bit: every argument in its own position (the FLOATs in XMM1
    // to XMM3): (em, dpi x, dpi y, transform, sideways, threshold,
    // measuring mode, params, &mode, &grid fit).
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (face, data) = face_of(&ctx, &mut m, "Caladea-Regular.ttf");
    for (name, measuring, grid) in [("GetRecommendedRenderingMode2", 0, 1), ("GetRecommendedRenderingMode3", 1, 2)] {
        let _ = m.write_bytes(0x100, &[0xEE; 8]);
        let args = [face, 0, 0, 0, 0, 0, 0, measuring, 0, 0x100, 0x104];
        assert_eq!(x64_call(&ctx, &mut m, &format!("DW_Face_{name}"), &args), S_OK);
        assert_eq!((m.read_u32(0x100), m.read_u32(0x104)), (Some(5), Some(grid)), "{name}");
    }
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetRecommendedRenderingMode1", &[face, 0, 0, 0, 0, 0, 0, 0, 0x108]), S_OK);
    assert_eq!(m.read_u32(0x108), Some(5));
    // ARM64: the FLOATs in S0 to S2, the rest in X1 on.
    struct Arm64(Sparse);
    impl GuestMemory for Arm64 {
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
        fn is_arm64(&self) -> bool {
            true
        }
    }
    let mut a = Arm64(m);
    // (this, transform, sideways, threshold, measuring, params, &mode, &grid)
    let hr = super::call(&ctx, &mut a, "DW_Face_GetRecommendedRenderingMode2", &[face, 0, 0, 0, 1, 0, 0x200, 0x204]);
    assert_eq!(hr.and_then(|o| o.wide), Some(S_OK));
    assert_eq!((a.0.read_u32(0x200), a.0.read_u32(0x204)), (Some(5), Some(2)));
    let hr = super::call(&ctx, &mut a, "DW_Face_GetGdiCompatibleMetrics1", &[face, 0, 0x300]);
    assert_eq!(hr.and_then(|o| o.wide), Some(S_OK));
    assert_eq!(a.0.read_bytes(0x300, 2), Some(data.units_per_em.to_le_bytes().to_vec()), "the metrics at X2");
}

#[test]
fn a_32_bit_program_calls_the_newer_face_methods_with_their_own_slots() {
    // stdcall: each removes exactly its prototype's slots; FLOATs come
    // in slots of their own.
    for (name, slots) in [
        ("DW_Face_GetMetrics1", 2),
        ("DW_Face_GetGdiCompatibleMetrics1", 5),
        ("DW_Face_GetCaretMetrics", 2),
        ("DW_Face_GetDesignGlyphAdvances", 5),
        ("DW_Face_GetGdiCompatibleGlyphAdvances", 9),
        ("DW_Face_GetKerningPairAdjustments", 4),
        ("DW_Face_GetRecommendedRenderingMode1", 9),
        ("DW_Face_GetPaletteEntries", 5),
        ("DW_Face_GetRecommendedRenderingMode2", 11),
        ("DW_Face_GetRecommendedRenderingMode3", 11),
        ("DW_Face_GetInformationalStrings", 4),
        ("DW_Face_HasCharacter", 2),
        ("DW_Face_AreCharactersLocal", 5),
        ("DW_Face_GetGlyphImageFormats", 1),
        ("DW_Face_GetGlyphImageFormatsOfGlyph", 5),
        ("DW_Face_GetGlyphImageData", 6),
        ("DW_Face_ReleaseGlyphImageData", 2),
        ("DW_Face_GetFontAxisValues", 3),
        ("DW_Face_Equals", 2),
    ] {
        assert_eq!(arg_count32(name), Some(slots), "{name}");
    }
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let (face, data) = face_of(&ctx, &mut m, "DejaVuSans.ttf");
    let face = face as u32;
    let (em, one) = (13.0f32.to_bits(), 1.0f32.to_bits());
    assert_eq!(call32(&ctx, &mut m, "DW_Face_GetRecommendedRenderingMode2", &[face, em, 96, 96, 0, 0, 0, 1, 0, 0x100, 0x104]), (OK, 11));
    assert_eq!((m.read_u32(0x100), m.read_u32(0x104)), (Some(5), Some(2)));
    let glyph = data.glyph_index('W' as u32);
    let _ = m.write_bytes(0x200, &glyph.to_le_bytes());
    assert_eq!(call32(&ctx, &mut m, "DW_Face_GetGdiCompatibleGlyphAdvances", &[face, em, one, 0, 0, 0, 1, 0x200, 0x300]), (OK, 9));
    assert_eq!(m.read_u32(0x300).map(|v| v as i32), Some(gdi_advance(&data, glyph, data.glyph_metrics(glyph)[1], 13.0, false, true)));
    assert_eq!(m.read_u32(0x300), Some(1733), "W: 11 pixels");
    assert_eq!(call32(&ctx, &mut m, "DW_Face_GetMetrics1", &[face, 0x400]), (0, 2));
    assert_eq!(m.read_bytes(0x400, 2), Some(data.units_per_em.to_le_bytes().to_vec()));
    assert_eq!(call32(&ctx, &mut m, "DW_Face_Equals", &[face, face]), (1, 2));
    // GetGlyphImageData's DWRITE_GLYPH_IMAGE_DATA is 56 bytes here.
    let _ = m.write_bytes(0x500, &[0xEE; 80]);
    assert_eq!(call32(&ctx, &mut m, "DW_Face_GetGlyphImageData", &[face, 3, 16, 16, 0x500, 0x540]), (OK, 6), "no PNG: empty data");
    assert_eq!(m.read_bytes(0x500, 56), Some(vec![0; 56]));
    assert_eq!(m.read_u32(0x538), Some(0xEEEE_EEEE), "nothing past the 56 bytes");
    assert_eq!(m.read_u32(0x540), Some(0), "the context pointer, 4 bytes");
    assert_eq!(m.read_u32(0x544), Some(0xEEEE_EEEE));
}
