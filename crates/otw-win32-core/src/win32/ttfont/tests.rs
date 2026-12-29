//! Values pinned from DejaVu Sans 2.37 (DejaVuSans.ttf, 6253 glyphs,
//! 2048 units per em): its hmtx, glyf, OS/2, hhea, head, post and kern
//! tables, scaled as Windows scales them. The tests that need the font
//! skip where the fonts folder lacks it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::{kernel::pe::ImportName, win32::nt6::testing::Sparse};

pub(super) fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

/// Glyphs of DejaVu Sans: 'A', 'g', ' ', '.', 'V', 'T', 'o'.
const A: u32 = 36;
const G: u32 = 74;
const SPACE: u32 = 3;
const PERIOD: u32 = 17;

pub(super) fn dejavu_present() -> bool {
    let db = fonts::db();
    let found = db.faces.iter().enumerate().find(|(_, f)| f.win_family == "DejaVu Sans" && f.win_subfamily == "Book");
    let ok = found.is_some_and(|(i, f)| f.glyph_count == 6253 && db.face_data(i).glyph_index('A' as u32) == A as u16);
    if !ok {
        eprintln!("skipping: DejaVu Sans 2.37 is not in the fonts folder");
    }
    ok
}

/// A memory DC with a font of this height and face, and a 24-bit bitmap.
pub(super) fn dc_with_font(ctx: &ApiContext, memory: &mut Sparse, height: i32, face: &str) -> u32 {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, 64, 48]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&height.to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    hdc
}

const IDENTITY_MAT2: [u8; 16] = [0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0];

fn metrics(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, glyph: u32) -> (u32, u32, i32, i32, i16, i16) {
    let _ = memory.write_bytes(0x300, &IDENTITY_MAT2);
    assert_eq!(gdi(ctx, memory, "GetGlyphOutlineW", &[hdc, glyph, GGO_METRICS | GGO_GLYPH_INDEX, 0x400, 0, 0, 0x300]), 1);
    let b = memory.read_bytes(0x400, 20).unwrap();
    let d = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    (d(0), d(4), d(8) as i32, d(12) as i32, i16::from_le_bytes([b[16], b[17]]), i16::from_le_bytes([b[18], b[19]]))
}

#[test]
fn text_metrics_scale_the_os2_windows_metrics() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    let (font, _) = dc_font(&ctx, hdc).unwrap();
    assert_eq!(font.ppem, 16.0);
    let tm = font.text_metrics();
    // winAscent 1901, winDescent 483 at 16/2048; xAvgCharWidth 1038; the
    // head box 5763 wide.
    assert_eq!((tm.height, tm.ascent, tm.descent, tm.internal_leading, tm.external_leading), (19, 15, 4, 3, 0));
    assert_eq!((tm.average_width, tm.max_width, tm.weight), (8, 45, 400));
    assert_eq!((tm.first, tm.last, tm.default, tm.break_char), (0x20, 0xFFFF, 0x1F, 0x20));
    // FF_SWISS (PANOSE sans serif), variable pitch, vector, TrueType.
    assert_eq!(tm.pitch_and_family, 0x27);
    // A positive height is the cell: 20 · 2048 / 2384 is 17 pixels of em.
    let hdc = dc_with_font(&ctx, &mut memory, 20, "DejaVu Sans");
    assert_eq!(dc_font(&ctx, hdc).unwrap().0.ppem, 17.0);
}

#[test]
fn glyph_metrics_are_the_scaled_outline_box_and_advance() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    // Windows' boxes (testdata/fontink-windows.txt, #904): of the outline
    // the font's instructions fit to the pixels, not of the design
    // outline scaled. 'A': box 16,0 - 1384,1493, advance 1401.
    assert_eq!(metrics(&ctx, &mut memory, hdc, A), (11, 12, 0, 12, 11, 0));
    // 'g' reaches below the baseline: 113,-426 - 1114,1147, advance 1300;
    // fitted, from 1 to 9 and 3 below (the design outline touched 9 by 13
    // pixels from 0).
    assert_eq!(metrics(&ctx, &mut memory, hdc, G), (8, 12, 1, 9, 10, 0));
    // '.': 219,0 - 430,254; fitted, the one column from 2 (it touched 3
    // columns from 1).
    assert_eq!(metrics(&ctx, &mut memory, hdc, PERIOD), (1, 2, 2, 2, 5, 0));
    // A space has no outline: a 1 × 1 box at the origin.
    assert_eq!(metrics(&ctx, &mut memory, hdc, SPACE), (1, 1, 0, 0, 5, 0));
    // By character, the same as by glyph index.
    let _ = memory.write_bytes(0x300, &IDENTITY_MAT2);
    assert_eq!(gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, 'A' as u32, GGO_METRICS, 0x500, 0, 0, 0x300]), 1);
    assert_eq!(memory.read_bytes(0x500, 20).unwrap(), font_metrics_bytes(&ctx, hdc, A));
    // Without a matrix it fails.
    assert_eq!(gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, A, GGO_METRICS | GGO_GLYPH_INDEX, 0x400, 0, 0, 0]), GDI_ERROR);
}

fn font_metrics_bytes(ctx: &ApiContext, hdc: u32, glyph: u32) -> Vec<u8> {
    dc_font(ctx, hdc).unwrap().0.glyph_metrics(glyph as u16, None, true).bytes()
}

#[test]
fn the_matrix_and_the_world_transform_scale_the_glyph() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    // MAT2 of 2 × 2.
    let _ = memory.write_bytes(0x300, &[0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0]);
    assert_eq!(gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, A, GGO_METRICS | GGO_GLYPH_INDEX, 0x400, 0, 0, 0x300]), 1);
    let doubled = memory.read_bytes(0x400, 20).unwrap();
    // 1384/64 and 1493/64 rounded out; the advance 1401/64.
    assert_eq!(&doubled[..16], &[22, 0, 0, 0, 24, 0, 0, 0, 0, 0, 0, 0, 24, 0, 0, 0]);
    assert_eq!(&doubled[16..], &[22, 0, 0, 0]);
    // A world transform doubling the DC makes the font on the device, at
    // 32 pixels: its glyph is the 32 pixel em's, fitted there, as in
    // MM_TEXT (Windows: DejaVu Sans' 'W' at -16 doubled by the world
    // transform or the mapping mode is 30 by 23, advancing 32, its glyph
    // with no height doubled MM_TEXT's 16 pixel one; hfont1254.c, #1254).
    gdi(&ctx, &mut memory, "SetGraphicsMode", &[hdc, 2]);
    let xform: Vec<u8> = [2.0f32, 0.0, 0.0, 2.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = memory.write_bytes(0x600, &xform);
    assert_eq!(gdi(&ctx, &mut memory, "SetWorldTransform", &[hdc, 0x600]), 1);
    let _ = memory.write_bytes(0x300, &IDENTITY_MAT2);
    gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, A, GGO_METRICS | GGO_GLYPH_INDEX, 0x400, 0, 0, 0x300]);
    let world = memory.read_bytes(0x400, 20).unwrap();
    let big = dc_with_font(&ctx, &mut memory, -32, "DejaVu Sans");
    gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[big, A, GGO_METRICS | GGO_GLYPH_INDEX, 0x400, 0, 0, 0x300]);
    assert_eq!(world, memory.read_bytes(0x400, 20).unwrap());
}

#[test]
fn widths_and_abc_widths_follow_the_glyph_metrics() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    let glyphs: Vec<u8> = [A as u16, G as u16, SPACE as u16, PERIOD as u16].iter().flat_map(|g| g.to_le_bytes()).collect();
    let _ = memory.write_bytes(0x300, &glyphs);
    assert_eq!(gdi(&ctx, &mut memory, "GetCharWidthI", &[hdc, 0, 4, 0x300, 0x400]), 1);
    let widths: Vec<i32> = memory.read_bytes(0x400, 16).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    assert_eq!(widths, vec![11, 10, 5, 5]);
    assert_eq!(gdi(&ctx, &mut memory, "GetCharABCWidthsI", &[hdc, 0, 4, 0x300, 0x500]), 1);
    let abc: Vec<i32> = memory.read_bytes(0x500, 48).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    // (Windows': 'g' 1, 8, 1 and '.' 2, 1, 2 of the fitted outlines.)
    assert_eq!(abc, vec![0, 11, 0, 1, 8, 1, 0, 1, 4, 2, 1, 2]);
    // From a first glyph, without a list.
    assert_eq!(gdi(&ctx, &mut memory, "GetCharWidthI", &[hdc, A, 1, 0, 0x400]), 1);
    assert_eq!(memory.read_u32(0x400), Some(11));
    // Floats, by character: ' ' to '.'.
    assert_eq!(gdi(&ctx, &mut memory, "GetCharABCWidthsFloatW", &[hdc, '.' as u32, '.' as u32, 0x600]), 1);
    let f: Vec<f32> = memory.read_bytes(0x600, 12).unwrap().chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    assert_eq!(f, vec![2.0, 1.0, 2.0]);
    // Extents by glyph index: the advances, the cell height.
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentPointI", &[hdc, 0x300, 4, 0x700]), 1);
    assert_eq!((memory.read_u32(0x700), memory.read_u32(0x704)), (Some(31), Some(19)));
}

#[test]
fn bitmaps_come_in_dword_rows() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    let _ = memory.write_bytes(0x300, &IDENTITY_MAT2);
    // 'A' is 11 × 12: one DWORD a row, or 12 bytes of gray.
    assert_eq!(gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, A, GGO_BITMAP | GGO_GLYPH_INDEX, 0x400, 0, 0, 0x300]), 48);
    assert_eq!(gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, A, GGO_GRAY8_BITMAP | GGO_GLYPH_INDEX, 0x400, 0, 0, 0x300]), 144);
    // Too small a buffer fails.
    assert_eq!(gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, A, GGO_GRAY8_BITMAP | GGO_GLYPH_INDEX, 0x400, 100, 0x1000, 0x300]), GDI_ERROR);
    assert_eq!(gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, A, GGO_GRAY8_BITMAP | GGO_GLYPH_INDEX, 0x400, 144, 0x1000, 0x300]), 144);
    let gray = memory.read_bytes(0x1000, 144).unwrap();
    assert!(gray.iter().all(|&v| v <= 64));
    // The bottom row has the feet of the A and nothing between; the
    // strokes are solid somewhere.
    let bottom = &gray[11 * 12..11 * 12 + 11];
    assert!(bottom[0] >= 32 && bottom[10] >= 32, "{bottom:?}");
    assert_eq!(bottom[5], 0);
    assert!(gray.contains(&64));
    // A space has no bitmap.
    assert_eq!(gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, SPACE, GGO_BITMAP | GGO_GLYPH_INDEX, 0x400, 0, 0, 0x300]), 0);
    // #350: a MAT2 that scales 'A' 32000 times is a black box of 352000
    // x 384000: GDI_ERROR, not drawn to find its size.
    let mut huge = Vec::new();
    for v in [32000i32 << 16, 0, 0, 32000 << 16] {
        huge.extend_from_slice(&v.to_le_bytes());
    }
    let _ = memory.write_bytes(0x340, &huge);
    assert_eq!(gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, A, GGO_GRAY8_BITMAP | GGO_GLYPH_INDEX, 0x400, 0, 0, 0x340]), GDI_ERROR);
}

#[test]
fn native_outlines_are_polygons_of_lines_and_splines() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    let _ = memory.write_bytes(0x300, &IDENTITY_MAT2);
    let size = gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, A, GGO_NATIVE | GGO_GLYPH_INDEX, 0x400, 0, 0, 0x300]);
    assert_eq!(gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, A, GGO_NATIVE | GGO_GLYPH_INDEX, 0x400, size, 0x1000, 0x300]), size);
    let b = memory.read_bytes(0x1000, size as usize).unwrap();
    let d = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    // The A's first contour is a triangle of on-curve points: (700, 1294),
    // (426, 551), (975, 551) in font units, which the font's
    // instructions leave at (352, 663), (174, 256) and (522, 256) 64ths
    // of a pixel: Windows' GGO_NATIVE (testdata/fontoutline-windows.txt;
    // scaled alone they would be 350, 647, 213, 276 and 488). The line
    // back is implied.
    let at = |sixty_fourths: u32| sixty_fourths * 1024;
    assert_eq!(d(0), 16 + 4 + 2 * 8);
    assert_eq!(d(4), TT_POLYGON_TYPE);
    assert_eq!((d(8), d(12)), (at(352), at(663)));
    assert_eq!(u16::from_le_bytes([b[16], b[17]]), TT_PRIM_LINE);
    assert_eq!(u16::from_le_bytes([b[18], b[19]]), 2);
    assert_eq!((d(20), d(24), d(28), d(32)), (at(174), at(256), at(522), at(256)));
    // The second contour follows.
    assert_eq!(d(36 + 4), TT_POLYGON_TYPE);
    // 'o' is made of splines; as Béziers, of cubic ones.
    let o = 'o' as u32;
    let native = gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, o, GGO_NATIVE, 0x400, 0, 0, 0x300]);
    gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, o, GGO_NATIVE, 0x400, native, 0x2000, 0x300]);
    assert_eq!(u16::from_le_bytes(memory.read_bytes(0x2000 + 16, 2).unwrap().try_into().unwrap()), TT_PRIM_QSPLINE);
    let bezier = gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, o, GGO_BEZIER, 0x400, 0, 0, 0x300]);
    gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, o, GGO_BEZIER, 0x400, bezier, 0x3000, 0x300]);
    let curve = memory.read_bytes(0x3000 + 16, 4).unwrap();
    assert_eq!(u16::from_le_bytes([curve[0], curve[1]]), TT_PRIM_CSPLINE);
    assert_eq!(u16::from_le_bytes([curve[2], curve[3]]) % 3, 0);
}

#[test]
fn quadratic_curves_end_on_the_curve_and_close_at_the_start() {
    // A square of off-curve points: the start is implied between the
    // last and the first, and the one spline ends there.
    let contour = [(0.0, 0.0, false), (2.0, 0.0, false), (2.0, 2.0, false), (0.0, 2.0, false)];
    let (start, curves) = quadratic_curves(&contour);
    assert_eq!(start, (0.0, 1.0));
    assert_eq!(curves, vec![(TT_PRIM_QSPLINE, vec![(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0), (0.0, 1.0)])]);
    // Lines, then a spline: the runs keep their kind.
    let contour = [(0.0, 0.0, true), (4.0, 0.0, true), (4.0, 4.0, true), (2.0, 6.0, false), (0.0, 4.0, true)];
    let (start, curves) = quadratic_curves(&contour);
    assert_eq!(start, (0.0, 0.0));
    assert_eq!(curves, vec![(TT_PRIM_LINE, vec![(4.0, 0.0), (4.0, 4.0)]), (TT_PRIM_QSPLINE, vec![(2.0, 6.0), (0.0, 4.0)])]);
}

/// Walk a serialized GGO_NATIVE / GGO_BEZIER buffer strictly by
/// TTPOLYGONHEADER.cb and TTPOLYCURVE.cpfx, as a Win32 caller does.
#[allow(clippy::type_complexity)]
fn walk_native_polygons(bytes: &[u8]) -> Vec<((i32, i32), Vec<(u16, Vec<(i32, i32)>)>)> {
    let u16_at = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let i32_at = |at: usize| i32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let u32_at = |at: usize| i32_at(at) as u32;
    let point_at = |at: usize| (i32_at(at), i32_at(at + 4));
    let mut polygons = Vec::new();
    let mut header = 0;
    while header < bytes.len() {
        assert!(header + 16 <= bytes.len(), "truncated TTPOLYGONHEADER at {header}");
        let cb = u32_at(header) as usize;
        assert!(cb >= 16 && header + cb <= bytes.len(), "bad TTPOLYGONHEADER.cb {cb} at {header} of {}", bytes.len());
        assert_eq!(u32_at(header + 4), TT_POLYGON_TYPE);
        let start = point_at(header + 8);
        let mut curves = Vec::new();
        let mut at = header + 16;
        let end = header + cb;
        while at < end {
            assert!(at + 4 <= end, "truncated TTPOLYCURVE header at {at}");
            let kind = u16_at(at);
            let cpfx = u16_at(at + 2) as usize;
            match kind {
                TT_PRIM_LINE => assert!(cpfx >= 1, "TT_PRIM_LINE with cpfx={cpfx}"),
                TT_PRIM_QSPLINE => assert!(cpfx >= 2, "TT_PRIM_QSPLINE with cpfx={cpfx}"),
                TT_PRIM_CSPLINE => assert!(cpfx >= 3 && cpfx % 3 == 0, "TT_PRIM_CSPLINE with cpfx={cpfx}"),
                other => panic!("unexpected TTPOLYCURVE.wType {other} at {at}"),
            }
            let points_end = at + 4 + cpfx * 8;
            assert!(points_end <= end, "TTPOLYCURVE points {points_end} overrun polygon end {end}");
            let points: Vec<(i32, i32)> = (0..cpfx).map(|i| point_at(at + 4 + i * 8)).collect();
            curves.push((kind, points));
            at = points_end;
        }
        assert_eq!(at, end);
        polygons.push((start, curves));
        header = end;
    }
    assert_eq!(header, bytes.len());
    polygons
}

/// Expand TT_PRIM_QSPLINE records of one polygon into elementary
/// quadratic Béziers `(from, control, to)` in 16.16 POINTFX.
fn expand_qsplines(start: (i32, i32), curves: &[(u16, Vec<(i32, i32)>)]) -> Vec<((i32, i32), (i32, i32), (i32, i32))> {
    let mut out = Vec::new();
    let mut pen = start;
    for (kind, points) in curves {
        assert_eq!(*kind, TT_PRIM_QSPLINE);
        for j in 0..points.len() - 2 {
            let to = ((points[j].0 + points[j + 1].0) / 2, (points[j].1 + points[j + 1].1) / 2);
            out.push((pen, points[j], to));
            pen = to;
        }
        let (&control, &to) = (&points[points.len() - 2], &points[points.len() - 1]);
        out.push((pen, control, to));
        pen = to;
    }
    out
}

#[test]
fn curves_over_65535_points_are_cut_without_overflowing_their_word_counts() {
    let fixed = |p: (f32, f32)| ((p.0 * 65536.0).round() as i32, (p.1 * 65536.0).round() as i32);
    let mid_fx = |a: (i32, i32), b: (i32, i32)| ((a.0 + b.0) / 2, (a.1 + b.1) / 2);
    let glyph_of = |contour: Vec<(f32, f32, bool)>| GlyphMetrics { contours: vec![contour], ..GlyphMetrics::default() };
    let off_pt = |i: usize| (((i % 64) * 2) as f32, (((i / 64) % 64) * 2) as f32);

    // 65,535 points (1 on-curve + 65,534 off-curve): fits in one TT_PRIM_QSPLINE of 65,535 points.
    let mut fits = vec![(0.0, 0.0, true)];
    fits.extend((1..65_535).map(|i| {
        let (x, y) = off_pt(i);
        (x, y, false)
    }));
    let polygons = walk_native_polygons(&glyph_of(fits).native(false));
    assert_eq!(polygons.len(), 1);
    assert_eq!(polygons[0].1.len(), 1);
    assert_eq!((polygons[0].1[0].0, polygons[0].1[0].1.len()), (TT_PRIM_QSPLINE, 65_535));

    // 65,536 points, first on-curve and 65,535 off-curve (#2507: was cpfx == 0).
    let mut one_on = vec![(2.0, 4.0, true)];
    one_on.extend((1..65_536).map(|i| {
        let (x, y) = off_pt(i);
        (x, y, false)
    }));
    let m_one_on = glyph_of(one_on.clone());
    let polygons = walk_native_polygons(&m_one_on.native(false));
    assert_eq!(polygons.len(), 1);
    let (start, ref curves) = polygons[0];
    assert_eq!(start, fixed((2.0, 4.0)));
    assert_eq!(curves.iter().map(|(k, p)| (*k, p.len())).collect::<Vec<_>>(), vec![(TT_PRIM_QSPLINE, 65_535), (TT_PRIM_QSPLINE, 2)]);
    // Cut at the implied on-curve midpoint between the 65,534th and 65,535th off-curve points, closing at start.
    let (c_before, c_after) = (fixed((one_on[65_534].0, one_on[65_534].1)), fixed((one_on[65_535].0, one_on[65_535].1)));
    assert_eq!(*curves[0].1.last().unwrap(), mid_fx(c_before, c_after));
    assert_eq!(curves[1].1, vec![c_after, start]);
    let quads = expand_qsplines(start, curves);
    assert_eq!(quads.len(), 65_535);
    assert_eq!((quads[0].0, quads[0].1), (start, fixed((one_on[1].0, one_on[1].1))));
    assert_eq!(quads[65_533], (mid_fx(fixed((one_on[65_533].0, one_on[65_533].1)), c_before), c_before, mid_fx(c_before, c_after)));
    assert_eq!(quads[65_534], (mid_fx(c_before, c_after), c_after, start));
    // GGO_BEZIER on the same contour: 65,535 cubics (196,605 points) = three TT_PRIM_CSPLINEs of 65,535.
    let bezier = walk_native_polygons(&m_one_on.native(true));
    assert_eq!(bezier[0].1.iter().map(|(k, p)| (*k, p.len())).collect::<Vec<_>>(), vec![(TT_PRIM_CSPLINE, 65_535), (TT_PRIM_CSPLINE, 65_535), (TT_PRIM_CSPLINE, 65_535)]);
    assert_eq!(*bezier[0].1[2].1.last().unwrap(), start);

    // 65,536 points, none on-curve (#2507: was 65,537 points -> cpfx == 1).
    let all_off: Vec<(f32, f32, bool)> = (0..65_536)
        .map(|i| {
            let (x, y) = off_pt(i + 3);
            (x, y, false)
        })
        .collect();
    let m_all_off = glyph_of(all_off.clone());
    let polygons = walk_native_polygons(&m_all_off.native(false));
    assert_eq!(polygons.len(), 1);
    let (start, ref curves) = polygons[0];
    let expected_start = mid_fx(fixed((all_off[65_535].0, all_off[65_535].1)), fixed((all_off[0].0, all_off[0].1)));
    assert_eq!(start, expected_start);
    assert_eq!(curves.iter().map(|(k, p)| (*k, p.len())).collect::<Vec<_>>(), vec![(TT_PRIM_QSPLINE, 65_535), (TT_PRIM_QSPLINE, 3)]);
    let (c_before, c_after, c_last) = (
        fixed((all_off[65_533].0, all_off[65_533].1)),
        fixed((all_off[65_534].0, all_off[65_534].1)),
        fixed((all_off[65_535].0, all_off[65_535].1)),
    );
    assert_eq!(*curves[0].1.last().unwrap(), mid_fx(c_before, c_after));
    assert_eq!(curves[1].1, vec![c_after, c_last, expected_start]);
    let quads = expand_qsplines(start, curves);
    assert_eq!(quads.len(), 65_536);
    assert_eq!(quads[65_533], (mid_fx(fixed((all_off[65_532].0, all_off[65_532].1)), c_before), c_before, mid_fx(c_before, c_after)));
    assert_eq!(quads[65_534], (mid_fx(c_before, c_after), c_after, mid_fx(c_after, c_last)));
    assert_eq!(quads[65_535], (mid_fx(c_after, c_last), c_last, expected_start));
    // GGO_BEZIER on 65,536 off-curve points: 65,536 cubics (196,608 points, was cpfx == 0).
    let bezier = walk_native_polygons(&m_all_off.native(true));
    assert_eq!(
        bezier[0].1.iter().map(|(k, p)| (*k, p.len())).collect::<Vec<_>>(),
        vec![(TT_PRIM_CSPLINE, 65_535), (TT_PRIM_CSPLINE, 65_535), (TT_PRIM_CSPLINE, 65_535), (TT_PRIM_CSPLINE, 3)]
    );
    assert_eq!(*bezier[0].1[3].1.last().unwrap(), expected_start);

    // Runs of on-curve lines: 65,536 points -> 65,535 lines; 65,537 points -> 65,535 + 1 lines.
    let on_65536: Vec<(f32, f32, bool)> = (0..65_536).map(|i| ((i % 97) as f32 + 1.0, ((i / 97) % 97) as f32, true)).collect();
    let p = walk_native_polygons(&glyph_of(on_65536).native(false));
    assert_eq!(p[0].1.iter().map(|(k, pts)| (*k, pts.len())).collect::<Vec<_>>(), vec![(TT_PRIM_LINE, 65_535)]);
    let on_65537: Vec<(f32, f32, bool)> = (0..65_537).map(|i| ((i % 97) as f32 + 1.0, ((i / 97) % 97) as f32, true)).collect();
    let m_lines = glyph_of(on_65537);
    for cubic in [false, true] {
        let p = walk_native_polygons(&m_lines.native(cubic));
        assert_eq!(p[0].1.iter().map(|(k, pts)| (*k, pts.len())).collect::<Vec<_>>(), vec![(TT_PRIM_LINE, 65_535), (TT_PRIM_LINE, 1)]);
    }
}

#[test]
fn get_glyph_outline_cuts_a_65536_point_truetype_contour() {
    use crate::win32::fonts::installed::testing;

    // Build a one-contour TrueType glyph ('A', glyph 1) of 65,536 points.
    let build_ttf = |first_on_curve: bool| {
        let base = testing::font("Spline2507", "Regular", false, &[]);
        let be = |values: &[u16]| values.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
        // 1 contour, bbox 0..64, endPtsOfContours = [65535], 0 instruction bytes.
        let mut glyph = be(&[1, 0, 0, 64, 64, 65_535, 0]);
        // Flags: x-Short (2) | y-Short (4), alternating +/- so points oscillate in (0..=32, 0..=32).
        for i in 0..65_536usize {
            let on = u8::from(first_on_curve && i == 0);
            let sx = if i % 2 == 0 { 0x10 } else { 0 };
            let sy = if (i / 2) % 2 == 0 { 0x20 } else { 0 };
            glyph.push(on | 2 | 4 | sx | sy);
        }
        // 65,536 1-byte x deltas (16), then 65,536 1-byte y deltas (16).
        glyph.extend(core::iter::repeat_n(16u8, 65_536 * 2));
        glyph.resize(glyph.len().next_multiple_of(4), 0);
        let loca: Vec<u8> = [0u32, 0, glyph.len() as u32].into_iter().flat_map(u32::to_be_bytes).collect();
        let mut head = testing::table(&base, "head");
        head[50..52].copy_from_slice(&1u16.to_be_bytes()); // indexToLocFormat = long
        let mut maxp = testing::table(&base, "maxp");
        maxp[6..8].copy_from_slice(&65_535u16.to_be_bytes());
        testing::with_tables(&base, &[("glyf", glyph), ("head", head), ("loca", loca), ("maxp", maxp)])
    };

    for (first_on, expected_qsplines, expected_csplines) in [
        (true, vec![(TT_PRIM_QSPLINE, 65_535), (TT_PRIM_QSPLINE, 2)], vec![(TT_PRIM_CSPLINE, 65_535), (TT_PRIM_CSPLINE, 65_535), (TT_PRIM_CSPLINE, 65_535)]),
        (
            false,
            vec![(TT_PRIM_QSPLINE, 65_535), (TT_PRIM_QSPLINE, 3)],
            vec![(TT_PRIM_CSPLINE, 65_535), (TT_PRIM_CSPLINE, 65_535), (TT_PRIM_CSPLINE, 65_535), (TT_PRIM_CSPLINE, 3)],
        ),
    ] {
        let ttf = build_ttf(first_on);
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let font_va = 0x10_0000;
        let _ = memory.write_bytes(font_va, &ttf);
        let handle = gdi(&ctx, &mut memory, "AddFontMemResourceEx", &[font_va, ttf.len() as u32, 0, 0x500]);
        assert_ne!(handle, 0);
        let hdc = dc_with_font(&ctx, &mut memory, -64, "Spline2507");
        let _ = memory.write_bytes(0x300, &IDENTITY_MAT2);
        let out_va = 0x40_0000;
        for (format, expected) in [(GGO_NATIVE, &expected_qsplines), (GGO_BEZIER, &expected_csplines)] {
            let size = gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, 'A' as u32, format, 0x400, 0, 0, 0x300]);
            assert_ne!(size, GDI_ERROR);
            assert!(size > 500_000);
            assert_eq!(gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, 'A' as u32, format, 0x400, size - 1, out_va, 0x300]), GDI_ERROR);
            assert_eq!(gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, 'A' as u32, format, 0x400, size, out_va, 0x300]), size);
            let bytes = memory.read_bytes(out_va, size as usize).unwrap();
            let polygons = walk_native_polygons(&bytes);
            assert_eq!(polygons.len(), 1);
            let (start, ref curves) = polygons[0];
            assert_eq!(&curves.iter().map(|(k, p)| (*k, p.len())).collect::<Vec<_>>(), expected);
            assert_eq!(*curves.last().unwrap().1.last().unwrap(), start);
            if format == GGO_NATIVE {
                let c_before = curves[0].1[65_533];
                let c_after = curves[1].1[0];
                assert_eq!(curves[0].1[65_534], ((c_before.0 + c_after.0) / 2, (c_before.1 + c_after.1) / 2));
                let quads = expand_qsplines(start, curves);
                assert_eq!(quads.len(), if first_on { 65_535 } else { 65_536 });
                assert_eq!(quads.last().unwrap().2, start);
            }
        }
    }
}

#[test]
fn outline_text_metrics_hold_the_scaled_tables_and_names() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    let size = gdi(&ctx, &mut memory, "GetOutlineTextMetricsW", &[hdc, 0, 0]);
    assert_eq!(gdi(&ctx, &mut memory, "GetOutlineTextMetricsW", &[hdc, size, 0x1000]), size);
    let b = memory.read_bytes(0x1000, size as usize).unwrap();
    let d = |i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    assert_eq!(d(0), size as i32);
    // otmTextMetrics is the TEXTMETRICW.
    assert_eq!((d(4), d(8), d(12)), (19, 15, 4));
    // PANOSE.
    assert_eq!(&b[65..75], &[2, 11, 6, 3, 3, 8, 4, 2, 2, 4]);
    // fsSelection, fsType, caret slope, italic angle, em square.
    assert_eq!((d(76), d(80), d(84), d(88), d(92), d(96)), (64, 0, 1, 0, 0, 2048));
    // Typographic ascent 1556, descent -492, line gap 410.
    assert_eq!((d(100), d(104), d(108)), (12, -4, 3));
    // The font box: -2090,-948 - 3673,2524.
    assert_eq!((d(120), d(124), d(128), d(132)), (-16, 20, 29, -7));
    // Mac ascent, descent, line gap; smallest size 8.
    assert_eq!((d(136), d(140), d(144), d(148)), (15, -4, 0, 8));
    // Subscript 1331 × 1433 at 0, 286; superscript at 0, 983.
    assert_eq!((d(152), d(156), d(160), d(164)), (10, 11, 0, 2));
    assert_eq!((d(176), d(180)), (0, 8));
    // Strikeout 102 at 530; underscore 90 thick, at the post table's
    // position: -40 in Debian's and nixpkgs' DejaVu 2.37, -130 in the copy
    // in fonts/ (which a host with no fonts of its own gets, #167).
    let db = fonts::db();
    let face = db.faces.iter().find(|f| f.win_family == "DejaVu Sans" && f.win_subfamily == "Book").unwrap();
    let underscore = (face.underline_position as f64 * 16.0 / 2048.0).round() as i32;
    assert_eq!((d(184), d(188), d(192), d(196)), (1, 4, 1, underscore));
    let name = |offset: i32| {
        let units: Vec<u16> = b[offset as usize..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        String::from_utf16_lossy(&units)
    };
    assert_eq!((name(d(200)), name(d(204)), name(d(208)), name(d(212))), ("DejaVu Sans".into(), "DejaVu Sans".into(), "Book".into(), "DejaVu Sans".into()));
    // A 64-bit process's structure has 8-byte name offsets at 200.
    let mut memory64 = Sparse::new(8);
    let bytes = dc_font(&ctx, hdc).unwrap().0.outline_text_metrics(true, true);
    let _ = memory64.write_bytes(0, &bytes);
    assert_eq!(memory64.read_u64(200).unwrap() as usize, 232);
    assert_eq!(&bytes[232..234], &[b'D', 0]);
}

#[test]
fn font_data_reads_tables_by_tag() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    let head = u32::from_le_bytes(*b"head");
    assert_eq!(gdi(&ctx, &mut memory, "GetFontData", &[hdc, head, 0, 0, 0]), 54);
    assert_eq!(gdi(&ctx, &mut memory, "GetFontData", &[hdc, head, 12, 0x1000, 4]), 4);
    // The magic number.
    assert_eq!(memory.read_bytes(0x1000, 4).unwrap(), vec![0x5F, 0x0F, 0x3C, 0xF5]);
    // The whole file, from its start.
    let whole = gdi(&ctx, &mut memory, "GetFontData", &[hdc, 0, 0, 0, 0]);
    assert_eq!(whole as usize, dc_font(&ctx, hdc).unwrap().0.data.data.len());
    gdi(&ctx, &mut memory, "GetFontData", &[hdc, 0, 0, 0x1000, 4]);
    assert_eq!(memory.read_bytes(0x1000, 4).unwrap(), vec![0, 1, 0, 0]);
    // A table the font lacks.
    assert_eq!(gdi(&ctx, &mut memory, "GetFontData", &[hdc, u32::from_le_bytes(*b"CFF "), 0, 0, 0]), GDI_ERROR);
}

#[test]
fn kerning_pairs_come_from_the_kern_table_by_character() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    let count = gdi(&ctx, &mut memory, "GetKerningPairsW", &[hdc, 0, 0]);
    assert!(count >= 2727, "{count} pairs");
    assert_eq!(gdi(&ctx, &mut memory, "GetKerningPairsW", &[hdc, count, 0x10000]), count);
    let pairs: Vec<(u16, u16, i32)> = memory
        .read_bytes(0x10000, count as usize * 8)
        .unwrap()
        .chunks_exact(8)
        .map(|c| (u16::from_le_bytes([c[0], c[1]]), u16::from_le_bytes([c[2], c[3]]), i32::from_le_bytes([c[4], c[5], c[6], c[7]])))
        .collect();
    // A V: -131 units; T o: -348.
    assert!(pairs.contains(&('A' as u16, 'V' as u16, -1)));
    assert!(pairs.contains(&('T' as u16, 'o' as u16, -3)));
    // Fewer asked, fewer given.
    assert_eq!(gdi(&ctx, &mut memory, "GetKerningPairsW", &[hdc, 5, 0x10000]), 5);
}

#[test]
fn glyph_indices_follow_the_cmap() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    let text: Vec<u8> = "Ag\u{E000}".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes(0x300, &text);
    assert_eq!(gdi(&ctx, &mut memory, "GetGlyphIndicesW", &[hdc, 0x300, 3, 0x400, 1]), 3);
    assert_eq!(memory.read_bytes(0x400, 6).unwrap(), vec![A as u8, 0, G as u8, 0, 0xFF, 0xFF]);
}

#[test]
fn glyphs_drawn_by_index_fill_their_black_box() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    gdi(&ctx, &mut memory, "PatBlt", &[hdc, 0, 0, 64, 48, 0x00FF_0062]);
    gdi(&ctx, &mut memory, "SetBkMode", &[hdc, 1]);
    gdi(&ctx, &mut memory, "SetTextAlign", &[hdc, 24]); // TA_BASELINE
    let _ = memory.write_bytes(0x300, &(A as u16).to_le_bytes());
    assert_eq!(gdi(&ctx, &mut memory, "ExtTextOutW", &[hdc, 2, 20, ETO_GLYPH_INDEX, 0, 0x300, 1, 0]), 1);
    // The black box is 11 × 12 with its top left 12 above the baseline.
    let (mut x0, mut y0, mut x1, mut y1, mut gray) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN, 0);
    for y in 0..48 {
        for x in 0..64 {
            let pixel = gdi(&ctx, &mut memory, "GetPixel", &[hdc, x as u32, y as u32]);
            if pixel != 0xFFFFFF {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                if pixel != 0 {
                    gray += 1;
                }
            }
        }
    }
    assert!(x0 >= 2 && x1 < 2 + 11 && y0 >= 20 - 12 && y1 < 20, "drawn at {x0},{y0} - {x1},{y1}");
    assert!(x1 - x0 >= 9 && y1 - y0 >= 10);
    // Smoothed edges.
    assert!(gray > 0);
}

#[test]
fn fonts_added_from_memory_are_found_by_name_but_not_listed() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    // OTW's caption font, carried in the binary.
    let caption = include_bytes!("../../../../../binaries/fonts/OTWCAPTION.TTF");
    let _ = memory.write_bytes(0x10000, caption);
    let handle = gdi(&ctx, &mut memory, "AddFontMemResourceEx", &[0x10000, caption.len() as u32, 0, 0x100]);
    assert_ne!(handle, 0);
    assert_eq!(memory.read_u32(0x100), Some(1));
    let family = ctx.shared.borrow().ttfont.private[0].faces[0].0.win_family.clone();
    let hdc = dc_with_font(&ctx, &mut memory, -16, &family);
    let (font, _) = dc_font(&ctx, hdc).unwrap();
    // The program's own copy (no file of the fonts folder).
    assert_eq!(font.face.file, usize::MAX);
    assert!(more_families(&ctx, None).is_empty());
    assert_eq!(gdi(&ctx, &mut memory, "RemoveFontMemResourceEx", &[handle]), 1);
    assert_eq!(gdi(&ctx, &mut memory, "RemoveFontMemResourceEx", &[handle]), 0);
    // Bytes that are no font add nothing.
    assert_eq!(gdi(&ctx, &mut memory, "AddFontMemResourceEx", &[0x100, 64, 0, 0x100]), 0);
}

#[test]
fn added_font_files_are_listed_unless_hidden() {
    let ctx = ApiContext::default();
    let caption = include_bytes!("../../../../../binaries/fonts/OTWCAPTION.TTF").to_vec();
    for (name, enumerable) in [("a.ttf", true), ("b.ttf", false)] {
        let faces = parse_faces(caption.clone());
        ctx.shared.borrow_mut().ttfont.private.push(Private { handle: 0, name: Some(name.into()), enumerable, faces });
    }
    let family = ctx.shared.borrow().ttfont.private[0].faces[0].0.win_family.clone();
    assert_eq!(more_families(&ctx, None), vec![unicode::string_to_ansi(&family)]);
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(0x100, b"A.TTF\0");
    assert_eq!(gdi(&ctx, &mut memory, "RemoveFontResourceA", &[0x100]), 1);
    assert!(more_families(&ctx, None).is_empty());
}

#[test]
fn names_and_pitches_choose_a_face() {
    let db = fonts::db();
    let state = State::default();
    let lf = |face: &str, pitch: u8, italic: bool, weight: i32| LogFont {
        height: -12,
        width: 0,
        escapement: 0,
        weight,
        italic,
        underline: false,
        strike: false,
        charset: 0,
        pitch,
        quality: 0,
        orientation: 0,
        out_precision: 0,
        clip_precision: 0,
        face: face.as_bytes().to_vec(),
    };
    let Some(sans) = db.family_index("Arial") else {
        eprintln!("skipping: no Arial stand-in");
        return;
    };
    let arial = Font::realize(&state, &lf("Arial", 0, false, 400)).unwrap();
    assert!(db.families[sans].faces.iter().any(|&f| db.faces[f].full_name == arial.face.full_name));
    // An unknown name falls back by family: FF_SWISS to Arial's.
    let unknown = Font::realize(&state, &lf("No Such Font", 0x20, false, 400)).unwrap();
    assert_eq!(unknown.face.full_name, arial.face.full_name);
    // Bold picks the bold face; italic an italic or oblique one.
    let bold = Font::realize(&state, &lf("Arial", 0, false, 700)).unwrap();
    assert!(bold.face.weight >= 600);
    let italic = Font::realize(&state, &lf("Arial", 0, true, 400)).unwrap();
    assert!(italic.face.style != 0 || italic.oblique);
}

#[test]
fn a_logfont_selects_a_variable_fonts_named_instance_and_draws_it_there() {
    // #392: Test Var's instances Thin (100), Bold (700) and Black (900)
    // beside its default Regular (400).
    let db = fonts::FontDb::from_bytes(vec![("TESTVAR.TTF".into(), Arc::new(crate::win32::fontvar::test_font::full_variable_font()))]);
    let state = State::default();
    let lf = |face: &str, weight: i32| LogFont {
        height: -10,
        width: 0,
        escapement: 0,
        weight,
        italic: false,
        underline: false,
        strike: false,
        charset: 0,
        pitch: 0,
        quality: 0,
        orientation: 0,
        out_precision: 0,
        clip_precision: 0,
        face: face.as_bytes().to_vec(),
    };
    let regular = Font::realize_in(&db, &state, &lf("Test Var", 400)).unwrap();
    let bold = Font::realize_in(&db, &state, &lf("Test Var", 700)).unwrap();
    let thin = Font::realize_in(&db, &state, &lf("Test Var Thin", 400)).unwrap();
    let black = Font::realize_in(&db, &state, &lf("Test Var Black", 0)).unwrap();
    assert_eq!(
        [&regular, &bold, &thin, &black].map(|f| (f.face.face_name.as_str(), f.face.weight)),
        [("Regular", 400), ("Bold", 700), ("Thin", 100), ("Black", 900)]
    );
    // Glyph 1, a 500-unit square 600 wide at 400, is 660 wide at 700
    // and 700 at 900; its box grows with it (10 pixels an em).
    assert_eq!([&regular, &bold, &black].map(|f| f.data.horizontal(1).0), [600, 660, 700]);
    assert_eq!(regular.glyph_metrics(1, None, false).black.0, 5);
    assert_eq!(black.glyph_metrics(1, None, false).black.0, 6);
    // Black's cell is MVAR's: a Windows ascent of 1000, not 900.
    assert_eq!((regular.face.win_ascent, black.face.win_ascent), (900, 1000));
    // A program's own copy of the font lists the instances too.
    let faces = parse_faces(crate::win32::fontvar::test_font::full_variable_font());
    assert_eq!(faces.iter().map(|(f, d)| (f.face_name.clone(), d.coords.len())).collect::<Vec<_>>(), [
        ("Regular".to_string(), 0),
        ("Thin".to_string(), 1),
        ("Bold".to_string(), 1),
        ("Black".to_string(), 1)
    ]);
}

/// OTW's committed set of fonts: OTW_FONTS_DIR, else fonts/.
fn fetched_fonts() -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("OTW_FONTS_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("fonts"));
    assert!(dir.join("LICENSES").join("FONTS.TXT").is_file(), "no fonts in {} (scripts/fetch-fonts.py re-creates them)", dir.display());
    Some(dir)
}

fn logfont(face: &str, weight: i32, italic: bool) -> LogFont {
    LogFont { height: -16, width: 0, escapement: 0, weight, italic, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() }
}

#[test]
fn the_committed_set_parses_and_stands_in_for_windows_fonts() {
    let Some(dir) = fetched_fonts() else { return };
    // Every font of the manifest is there and parses here (TrueType, or
    // CFF outlines), under the Windows family the manifest says.
    let manifest = include_str!("../../../../../scripts/fonts.manifest");
    let mut count = 0;
    for line in manifest.lines().filter(|l| l.trim().starts_with("font ")) {
        let fields: Vec<&str> = line.split('|').map(str::trim).collect();
        let (file, family) = (fields[3], fields[4]);
        let bytes = std::fs::read(dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        let faces = parse_faces(bytes);
        // One face; a variable font's named instances after it (#392):
        // Noto Emoji's Light and Bold beside its default Regular.
        let instances: Vec<&str> = faces[1..].iter().map(|(f, _)| f.face_name.as_str()).collect();
        assert_eq!(instances, if file == "NotoEmoji-Regular.ttf" { vec!["Light", "Bold"] } else { vec![] }, "{file}");
        let (face, data) = &faces[0];
        assert_eq!(face.win_family, family, "{file}");
        assert!(data.glyph_count() > 1, "{file}");
        // A glyph with an outline: a letter, else a symbol at U+F0xx.
        let code = ['A' as u32, 0x4E2D, 0x1F600, 0xF06C, 0xF041].into_iter().find(|&c| data.glyph_index(c) != 0).unwrap_or_else(|| panic!("{file}: no glyph"));
        assert!(!data.outline(data.glyph_index(code)).is_empty(), "{file}: U+{code:04X} has no outline");
        count += 1;
    }
    assert!(count >= 40, "{count} fonts");
    let db = fonts::FontDb::load(&[dir]);
    let state = State::default();
    // GDI: CreateFont with the Windows names.
    let gdi = |name: &str, weight: i32| Font::realize_in(&db, &state, &logfont(name, weight, false)).unwrap();
    for (name, weight, full_name) in [
        ("Arial", 400, "Liberation Sans"),
        ("Times New Roman", 700, "Liberation Serif Bold"),
        ("Courier New", 400, "Liberation Mono"),
        ("Calibri", 400, "Carlito Regular"),
        ("Calibri", 700, "Carlito Bold"),
        ("Cambria", 400, "Caladea Regular"),
        ("Georgia", 400, "Gelasio Regular"),
        ("Segoe UI", 400, "Selawik"),
        ("Segoe UI", 700, "Selawik Bold"),
        ("Segoe UI Semibold", 400, "Selawik Semibold"),
        ("Segoe UI Light", 400, "Selawik Light"),
        ("Consolas", 400, "Inconsolata SemiExpanded"),
        ("Consolas", 700, "Inconsolata SemiExpanded Bold"),
        ("Tahoma", 400, "Tahoma"),
        ("MS Shell Dlg 2", 400, "Tahoma"),
        // Microsoft Sans Serif: one face, which bold emboldens (#1261).
        ("MS Shell Dlg", 400, "Liberation Sans"),
        ("MS Shell Dlg", 700, "Liberation Sans"),
        ("Verdana", 400, "DejaVu Sans"),
        ("Symbol", 400, "Symbol"),
        ("Wingdings", 400, "Wingdings"),
        ("SimSun", 400, "Droid Sans Fallback"),
        ("MS Gothic", 400, "Droid Sans Fallback"),
        ("Malgun Gothic", 400, "NanumGothic"),
        ("Segoe UI Emoji", 400, "Noto Emoji Regular"),
    ] {
        assert_eq!(gdi(name, weight).face.full_name, full_name, "{name} {weight}");
    }
    // Their characters: CJK, emoji, Symbol's Greek and Wingdings' check
    // mark at the codes programs use (0x61 'a' is alpha in Symbol).
    let has = |name: &str, code: u32| {
        let font = gdi(name, 400);
        let glyph = font.glyph(code);
        glyph != 0 && !font.data.outline(glyph).is_empty()
    };
    assert!(has("SimSun", 0x4E2D) && has("MS Gothic", 0x3042) && has("Malgun Gothic", 0xAC00));
    assert!(has("Segoe UI Emoji", 0x1F600));
    assert!(has("Symbol", 'a' as u32) && has("Wingdings", 0xFC));
    // Metric-compatible: Carlito's advances are Calibri's ('a' 981 of
    // 2048), Liberation Sans' Arial's ('a' 1139); Consolas' advance is
    // 0.55 em (1126 of 2048).
    let advance = |name: &str, c: char| {
        let font = gdi(name, 400);
        font.data.horizontal(font.glyph(c as u32)).0 as f32 / font.data.units_per_em as f32 * 2048.0
    };
    assert_eq!(advance("Calibri", 'a'), 981.0);
    assert_eq!(advance("Arial", 'a'), 1139.0);
    assert!((advance("Consolas", 'M') - 1126.4).abs() < 1.0, "{}", advance("Consolas", 'M'));
    // DirectWrite finds the same families.
    for (name, family) in [("Calibri", "Carlito"), ("Segoe UI", "Selawik"), ("Consolas", "Inconsolata"), ("MS Shell Dlg 2", "Tahoma")] {
        let index = db.family_index(name).unwrap_or_else(|| panic!("{name}"));
        let face = db.best_match(index, 400, 5, 0).unwrap();
        assert_eq!(db.faces[face].family, family, "{name}");
    }
}

/// The family of the font each glyph of linked text comes from.
fn linked_families(db: &fonts::FontDb, face: &str, weight: i32, text: &str) -> (Linked, Vec<String>) {
    let state = State::default();
    let lf = logfont(face, weight, false);
    let base = Font::realize_in(db, &state, &lf).unwrap();
    let units: Vec<u16> = text.encode_utf16().collect();
    let linked = link_text(db, &state, &lf, &base, &units);
    let families = linked.glyphs.iter().map(|g| linked.fonts[g.font].face.family.clone()).collect();
    (linked, families)
}

#[test]
fn a_latin_face_takes_chinese_korean_and_emoji_from_its_linked_fonts() {
    // Selawik (Segoe UI) has 348 characters, Latin alone (#107).
    let Some(dir) = fetched_fonts() else { return };
    let db = fonts::FontDb::load(&[dir]);
    let (linked, families) = linked_families(&db, "Segoe UI", 400, "Hi 中文 한국어 😀 жΣ");
    let expected = [
        "Selawik", "Selawik", "Selawik", // "Hi "
        "Droid Sans Fallback", "Droid Sans Fallback", "Selawik", // "中文 "
        "NanumGothic", "NanumGothic", "NanumGothic", "Selawik", // "한국어 "
        "Noto Emoji", "Selawik", // "😀 ": one glyph for the pair
        "DejaVu Sans", "DejaVu Sans", // Cyrillic, Greek
    ];
    assert_eq!(families, expected);
    assert_eq!(linked.starts[10..12], [10, 12], "the emoji's pair is one glyph");
    for (g, family) in linked.glyphs.iter().zip(&families) {
        assert!(g.visible && g.glyph != 0, "{family}: a glyph");
    }
    // At the DC font's em, whatever each font's own cell.
    assert!(linked.fonts.iter().all(|f| f.ppem == 16.0));
    // Bold text links to the bold faces.
    let (linked, _) = linked_families(&db, "Segoe UI", 700, "Aж");
    assert_eq!(linked.fonts[linked.glyphs[1].font].face.full_name, "DejaVu Sans Bold");
}

#[test]
fn a_cjk_face_takes_latin_from_liberation_sans() {
    // Droid Sans Fallback (MS Gothic) has no Latin letters: FONTS.EXE's
    // CJK lines lost their labels (#107).
    let Some(dir) = fetched_fonts() else { return };
    let db = fonts::FontDb::load(&[dir]);
    let (linked, families) = linked_families(&db, "MS Gothic", 400, "Ab日本語한");
    assert_eq!(&families[..2], ["Liberation Sans", "Liberation Sans"]);
    assert_eq!(&families[2..5], ["Droid Sans Fallback"; 3]);
    // Droid Sans Fallback's few Hangul syllables are passed over: Korean
    // is Nanum Gothic's, whole.
    assert_eq!(families[5], "NanumGothic");
    assert!(linked.glyphs.iter().all(|g| g.glyph != 0));
    // Korean's own face keeps what it has; emoji are linked.
    let (_, families) = linked_families(&db, "Malgun Gothic", 400, "A한😀");
    assert_eq!(families, ["NanumGothic", "NanumGothic", "Noto Emoji"]);
}

#[test]
fn what_no_font_has_is_the_faces_missing_glyph_and_symbols_are_not_linked() {
    let Some(dir) = fetched_fonts() else { return };
    let db = fonts::FontDb::load(&[dir]);
    // A private-use character: nobody's.
    let (linked, families) = linked_families(&db, "Segoe UI", 400, "a\u{E123}b");
    assert_eq!(families, ["Selawik"; 3]);
    assert_eq!(linked.glyphs[1], LinkedGlyph { font: 0, glyph: 0, visible: true });
    // A variation selector stays with the character before it, and is
    // not drawn as a box: its font's empty glyph, or nothing.
    let (linked, families) = linked_families(&db, "Segoe UI", 400, "\u{263A}\u{FE0F}");
    assert_eq!(families[0], families[1]);
    let selector = linked.glyphs[1];
    assert!(!selector.visible || linked.fonts[selector.font].data.outline(selector.glyph).is_empty());
    let (linked, _) = linked_families(&db, "Segoe UI", 400, "a\u{FE0F}");
    assert!(!linked.glyphs[1].visible, "Selawik has no selector");
    // Symbol's codes are not characters: nothing is linked to it.
    let (linked, _) = linked_families(&db, "Symbol", 400, "a中");
    assert_eq!(linked.fonts.len(), 1);
    assert_eq!(linked.glyphs[1].glyph, 0);
}

#[test]
fn linked_glyphs_are_laid_out_on_the_dc_fonts_baseline_with_their_own_advances() {
    let Some(dir) = fetched_fonts() else { return };
    let db = fonts::FontDb::load(&[dir]);
    let (linked, _) = linked_families(&db, "Segoe UI", 400, "a中");
    let attrs = DcAttrs::default();
    let run = layout_linked(&linked.fonts, &attrs, 0, 0, &linked.glyphs, None, false);
    let (a, han) = (linked.glyphs[0], linked.glyphs[1]);
    let a_width = linked.fonts[0].advance(a.glyph);
    let width = a_width + linked.fonts[han.font].advance(han.glyph);
    let (left, top, right, bottom, baseline) = run.cell.unwrap();
    let tm = linked.fonts[0].text_metrics();
    assert_eq!((left, right, top, bottom, baseline), (0, width, 0, tm.height, tm.ascent));
    // 中's outline is right of 'a', about an em (16 pixels) wide.
    let xs: Vec<f32> = run.contours.iter().flatten().map(|p| p.0).filter(|&x| x >= a_width as f32).collect();
    assert!(!xs.is_empty());
    let span = xs.iter().cloned().fold(f32::MIN, f32::max) - xs.iter().cloned().fold(f32::MAX, f32::min);
    assert!(span > 10.0 && span < 17.0, "中 is {span} wide");
    // lpDx per code unit: a surrogate pair's two make one glyph's.
    assert_eq!(glyph_dx(&[5, 7, 3, 9], &[0, 1, 3], 4, false), [5, 10, 9]);
    assert_eq!(glyph_dx(&[1, 2, 3, 4, 5, 6], &[0, 1], 3, true), [1, 2, 8, 10]);
}

#[test]
fn only_text_past_latin_1_leaves_the_bitmap_faces() {
    assert!(!beyond_bitmap(&"Caf\u{E9} \u{FF}".encode_utf16().collect::<Vec<_>>()));
    assert!(beyond_bitmap(&"Segoe UI: \u{4E2D}".encode_utf16().collect::<Vec<_>>()));
    assert!(beyond_bitmap(&"\u{2026}".encode_utf16().collect::<Vec<_>>()));
    // A right-to-left paragraph of the face's own characters goes the
    // wide way too when it can be ordered differently (#817).
    let w = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    assert!(bitmap_goes_wide(&w("abc."), true) && !bitmap_goes_wide(&w("abc."), false) && !bitmap_goes_wide(&w("abc"), true));
}

// ── Glyph outlines as figures (moved from dwrite, #403) ────────────────

fn close(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
}

#[test]
fn straight_contours_become_closed_figures_of_lines() {
    // A square in font units, y up; DIPs have y down.
    let square = vec![(0.0, 0.0, true), (10.0, 0.0, true), (10.0, 10.0, true), (0.0, 10.0, true)];
    let figures = outline_figures(&[square], |x, y| (x, -y));
    assert_eq!(figures.len(), 1);
    assert_eq!(figures[0].start, (0.0, 0.0));
    assert_eq!(
        figures[0].segments,
        [Segment::Line((10.0, 0.0)), Segment::Line((10.0, -10.0)), Segment::Line((0.0, -10.0)), Segment::Line((0.0, 0.0))]
    );
}

#[test]
fn curves_become_cubic_beziers() {
    // A quadratic curve through an off-curve point: the cubic one's
    // controls are two thirds of the way to it from each end.
    let arch = vec![(0.0, 0.0, true), (15.0, 30.0, false), (30.0, 0.0, true)];
    let figures = outline_figures(&[arch], |x, y| (x, y));
    let Segment::Bezier(c1, c2, end) = figures[0].segments[0] else { panic!("{:?}", figures[0].segments) };
    assert!(close(c1, (10.0, 20.0)) && close(c2, (20.0, 20.0)) && close(end, (30.0, 0.0)));
    assert_eq!(figures[0].segments[1], Segment::Line((0.0, 0.0)), "closed back to the start");
}

#[test]
fn an_on_curve_point_is_implied_between_two_off_curve_ones() {
    // Every point off the curve (a TrueType circle can be so): the
    // figure starts between the last and the first, and each curve
    // ends half way between two controls.
    let diamond = vec![(10.0, 0.0, false), (20.0, 10.0, false), (10.0, 20.0, false), (0.0, 10.0, false)];
    let figures = outline_figures(&[diamond], |x, y| (x, y));
    let figure = &figures[0];
    assert!(close(figure.start, (5.0, 5.0)));
    let ends: Vec<(f32, f32)> = figure
        .segments
        .iter()
        .map(|s| match s {
            Segment::Bezier(_, _, end) => *end,
            Segment::Line(p) => panic!("a line to {p:?}"),
        })
        .collect();
    assert_eq!(ends.len(), 4, "{ends:?}");
    for (end, want) in ends.iter().zip([(15.0, 5.0), (15.0, 15.0), (5.0, 15.0), (5.0, 5.0)]) {
        assert!(close(*end, want), "{ends:?}");
    }
}

// ── Text by character in a TrueType font (#47) ─────────────────────────

fn user(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn wide(memory: &mut Sparse, va: u32, text: &str) -> u32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let bytes: Vec<u8> = units.iter().chain([&0]).flat_map(|u| u.to_le_bytes()).collect();
    let _ = memory.write_bytes(va, &bytes);
    units.len() as u32
}

fn i32s(memory: &mut Sparse, va: u32, n: usize) -> Vec<i32> {
    memory.read_bytes(va, n * 4).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

/// The inked pixels' box (left, top, right, bottom, inclusive) and how
/// many of them are grey, on a white 64 × 48 DC.
fn inked(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> Option<(i32, i32, i32, i32, usize)> {
    let (mut x0, mut y0, mut x1, mut y1, mut gray) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN, 0);
    for y in 0..48 {
        for x in 0..64 {
            let pixel = gdi(ctx, memory, "GetPixel", &[hdc, x as u32, y as u32]);
            if pixel != 0xFFFFFF {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                gray += usize::from(pixel != 0);
            }
        }
    }
    (x0 <= x1).then_some((x0, y0, x1, y1, gray))
}

fn white(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) {
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, 64, 48, 0x00FF_0062]);
    gdi(ctx, memory, "SetBkMode", &[hdc, 1]);
}

#[test]
fn a_logfont_naming_a_truetype_family_leaves_the_bitmap_faces_and_raster_names_keep_them() {
    let db = fonts::db();
    let state = State::default();
    let named = |face: &str| names_truetype(db, &state, &logfont(face, 400, false));
    // No name and a name no font has are TrueType too, Arial on Windows
    // (hfont1181.c, hfont1252.c, #1252: `mapping_tests`).
    for face in ["DejaVu Sans", "Arial", "Times New Roman", "Courier New", "Segoe UI", "Tahoma", "MS Shell Dlg", "MS Shell Dlg 2", "Liberation Mono", "", "  ", "No Such Font"] {
        assert!(named(face), "{face:?} is TrueType");
    }
    for face in ["System", "MS Sans Serif", "ms sans serif", "Courier", "Fixedsys", "Small Fonts"] {
        assert!(!named(face), "{face:?} keeps the bitmap faces");
    }
    // Terminal is itself at DEFAULT_CHARSET and OEM_CHARSET, Arial at
    // ANSI_CHARSET (raster1290.c, #1394: `raster_charset_tests`).
    assert!(!names_truetype(db, &state, &LogFont { charset: 255, ..logfont("Terminal", 400, false) }));
    assert_eq!(named("Terminal"), !db.faces.is_empty());
    // The program's own fonts by name.
    let mut added = State::default();
    let bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fonts/DejaVuSans.ttf"));
    if let Ok(bytes) = bytes {
        let empty = fonts::FontDb::load(&[]);
        assert!(!names_truetype(&empty, &State::default(), &logfont("DejaVu Sans", 400, false)));
        added.private.push(Private { handle: 1, name: None, enumerable: false, faces: parse_faces(bytes) });
        assert!(names_truetype(&empty, &added, &logfont("DejaVu Sans", 400, false)));
    }
}

#[test]
fn get_text_metrics_is_the_outline_metrics_text_metrics_and_the_raster_fonts_keep_theirs() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    assert_eq!(gdi(&ctx, &mut memory, "GetTextMetricsW", &[hdc, 0x800]), 1);
    let tm_w = memory.read_bytes(0x800, 60).unwrap();
    let size = gdi(&ctx, &mut memory, "GetOutlineTextMetricsW", &[hdc, 0, 0]);
    assert_eq!(gdi(&ctx, &mut memory, "GetOutlineTextMetricsW", &[hdc, size, 0x1000]), size);
    let otm = memory.read_bytes(0x1004, 60).unwrap();
    assert_eq!(tm_w, otm, "TEXTMETRICW is otmTextMetrics");
    // 19 high, ascent 15; TMPF_TRUETYPE | TMPF_VECTOR | variable pitch, FF_SWISS.
    assert_eq!(i32s(&mut memory, 0x800, 2), [19, 15]);
    assert_eq!(tm_w[55], 0x27);
    assert_eq!(gdi(&ctx, &mut memory, "GetTextMetricsA", &[hdc, 0x900]), 1);
    assert_eq!(memory.read_bytes(0x900, 56).unwrap(), dc_font(&ctx, hdc).unwrap().0.text_metrics().bytes_a());
    // MS Sans Serif is a raster font: OTW's bitmap face's metrics, not TrueType.
    let raster = dc_with_font(&ctx, &mut memory, -11, "MS Sans Serif");
    assert_eq!(gdi(&ctx, &mut memory, "GetTextMetricsA", &[raster, 0x900]), 1);
    let tm_a = memory.read_bytes(0x900, 56).unwrap();
    assert_eq!(tm_a[51] & 4, 0, "no TMPF_TRUETYPE");
}

#[test]
fn extents_and_character_widths_are_the_truetype_advances() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    let font = dc_font(&ctx, hdc).unwrap().0;
    let advance = |c: char| font.advance(font.glyph(c as u32));
    let expected = advance('A') + 2 * advance('g') + advance('.');
    // 'A' 1401, 'g' 1300, '.' 651 units at 16/2048: 11, 10, 5.
    assert_eq!((advance('A'), advance('g'), advance('.')), (11, 10, 5));
    let n = wide(&mut memory, 0x600, "Agg.");
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[hdc, 0x600, n, 0x700]), 1);
    assert_eq!(i32s(&mut memory, 0x700, 2), [expected, 19]);
    let _ = memory.write_bytes(0x680, b"Agg.");
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[hdc, 0x680, 4, 0x700]), 1);
    assert_eq!(i32s(&mut memory, 0x700, 2), [expected, 19]);
    // GetTextExtentExPoint: the running extents, and what fits in 25.
    // With lpnFit the extents of the characters that fit alone are
    // written (Windows, #829, run 50315332375: nMaxExtent 0 fits none
    // and leaves alpDx as it was); without it, all of them.
    let _ = memory.write_bytes(0x750, &[0xEE; 16]);
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentExPointA", &[hdc, 0x680, 4, 25, 0x740, 0x750, 0x770]), 1);
    assert_eq!(i32s(&mut memory, 0x750, 4), [11, 21, -286331154, -286331154]);
    assert_eq!(i32s(&mut memory, 0x740, 1), [2]);
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentExPointA", &[hdc, 0x680, 4, 0, 0x740, 0x750, 0x770]), 1);
    assert_eq!((i32s(&mut memory, 0x740, 1), i32s(&mut memory, 0x750, 1), i32s(&mut memory, 0x770, 1)), (vec![0], vec![11], vec![36]));
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentExPointA", &[hdc, 0x680, 4, 0, 0, 0x750, 0x770]), 1);
    assert_eq!(i32s(&mut memory, 0x750, 4), [11, 21, 31, 36]);
    // GetCharWidth(32) A and W, by character.
    for name in ["GetCharWidth32W", "GetCharWidthW", "GetCharWidth32A", "GetCharWidthA"] {
        assert_eq!(gdi(&ctx, &mut memory, name, &[hdc, 'f' as u32, 'h' as u32, 0x780]), 1, "{name}");
        assert_eq!(i32s(&mut memory, 0x780, 3), [advance('f'), advance('g'), advance('h')], "{name}");
    }
    // 0xE9 is é in the code page.
    assert_eq!(gdi(&ctx, &mut memory, "GetCharWidth32A", &[hdc, 0xE9, 0xE9, 0x780]), 1);
    assert_eq!(i32s(&mut memory, 0x780, 1), [advance('\u{E9}')]);
    // GetCharABCWidths: the glyph metrics' A, B and C, adding up to the advance.
    assert_eq!(gdi(&ctx, &mut memory, "GetCharABCWidthsW", &[hdc, 'A' as u32, 'A' as u32, 0x780]), 1);
    let abc = i32s(&mut memory, 0x780, 3);
    let (a, b, c) = font.abc(font.glyph('A' as u32));
    assert_eq!(abc, [a, b as i32, c]);
    assert_eq!(abc.iter().sum::<i32>(), advance('A'));
    // SetTextCharacterExtra adds its space after each character.
    gdi(&ctx, &mut memory, "SetTextCharacterExtra", &[hdc, 2]);
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[hdc, 0x600, n, 0x700]), 1);
    assert_eq!(i32s(&mut memory, 0x700, 1), [expected + 8]);
}

#[test]
fn text_by_character_is_drawn_where_it_is_measured() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    let n = wide(&mut memory, 0x600, "AV");
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[hdc, 0x600, n, 0x700]), 1);
    let width = i32s(&mut memory, 0x700, 1)[0];
    white(&ctx, &mut memory, hdc);
    assert_eq!(gdi(&ctx, &mut memory, "TextOutW", &[hdc, 2, 2, 0x600, n]), 1);
    let (x0, y0, x1, y1, gray) = inked(&ctx, &mut memory, hdc).expect("drawn");
    // Inside the cell: 'A' and 'V' are cap height (1493 units, 12 pixels)
    // under the 15-pixel ascent.
    // From the origin to the text's 22: smoothed, DejaVu Sans' V has a
    // box of 13 pixels for its advance of 11, one before it and one
    // after (Windows' box, testdata/fontink-windows.txt), but the one
    // after is a sixteenth covered, which TextOut leaves as it was
    // (`smoothed_alpha`, #966).
    assert_eq!((width, x0, x1), (22, 2, 2 + 21), "drawn at {x0}..{x1} for {width}");
    assert!(y0 >= 2 + 15 - 12 - 1 && y1 < 2 + 15, "rows {y0}..{y1}");
    assert!(gray > 0, "smoothed");
    // TextOutA, ExtTextOutA and ExtTextOutW draw the same pixels.
    let shot = |memory: &mut Sparse| (0..48 * 64).map(|i| gdi(&ctx, memory, "GetPixel", &[hdc, i % 64, i / 64])).collect::<Vec<_>>();
    let drawn = shot(&mut memory);
    let _ = memory.write_bytes(0x680, b"AV");
    for (name, args) in [("TextOutA", vec![hdc, 2, 2, 0x680, 2]), ("ExtTextOutA", vec![hdc, 2, 2, 0, 0, 0x680, 2, 0]), ("ExtTextOutW", vec![hdc, 2, 2, 0, 0, 0x600, 2, 0])] {
        white(&ctx, &mut memory, hdc);
        assert_eq!(gdi(&ctx, &mut memory, name, &args), 1);
        assert!(shot(&mut memory) == drawn, "{name} draws as TextOutW");
    }
    // TA_UPDATECP: the current position moves by the measured width,
    // with SetTextCharacterExtra's space too.
    gdi(&ctx, &mut memory, "SetTextCharacterExtra", &[hdc, 3]);
    gdi(&ctx, &mut memory, "SetTextAlign", &[hdc, 1]);
    gdi(&ctx, &mut memory, "MoveToEx", &[hdc, 0, 0, 0]);
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[hdc, 0x600, n, 0x700]), 1);
    let width = i32s(&mut memory, 0x700, 1)[0];
    gdi(&ctx, &mut memory, "TextOutW", &[hdc, 0, 0, 0x600, n]);
    gdi(&ctx, &mut memory, "GetCurrentPositionEx", &[hdc, 0x720]);
    assert_eq!(i32s(&mut memory, 0x720, 2), [width, 0]);
}

#[test]
fn draw_text_measures_and_draws_lines_in_the_truetype_font() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    let rect = |memory: &mut Sparse, r: [i32; 4]| {
        let bytes: Vec<u8> = r.iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = memory.write_bytes(0x900, &bytes);
    };
    // DT_CALCRECT: as wide as the extent, a line of tmHeight per line.
    let n = wide(&mut memory, 0x600, "Agg.\nA");
    rect(&mut memory, [0, 0, 64, 48]);
    assert_eq!(user(&ctx, &mut memory, "DrawTextW", &[hdc, 0x600, n, 0x900, 0x400]), 38);
    assert_eq!(i32s(&mut memory, 0x900, 4), [0, 0, 36, 38]);
    let _ = memory.write_bytes(0x680, b"Agg.\nA\0");
    rect(&mut memory, [0, 0, 64, 48]);
    assert_eq!(user(&ctx, &mut memory, "DrawTextA", &[hdc, 0x680, u32::MAX, 0x900, 0x400]), 38);
    assert_eq!(i32s(&mut memory, 0x900, 4), [0, 0, 36, 38]);
    // Drawn: centred in the rectangle, the ink within the measured line.
    white(&ctx, &mut memory, hdc);
    let n = wide(&mut memory, 0x600, "Agg.");
    rect(&mut memory, [0, 4, 64, 40]);
    assert_eq!(user(&ctx, &mut memory, "DrawTextW", &[hdc, 0x600, n, 0x900, 0x21]), 19); // DT_CENTER | DT_SINGLELINE
    let (x0, y0, x1, y1, _) = inked(&ctx, &mut memory, hdc).expect("drawn");
    let left = (64 - 36) / 2;
    assert!(x0 >= left && x1 < left + 36 && y0 >= 4 && y1 < 4 + 19, "drawn at {x0},{y0} - {x1},{y1}");
    // Clipped to the rectangle without DT_NOCLIP.
    white(&ctx, &mut memory, hdc);
    rect(&mut memory, [0, 4, 15, 40]);
    user(&ctx, &mut memory, "DrawTextW", &[hdc, 0x600, n, 0x900, 0x20]);
    let (_, _, x1, _, _) = inked(&ctx, &mut memory, hdc).expect("drawn");
    assert!(x1 < 15);
}

#[test]
fn a_face_without_bold_is_emboldened_a_pixel_wider() {
    let db = fonts::db();
    let state = State::default();
    let regular = Font::realize_in(db, &state, &logfont("Symbol", 400, false)).expect("Symbol");
    if regular.face.weight > 550 || !regular.face.full_name.contains("Symbol") {
        eprintln!("skipping: no regular-only Symbol face");
        return;
    }
    let mut lf = logfont("Symbol", 700, false);
    lf.height = -16;
    let bold = Font::realize_in(db, &state, &lf).unwrap();
    lf.weight = 400;
    let regular = Font::realize_in(db, &state, &lf).unwrap();
    assert!(bold.bold && !regular.bold);
    let glyph = regular.glyph('S' as u32);
    assert_ne!(glyph, 0);
    assert_eq!(bold.advance(glyph), regular.advance(glyph) + 1);
    let (tm_bold, tm) = (bold.text_metrics(), regular.text_metrics());
    assert_eq!((tm_bold.weight, tm_bold.average_width, tm_bold.max_width, tm_bold.height), (700, tm.average_width + 1, tm.max_width + 1, tm.height));
    let (gb, gr) = (bold.glyph_metrics(glyph, None, false), regular.glyph_metrics(glyph, None, false));
    assert_eq!((gb.black.0, gb.increment.0, gb.origin), (gr.black.0 + 1, gr.increment.0 + 1, gr.origin));
    // A face with its own bold is not emboldened.
    let dejavu = Font::realize_in(db, &state, &logfont("DejaVu Sans", 700, false)).unwrap();
    assert!(!dejavu.bold && dejavu.face.weight >= 600);
}

#[test]
fn tahomas_vdmx_gives_the_em_and_cell_of_a_height() {
    let db = fonts::db();
    let state = State::default();
    let at = |height: i32| {
        let mut lf = logfont("Tahoma", 400, false);
        lf.height = height;
        Font::realize_in(db, &state, &lf).unwrap()
    };
    if at(-12).data.table(b"VDMX").is_none() {
        eprintln!("skipping: no Tahoma with a VDMX table");
        return;
    }
    // VDMX (1:1): ppem 12 → yMax 13, yMin -3; 15 → 16, -4; 16 → 17, -4.
    // A cell of 20 is the largest em whose cell fits: 15 (16 + 4), not
    // the 17 that 20 · 2048 / (2049 + 423) rounds to.
    let font = at(20);
    assert_eq!(font.ppem, 15.0);
    let tm = font.text_metrics();
    assert_eq!((tm.height, tm.ascent, tm.descent, tm.internal_leading), (20, 16, 4, 5));
    // An em of 12 asked for as Tahoma has Windows' Tahoma's cell (14: 12
    // and 2, width1377.c, #1377), not its record's 16.
    let tm = at(-12).text_metrics();
    assert_eq!((tm.height, tm.ascent, tm.descent, tm.internal_leading), (14, 12, 2, 2));
    // GetTextMetrics and the outline metrics agree.
    assert_eq!(at(-12).outline_text_metrics(true, false)[4..64], tm.bytes_w()[..]);
}

/// #481: a control's text in a TrueType font (`draw_text_at`) is drawn
/// as TextOut draws it, within the width `ansi_width` gives it, in the
/// colour asked; the DC's own colour, background mode and alignment are
/// left as they were.
#[test]
fn a_controls_text_is_drawn_as_textout_draws_it_and_measured_so() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    let font = handle_font(&ctx.shared.borrow(), ctx.shared.borrow().gdi.dcs[&hdc].attrs.font).expect("TrueType");
    let _ = memory.write_bytes(0x680, b"AV");
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[hdc, 0x680, 2, 0x700]), 1);
    assert_eq!(font.ansi_width(b"AV"), i32s(&mut memory, 0x700, 1)[0]);
    white(&ctx, &mut memory, hdc);
    gdi(&ctx, &mut memory, "TextOutA", &[hdc, 2, 2, 0x680, 2]);
    let shot = |memory: &mut Sparse| (0..48 * 64).map(|i| gdi(&ctx, memory, "GetPixel", &[hdc, i % 64, i / 64])).collect::<Vec<_>>();
    let drawn = shot(&mut memory);
    white(&ctx, &mut memory, hdc);
    gdi(&ctx, &mut memory, "SetTextColor", &[hdc, 0x0000FF]);
    gdi(&ctx, &mut memory, "SetBkMode", &[hdc, 2]);
    gdi(&ctx, &mut memory, "SetTextAlign", &[hdc, 0x18]); // TA_BASELINE
    let before = ctx.shared.borrow().gdi.dcs[&hdc].attrs.clone();
    draw_text_at(&ctx, &mut memory, hdc, 2, 2, &unicode::ansi_to_wide(b"AV"), 0);
    assert!(shot(&mut memory) == drawn, "drawn as TextOutA in black at the top-left");
    let after = ctx.shared.borrow().gdi.dcs[&hdc].attrs.clone();
    assert_eq!((after.text_color, after.bk_mode, after.text_align), (before.text_color, before.bk_mode, before.text_align));
}

#[test]
fn a_fonts_empty_missing_glyph_is_drawn_as_a_box() {
    // #708: MIXTEXT.EXE's "box \u{E123} here" in Segoe UI (Selawik) showed
    // a gap: Selawik's .notdef has no outline. Windows draws a box.
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "Segoe UI");
    let Some((font, _)) = dc_font(&ctx, hdc).filter(|(f, _)| f.face.family == "Selawik") else {
        eprintln!("skipping: Selawik is not in the fonts folder");
        return;
    };
    assert!(font.data.outline(0).is_empty(), "Selawik's missing glyph is empty");
    let boxed = outline_or_box(&font, 0);
    assert_eq!(boxed.len(), 2, "a box: its outside and its hole");
    // Other glyphs are the font's own.
    let a = font.glyph('a' as u32);
    assert_eq!(outline_or_box(&font, a), font.data.outline(a));
    white(&ctx, &mut memory, hdc);
    let n = wide(&mut memory, 0x600, "\u{E123}");
    assert_eq!(gdi(&ctx, &mut memory, "TextOutW", &[hdc, 4, 4, 0x600, n]), 1);
    let (x0, y0, x1, y1, _) = inked(&ctx, &mut memory, hdc).expect("a box is drawn");
    assert!(x1 - x0 >= 3 && y1 - y0 >= 6, "a box {x0},{y0} - {x1},{y1}");
    // Hollow: its middle is not inked.
    let middle = gdi(&ctx, &mut memory, "GetPixel", &[hdc, ((x0 + x1) / 2) as u32, ((y0 + y1) / 2) as u32]);
    assert_eq!(middle, 0xFFFFFF);
    // Within the advance GetTextExtentPoint32W gives it.
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[hdc, 0x600, n, 0x700]), 1);
    let width = i32s(&mut memory, 0x700, 1)[0];
    assert!(x0 >= 4 && x1 < 4 + width.max(1), "{x0}..{x1} in {width}");
}

/// #719: in a TrueType font TabbedTextOutW and GetTabbedTextExtentW take
/// each piece's width from the font and the fonts linked to it, as
/// GetTextExtentPoint32W does, with the tab stops given.
#[test]
fn tabbed_text_w_measures_pieces_in_the_truetype_font_with_its_tab_stops() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -11, "DejaVu Sans");
    let line = "Za\u{17C}\u{F3}\u{142}\u{107}\t\u{6F22}\tx";
    let n = wide(&mut memory, 0x600, line);
    let widths: Vec<i32> = line
        .split('\t')
        .map(|piece| {
            let k = wide(&mut memory, 0x800, piece);
            gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[hdc, 0x800, k, 0x700]);
            i32s(&mut memory, 0x700, 1)[0]
        })
        .collect();
    let height = dc_font(&ctx, hdc).unwrap().0.text_metrics().height;
    // Two tab stops: 40, 52 (past them: the default ones).
    let _ = memory.write_bytes(0x780, &[40i32.to_le_bytes(), 52i32.to_le_bytes()].concat());
    let (offsets, width) = crate::win32::user::tab_offsets(&widths, &[40, 52], crate::win32::user::tab_default(&ctx, hdc));
    let extent = user(&ctx, &mut memory, "GetTabbedTextExtentW", &[hdc, 0x600, n, 2, 0x780]);
    assert_eq!((extent & 0xFFFF, extent >> 16), (width as u32, height as u32), "{widths:?} at {offsets:?}");
    assert_eq!(user(&ctx, &mut memory, "TabbedTextOutW", &[hdc, 0, 0, 0x600, n, 2, 0x780, 0]), extent);
    assert!(inked(&ctx, &mut memory, hdc).is_some());
}

/// Where tabs put the pieces of a line, as Windows' TabbedTextOut and
/// GetTabbedTextExtent (#890, run 50469340782, scripts/windows-oracle/
/// labels890.c, DejaVu Sans 16, whose default tabs are 80 apart; the
/// widths are what the functions returned for "AVATAR\tTo office" (60
/// and 63), "AV\tAVATAR To\toffice" (21, 81, 42) and "nnnnn\tmm nnnnnn"
/// (50, 95), the A and the W functions alike).
#[test]
fn tab_offsets_go_to_the_next_stop_past_the_text_before() {
    use crate::win32::user::tab_offsets;
    let width = |widths: &[i32], tabs: &[i32]| tab_offsets(widths, tabs, 80).1;
    let (two, three, plain) = ([60, 63], [21, 81, 42], [50, 95]);
    // No stops: every 80.
    assert_eq!((width(&two, &[]), width(&three, &[]), width(&plain, &[])), (143, 282, 175));
    assert_eq!(tab_offsets(&three, &[], 80).0, [0, 80, 240]);
    // One stop: every 40.
    assert_eq!((width(&two, &[40]), width(&three, &[40]), width(&plain, &[40])), (143, 202, 175));
    // Two stops: the first past the text; past the last, every 80.
    assert_eq!((width(&two, &[70, 200]), width(&three, &[70, 200]), width(&plain, &[70, 200])), (133, 242, 165));
    assert_eq!((width(&two, &[30, 50]), width(&three, &[30, 50]), width(&plain, &[30, 50])), (143, 202, 175));
    assert_eq!(tab_offsets(&three, &[30, 50], 80).0, [0, 30, 160]);
    // A negative stop: where the piece ends.
    assert_eq!((width(&two, &[-90]), width(&three, &[-90]), width(&plain, &[-90])), (180, 270, 180));
    assert_eq!(tab_offsets(&three, &[-90], 80).0, [0, 99, 228]);
    assert_eq!((width(&two, &[70, -200]), width(&three, &[70, -200]), width(&plain, &[70, -200])), (133, 200, 165));
    // A stop of 0: a tab is a pixel.
    assert_eq!((width(&two, &[0]), width(&three, &[0]), width(&plain, &[0])), (124, 146, 146));
    // No tab: the text.
    assert_eq!(tab_offsets(&[7], &[], 64), (vec![0], 7));
    assert_eq!(tab_offsets(&[10, 70, 5], &[], 64), (vec![0, 64, 192], 197), "the System font's: 8 x 8");
}

/// #890 (Windows, run 50469340782: "tabbed: the font's average character
/// width 8, height 19; its 52 letters 508 wide (10 a letter)", and tabs
/// 80 apart): the default tab stops are eight of the font's letters'
/// average width apart, not eight tmAveCharWidths.
#[test]
fn the_default_tab_stops_are_eight_average_letters_apart() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = dc_with_font(&ctx, &mut memory, -16, "DejaVu Sans");
    assert_eq!(dc_font(&ctx, hdc).unwrap().0.text_metrics().average_width, 8);
    assert_eq!(crate::win32::user::tab_default(&ctx, hdc), 80);
    // The A functions, as the W ones: "AV\tAVATAR To\toffice".
    let line = "AV\tAVATAR To\toffice";
    let n = wide(&mut memory, 0x600, line);
    let _ = memory.write_bytes(0x680, line.as_bytes());
    let w = user(&ctx, &mut memory, "GetTabbedTextExtentW", &[hdc, 0x600, n, 0, 0]);
    assert_eq!(user(&ctx, &mut memory, "GetTabbedTextExtentA", &[hdc, 0x680, n, 0, 0]), w);
    assert_eq!(user(&ctx, &mut memory, "TabbedTextOutA", &[hdc, 0, 0, 0x680, n, 0, 0, 0]), w);
    assert_eq!(w >> 16, 19);
}

// ── FONTS.EXE's lines (scripts/guests/fonts.c, #107; #893) ──────────────

/// FONTS.EXE's lines: face, weight, charset, text, drawn by character.
const GUEST_LINES: &[(&str, u32, u32, &str, bool)] = &[
    ("Arial", 400, 1, "Arial: The quick brown fox jumps over the lazy dog", false),
    ("Times New Roman", 400, 1, "Times New Roman: The quick brown fox jumps over", false),
    ("Courier New", 400, 1, "Courier New: The quick brown fox jumps", false),
    ("Calibri", 400, 1, "Calibri: The quick brown fox jumps over the lazy dog", false),
    ("Calibri", 700, 1, "Calibri Bold: The quick brown fox jumps over", false),
    ("Cambria", 400, 1, "Cambria: The quick brown fox jumps over the lazy dog", false),
    ("Georgia", 400, 1, "Georgia: The quick brown fox jumps over the lazy dog", false),
    ("Segoe UI", 400, 1, "Segoe UI: The quick brown fox jumps over the lazy dog", false),
    ("Segoe UI Semibold", 400, 1, "Segoe UI Semibold: The quick brown fox jumps over", false),
    ("Segoe UI Light", 400, 1, "Segoe UI Light: The quick brown fox jumps over", false),
    ("Tahoma", 400, 1, "Tahoma: The quick brown fox jumps over the lazy dog", false),
    ("MS Shell Dlg 2", 400, 1, "MS Shell Dlg 2: OK  Cancel  Apply  Help", false),
    ("Verdana", 400, 1, "Verdana: The quick brown fox jumps over", false),
    ("Consolas", 400, 1, "Consolas: for (int i = 0; i < 10; i++) {}", false),
    ("Lucida Console", 400, 1, "Lucida Console: C:\\WINDOWS\\FONTS> dir", false),
    ("Symbol", 400, 2, "abgdepqSW \u{A5} \u{B3} \u{B9}", false),
    ("Wingdings", 400, 2, "\u{FC} \u{FE} \u{6C} \u{6E} \u{A7} \u{D8} \u{E0} \u{E8}", false),
    ("MS Gothic", 400, 1, "MS Gothic: \u{65E5}\u{672C}\u{8A9E}\u{306E}\u{30C6}\u{30AD}\u{30B9}\u{30C8}", true),
    ("SimSun", 400, 1, "SimSun: \u{4E2D}\u{6587}\u{6587}\u{672C}", true),
    ("Malgun Gothic", 400, 1, "Malgun Gothic: \u{D55C}\u{AD6D}\u{C5B4} \u{D14D}\u{C2A4}\u{D2B8}", true),
    ("Segoe UI Emoji", 400, 1, "\u{263A}\u{2600}\u{2665}\u{2708}\u{260E}\u{26A1}\u{2615}\u{231B}", false),
    ("DejaVu Sans", 400, 1, "DejaVu Sans: \u{391}\u{3B8}\u{3BD}\u{3B1} \u{41C}\u{43E}\u{441}\u{43A}\u{432}\u{430} \u{5E9}\u{5DC}\u{5D5}\u{5DD} \u{2211}\u{221A}\u{221E}", false),
    ("Segoe UI", 400, 1, "Segoe UI: \u{4E2D}\u{6587}, \u{D55C}\u{AD6D}\u{C5B4} and \u{1F600} in one line", true),
];

/// A 760 by 28 white bitmap in a memory DC with FONTS.EXE's font of this
/// face selected: CreateFontW(-20, ..., CLEARTYPE_QUALITY, face).
fn guest_line_dc(ctx: &ApiContext, memory: &mut Sparse, face: &str, weight: u32, charset: u32) -> (u32, u32) {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, 760, 28]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, 760, 28, 0x00FF_0062]);
    gdi(ctx, memory, "SetBkMode", &[hdc, 1]);
    gdi(ctx, memory, "SetTextColor", &[hdc, 0]);
    wide(memory, 0x200, face);
    let font = gdi(ctx, memory, "CreateFontW", &[(-20i32) as u32, 0, 0, 0, weight, 0, 0, 0, charset, 0, 0, 5, 0, 0x200]);
    assert_ne!(font, 0, "{face}");
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    (hdc, bitmap)
}

/// Which of the bitmap's pixels are dark (each channel under 0x80).
fn dark_pixels(ctx: &ApiContext, bitmap: u32) -> Vec<bool> {
    let shared = ctx.shared.borrow();
    let surface = shared.gdi.bitmap_surface(bitmap).unwrap();
    surface.pixels.iter().map(|&p| (p >> 16 & 0xFF) < 0x80 && (p >> 8 & 0xFF) < 0x80 && (p & 0xFF) < 0x80).collect()
}

#[test]
fn every_line_of_the_fonts_guest_has_its_glyphs_and_draws_in_the_font_standing_in() {
    // What FONTS.EXE's exit code and its real-program test held: with OTW's
    // set of fonts no line drawn by glyph index lacks a glyph, every line
    // has ink, and GetGlyphIndicesW marks the last line's Chinese, Korean
    // and emoji (7 code units) missing: linking is for drawing; the
    // face's own gaps stay its own.
    fetched_fonts();
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    for (i, &(face, weight, charset, text, by_char)) in GUEST_LINES.iter().enumerate() {
        let (hdc, bitmap) = guest_line_dc(&ctx, &mut memory, face, weight, charset);
        let n = wide(&mut memory, 0x600, text);
        assert_eq!(gdi(&ctx, &mut memory, "GetGlyphIndicesW", &[hdc, 0x600, n, 0x1000, 1]), n, "{face}");
        let glyphs = memory.read_bytes(0x1000, n as usize * 2).unwrap();
        let gaps = glyphs.chunks_exact(2).filter(|g| g == &[0xFF, 0xFF]).count();
        if by_char {
            assert_eq!(gdi(&ctx, &mut memory, "ExtTextOutW", &[hdc, 12, 0, 0, 0, 0x600, n, 0]), 1, "{face}");
            if i == GUEST_LINES.len() - 1 {
                assert_eq!(gaps, 7, "Selawik has no Chinese, Korean or emoji of its own");
            }
        } else {
            assert_eq!(gaps, 0, "line {i} ({face}): characters without a glyph");
            assert_eq!(gdi(&ctx, &mut memory, "ExtTextOutW", &[hdc, 12, 0, ETO_GLYPH_INDEX, 0, 0x1000, n, 0]), 1, "{face}");
        }
        let count = dark_pixels(&ctx, bitmap).iter().filter(|&&d| d).count();
        assert!(count > 30, "line {i} ({face}): {count} dark pixels");
    }
}

#[test]
fn the_fonts_guests_linked_characters_draw_and_not_as_the_missing_glyph() {
    // FONTS.EXE's last row: 中, 文, 한, 국, 어 and 😀 one by one in
    // "Segoe UI" (Selawik, Latin alone), then Selawik's missing glyph by
    // its index (empty: its .notdef has no outline). Each character
    // drew, and not as the missing glyph: from a linked font.
    fetched_fonts();
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let (hdc, bitmap) = guest_line_dc(&ctx, &mut memory, "Segoe UI", 400, 1);
    let cell = |memory: &mut Sparse, draw: &dyn Fn(&mut Sparse) -> u32| {
        gdi(&ctx, memory, "PatBlt", &[hdc, 0, 0, 760, 28, 0x00FF_0062]);
        assert_eq!(draw(memory), 1);
        dark_pixels(&ctx, bitmap)
    };
    let _ = memory.write_bytes(0x1000, &[0, 0]);
    let notdef = cell(&mut memory, &|memory| gdi(&ctx, memory, "ExtTextOutW", &[hdc, 0, 0, ETO_GLYPH_INDEX, 0, 0x1000, 1, 0]));
    for character in ["\u{4E2D}", "\u{6587}", "\u{D55C}", "\u{AD6D}", "\u{C5B4}", "\u{1F600}"] {
        let ink = cell(&mut memory, &|memory| {
            let n = wide(memory, 0x600, character);
            gdi(&ctx, memory, "ExtTextOutW", &[hdc, 0, 0, 0, 0, 0x600, n, 0])
        });
        assert!(ink.iter().filter(|&&d| d).count() > 20, "{character} drew");
        assert_ne!(ink, notdef, "{character} is not the missing glyph");
    }
}

/// A 64-bit program's font memory, count out and file name above 4 GiB
/// are read and written whole (#1710).
#[test]
fn a_64_bit_programs_font_memory_and_names_above_4_gib_are_used_whole() {
    use crate::win32::nt6::testing::High;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let call = |m: &mut High, name: &str, wide: &[u64]| {
        let narrow: Vec<u32> = wide.iter().map(|&v| v as u32).collect();
        crate::win32::x64::with_whole(&ctx, wide, || crate::win32::dispatch_with_memory(&ctx, m, "GDI32.dll", &ImportName::ByName(name.into()), &narrow, 0))
            .unwrap_or_else(|| panic!("{name} not handled"))
            .value
    };
    let caption = include_bytes!("../../../../../binaries/fonts/OTWCAPTION.TTF");
    let (font, count) = (0x2_0001_0000u64, 0x2_0000_0100u64);
    let _ = m.write_bytes_at(font, caption);
    let handle = call(&mut m, "AddFontMemResourceEx", &[font, caption.len() as u64, 0, count]);
    assert_ne!(handle, 0);
    assert_eq!(m.read_bytes_at(count, 4), Some(1u32.to_le_bytes().to_vec()), "the count written whole");
    assert_eq!(m.low.read_bytes(0x100, 4), Some(vec![0; 4]), "not at its low half");
    assert_eq!(call(&mut m, "RemoveFontMemResourceEx", &[u64::from(handle)]), 1);
    // A file's fonts removed by the name at a whole address.
    assert!(ctx.shared.borrow().ttfont.private.is_empty());
    let _ = call(&mut m, "AddFontMemResourceEx", &[font, caption.len() as u64, 0, count]);
    ctx.shared.borrow_mut().ttfont.private[0].name = Some("C:\\apps\\box.ttf".into());
    let name = 0x2_0000_0200u64;
    let units: Vec<u8> = "C:\\apps\\box.ttf\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes_at(name, &units);
    assert_eq!(call(&mut m, "RemoveFontResourceExW", &[name, 0x10, 0]), 1);
    assert!(ctx.shared.borrow().ttfont.private.is_empty());
}
