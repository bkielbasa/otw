#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::wine;
use super::*;
use crate::win32::nt6::testing::Sparse;

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn user(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn put_words(memory: &mut Sparse, va: u32, values: &[u32]) {
    memory.write_bytes(va, &words(values));
}

fn put_points(memory: &mut Sparse, va: u32, points: &[Point]) {
    memory.write_bytes(va, &points_bytes(points));
}

/// A metafile's file (GetEnhMetaFileBits).
fn bits_of(ctx: &ApiContext, memory: &mut Sparse, hemf: u32) -> Vec<u8> {
    let size = gdi(ctx, memory, "GetEnhMetaFileBits", &[hemf, 0, 0]);
    assert!(size > 0, "no metafile");
    let va = 0x0080_0000;
    assert_eq!(gdi(ctx, memory, "GetEnhMetaFileBits", &[hemf, size, va]), size);
    memory.read_bytes(va, size as usize).unwrap()
}

/// What Wine's compare_emf_bits checks: the header's size, bounds,
/// signature, byte and record counts, then every record byte for byte
/// (a text record's scale and a Bézier's bounds left out).
fn compare(actual: &[u8], expected: &[u8], desc: &str) {
    let h = |b: &[u8]| (emf::u32_at(b, 0), emf::u32_at(b, 4), [8, 12, 16, 20].map(|i| emf::i32_at(b, i)), emf::u32_at(b, 40), emf::u32_at(b, 48), emf::u32_at(b, 52));
    assert_eq!(h(actual), h(expected), "{desc}: header (type, size, bounds, signature, bytes, records)");
    assert_eq!(actual.len(), expected.len(), "{desc}: file size");
    let (mut a, mut e) = (emf::u32_at(actual, 4) as usize, emf::u32_at(expected, 4) as usize);
    let mut index = 1;
    while e < expected.len() {
        let (ek, es) = (emf::u32_at(expected, e), emf::u32_at(expected, e + 4) as usize);
        let (ak, asz) = (emf::u32_at(actual, a), emf::u32_at(actual, a + 4) as usize);
        assert_eq!((ak, asz), (ek, es), "{desc}: record {index} (type, size)");
        let (mut ar, mut er) = (actual[a..a + asz].to_vec(), expected[e..e + es].to_vec());
        match ek {
            emr::GDICOMMENT => {
                ar.clear();
                er.clear();
            }
            emr::EXTTEXTOUTW | emr::EXTTEXTOUTA => {
                ar[28..36].fill(0);
                er[28..36].fill(0);
            }
            emr::POLYBEZIER16 | emr::POLYBEZIERTO16 | emr::POLYBEZIER | emr::POLYBEZIERTO => {
                ar[8..24].fill(0);
                er[8..24].fill(0);
            }
            _ => {}
        }
        assert_eq!(hex(&ar), hex(&er), "{desc}: record {index} (type {ek}) differs");
        a += asz;
        e += es;
        index += 1;
    }
}

fn hex(b: &[u8]) -> String {
    b.chunks(16).map(|c| c.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n")
}

/// A BITMAPINFOHEADER (and colour table) at `va`.
#[allow(clippy::too_many_arguments)]
fn put_bmi(memory: &mut Sparse, va: u32, width: i32, height: i32, bpp: u16, compression: u32, size_image: u32, used: u32, colors: &[u32]) {
    let mut b = words(&[40, width as u32, height as u32]);
    b.extend(1u16.to_le_bytes());
    b.extend(bpp.to_le_bytes());
    b.extend(words(&[compression, size_image, 0, 0, used, 0]));
    b.extend(words(colors));
    memory.write_bytes(va, &b);
}

const SRCCOPY: u32 = 0x00CC_0020;
const BMI: u32 = 0x1000;
const BITS: u32 = 0x3000;
const POINTS: u32 = 0x5000;

#[test]
fn blits_from_a_dib_section_record_as_windows_records_them() {
    // Wine's test_emf_BitBlt: a 4x4 DIB section under a world transform
    // of x/2, blitted onto a metafile DC.
    let cases: [(u16, u32, u32, &[u32], &[u8]); 7] = [
        (1, 0, 1, &[0xFF_FFFF], wine::EMF_BITBLT_1BIT_4X4),
        (8, 0, 1, &[0xFF_FFFF], wine::EMF_BITBLT_8BIT_4X4),
        (16, 0, 0, &[], wine::EMF_BITBLT_16BIT_555_4X4),
        (24, 0, 0, &[], wine::EMF_BITBLT_24BIT_4X4),
        (32, 0, 0, &[], wine::EMF_BITBLT_32BIT_888_4X4),
        (16, 3, 0, &[0xF800, 0x07E0, 0x001F], wine::EMF_BITBLT_16BIT_4X4),
        (32, 3, 0, &[0xFF_0000, 0x00FF_E0, 0xFF], wine::EMF_BITBLT_32BIT_4X4),
    ];
    for (bpp, compression, used, colors, expected) in cases {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        put_bmi(&mut memory, BMI, 4, 4, bpp, compression, 0, used, colors);
        let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[0, BMI, 0, 0x2000, 0, 0]);
        assert_ne!(section, 0);
        let hdc_bitmap = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        gdi(&ctx, &mut memory, "SelectObject", &[hdc_bitmap, section]);
        gdi(&ctx, &mut memory, "SetBkColor", &[hdc_bitmap, 0xFF_FFFF]);
        gdi(&ctx, &mut memory, "SetGraphicsMode", &[hdc_bitmap, 2]);
        memory.write_bytes(0x4000, &[0.5f32, 0.0, 0.0, 1.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
        gdi(&ctx, &mut memory, "SetWorldTransform", &[hdc_bitmap, 0x4000]);
        let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
        assert_ne!(hdc, 0);
        assert_eq!(gdi(&ctx, &mut memory, "BitBlt", &[hdc, 0, 0, 4, 4, hdc_bitmap, 0, 0, SRCCOPY]), 1);
        let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
        let bits = bits_of(&ctx, &mut memory, hemf);
        compare(&bits, expected, &format!("BitBlt {bpp} bpp, compression {compression}"));
    }
}

#[test]
fn a_stretched_blit_records_its_source_size() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    put_bmi(&mut memory, BMI, 4, 4, 24, 0, 0, 0, &[]);
    let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[0, BMI, 0, 0x2000, 0, 0]);
    let hdc_bitmap = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    gdi(&ctx, &mut memory, "SelectObject", &[hdc_bitmap, section]);
    gdi(&ctx, &mut memory, "SetGraphicsMode", &[hdc_bitmap, 2]);
    memory.write_bytes(0x4000, &[0.5f32, 0.0, 0.0, 1.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    gdi(&ctx, &mut memory, "SetWorldTransform", &[hdc_bitmap, 0x4000]);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    // The source cannot be a metafile.
    let other = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    assert_eq!(gdi(&ctx, &mut memory, "StretchBlt", &[hdc, 0, 0, 1, 1, other, 0, 0, 1, 1, SRCCOPY]), 0);
    let closed = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[other]);
    gdi(&ctx, &mut memory, "DeleteEnhMetaFile", &[closed]);
    assert_eq!(gdi(&ctx, &mut memory, "StretchBlt", &[hdc, 0, 0, 4, 4, hdc_bitmap, 0, 0, 3, 3, SRCCOPY]), 1);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    compare(&bits_of(&ctx, &mut memory, hemf), wine::EMF_STRETCHBLT_24BIT_3X3, "StretchBlt 24 bpp");
}

#[test]
fn dib_records_keep_the_programs_bitmap_info() {
    // Wine's test_emf_StretchDIBits and test_emf_SetDIBitsToDevice.
    let mut table = vec![0xFF_FFFFu32];
    table.resize(256, 0);
    let stretch: [(u16, i32, u32, bool, u32, &[u32], &[u8]); 4] = [
        (1, 3, 0, false, 1, &[0xFF_FFFF], wine::EMF_STRETCHDIBITS_1BIT_3X3_NOSIZE),
        (8, 3, 0, true, 0, &table, wine::EMF_STRETCHDIBITS_8BIT_3X3_ZERO_USED_COLOUR),
        (24, 4, 0, true, 0, &[], wine::EMF_STRETCHDIBITS_24BIT_4X4_SIZED),
        (32, 4, 3, false, 0, &[0xFF_0000, 0x00FF_E0, 0xFF], wine::EMF_STRETCHDIBITS_32BIT_4X4_NOSIZE),
    ];
    for (bpp, src, compression, sized, used, colors, expected) in stretch {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let size = if sized { ((4 * bpp as u32).div_ceil(32) * 4) * 4 } else { 0 };
        put_bmi(&mut memory, BMI, 4, 4, bpp, compression, size, used, colors);
        let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
        let lines = gdi(&ctx, &mut memory, "StretchDIBits", &[hdc, 0, 0, 4, 4, 0, 0, src as u32, src as u32, BITS, BMI, 0, SRCCOPY]);
        assert_eq!(lines, 4);
        let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
        compare(&bits_of(&ctx, &mut memory, hemf), expected, &format!("StretchDIBits {bpp} bpp"));
    }
    let to_device: [(u16, &[u32], u32, &[u8]); 2] = [(8, &[0xFF_FFFF], 1, wine::EMF_SETDIBITSTODEVICE_8BIT_3X3_NOSIZE), (24, &[], 0, wine::EMF_SETDIBITSTODEVICE_24BIT_3X3_NOSIZE)];
    for (bpp, colors, used, expected) in to_device {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        put_bmi(&mut memory, BMI, 4, 4, bpp, 0, 0, used, colors);
        let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
        gdi(&ctx, &mut memory, "SetDIBitsToDevice", &[hdc, 0, 0, 3, 3, 0, 0, 0, 4, BITS, BMI, 0]);
        let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
        compare(&bits_of(&ctx, &mut memory, hemf), expected, &format!("SetDIBitsToDevice {bpp} bpp"));
    }
}

#[test]
fn poly_polylines_record_even_when_they_fail() {
    // Wine's test_emf_PolyPolyline: 16-bit points while they fit, bounds
    // only for a valid call.
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    put_points(&mut memory, POINTS, &[(10, 20), (100, 200), (0x9000, 300), (400, 500)]);
    let counts = 0x6000;
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileA", &[0, 0, 0, 0]);
    assert_eq!(gdi(&ctx, &mut memory, "PolyPolyline", &[hdc, 0, 0, 0]), 0);
    for (c, ok) in [([0, 1], 0), ([1, 1], 0), ([2, 1], 0), ([2, 2], 1)] {
        put_words(&mut memory, counts, &c);
        assert_eq!(gdi(&ctx, &mut memory, "PolyPolyline", &[hdc, POINTS, counts, 2]), ok);
    }
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    compare(&bits_of(&ctx, &mut memory, hemf), wine::EMF_POLYPOLYLINE_BITS, "PolyPolyline");
}

#[test]
fn beziers_take_16_bit_points_while_they_fit() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileA", &[0, 0, 0, 0]);
    put_points(&mut memory, POINTS, &[(10, 10), (20, 20), (15, 15), (25, 25)]);
    gdi(&ctx, &mut memory, "PolyBezierTo", &[hdc, POINTS, 3]);
    gdi(&ctx, &mut memory, "PolyBezier", &[hdc, POINTS, 4]);
    put_points(&mut memory, POINTS, &[(32769, 32769)]);
    gdi(&ctx, &mut memory, "PolyBezier", &[hdc, POINTS, 4]);
    gdi(&ctx, &mut memory, "PolyBezierTo", &[hdc, POINTS, 3]);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    compare(&bits_of(&ctx, &mut memory, hemf), wine::EMF_BEZIER_BITS, "PolyBezier");
}

#[test]
fn a_path_records_its_figures_and_its_fill_covers_them() {
    // Wine's test_emf_paths.
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    put_points(&mut memory, POINTS, &[(10, 10), (20, 10), (10, 20), (20, 20), (30, 30), (40, 20), (20, 30), (20, 20), (20, 10)]);
    put_words(&mut memory, 0x6000, &[2, 2]);
    memory.write_bytes(0x6100, &[6, 2, 4, 4, 4, 2, 3, 6, 2]);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileA", &[0, 0, 0, 0]);
    gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
    gdi(&ctx, &mut memory, "MoveToEx", &[hdc, 50, 50, 0]);
    for (x, y) in [(50, 150), (150, 150), (150, 50), (50, 50)] {
        gdi(&ctx, &mut memory, "LineTo", &[hdc, x, y]);
    }
    gdi(&ctx, &mut memory, "Rectangle", &[hdc, 10, 10, 20, 20]);
    gdi(&ctx, &mut memory, "Arc", &[hdc, 21, 21, 39, 29, 39, 29, 21, 21]);
    gdi(&ctx, &mut memory, "ArcTo", &[hdc, 23, 23, 37, 27, 37, 27, 23, 23]);
    gdi(&ctx, &mut memory, "Chord", &[hdc, 21, 21, 39, 29, 39, 29, 21, 21]);
    gdi(&ctx, &mut memory, "Pie", &[hdc, 21, 21, 39, 29, 39, 29, 21, 21]);
    gdi(&ctx, &mut memory, "Ellipse", &[hdc, 10, 10, 20, 20]);
    gdi(&ctx, &mut memory, "RoundRect", &[hdc, 10, 10, 20, 20, 3, 5]);
    gdi(&ctx, &mut memory, "Polyline", &[hdc, POINTS, 4]);
    gdi(&ctx, &mut memory, "PolylineTo", &[hdc, POINTS, 4]);
    gdi(&ctx, &mut memory, "PolyPolyline", &[hdc, POINTS, 0x6000, 2]);
    gdi(&ctx, &mut memory, "PolyDraw", &[hdc, POINTS, 0x6100, 9]);
    gdi(&ctx, &mut memory, "AngleArc", &[hdc, 37, 36, 23, 90f32.to_bits(), 180f32.to_bits()]);
    gdi(&ctx, &mut memory, "EndPath", &[hdc]);
    gdi(&ctx, &mut memory, "EndPath", &[hdc]);
    gdi(&ctx, &mut memory, "StrokeAndFillPath", &[hdc]);
    gdi(&ctx, &mut memory, "StrokeAndFillPath", &[hdc]);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    compare(&bits_of(&ctx, &mut memory, hemf), wine::EMF_PATH_BITS, "paths");

    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileA", &[0, 0, 0, 0]);
    for call in ["BeginPath", "CloseFigure", "BeginPath", "EndPath", "EndPath", "CloseFigure", "BeginPath", "AbortPath", "AbortPath"] {
        gdi(&ctx, &mut memory, call, &[hdc]);
    }
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    compare(&bits_of(&ctx, &mut memory, hemf), wine::EMF_EMPTY_PATH_BITS, "empty path");
}

#[test]
fn the_header_has_the_bounds_and_a_frame_worked_out_from_them() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    ctx.shared.borrow_mut().gui.screen = (1920, 1080);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    assert_eq!(gdi(&ctx, &mut memory, "GetObjectType", &[hdc]), 12);
    gdi(&ctx, &mut memory, "Rectangle", &[hdc, 10, 20, 110, 70]);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    assert_eq!(gdi(&ctx, &mut memory, "GetObjectType", &[hemf]), 13);
    // The DC is gone.
    assert_eq!(gdi(&ctx, &mut memory, "GetObjectType", &[hdc]), 0);
    assert_eq!(gdi(&ctx, &mut memory, "GetEnhMetaFileHeader", &[hemf, 0, 0]), 108);
    assert_eq!(gdi(&ctx, &mut memory, "GetEnhMetaFileHeader", &[hemf, 108, 0x7000]), 108);
    let h = emf::Header::parse(&memory.read_bytes(0x7000, 108).unwrap()).unwrap();
    // Inclusive device pixels; the frame in 0.01 mm, rounded.
    assert_eq!(h.bounds, [10, 20, 109, 69]);
    assert_eq!(h.device, (1920, 1080));
    // 1920 x 1080 at 96 DPI: 508 x 285.75 mm, rounded (#1039).
    assert_eq!(h.millimeters, (508, 286));
    assert_eq!(h.micrometers, (508_000, 285_750));
    let mm = |v: i32, mm: i32, px: i32| (v as f64 * mm as f64 * 100.0 / px as f64).round() as i32;
    assert_eq!(h.frame, [mm(10, 508, 1920), mm(20, 286, 1080), mm(109, 508, 1920), mm(69, 286, 1080)]);
    assert_eq!(h.records, 3);
    assert_eq!(h.handles, 1);

    // A frame given is kept, a description too.
    put_words(&mut memory, 0x7100, &[0, 0, 1000, 500]);
    let desc: Vec<u8> = "App\0Pic\0\0".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    memory.write_bytes(0x7200, &desc);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0x7100, 0x7200]);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let bits = bits_of(&ctx, &mut memory, hemf);
    let h = emf::Header::parse(&bits).unwrap();
    assert_eq!(h.frame, [0, 0, 1000, 500]);
    assert_eq!(h.bounds, emf::EMPTY);
    assert_eq!(h.description, "App\0Pic\0\0".encode_utf16().collect::<Vec<_>>());
    assert_eq!(gdi(&ctx, &mut memory, "GetEnhMetaFileDescriptionW", &[hemf, 0, 0]), 9);
    assert_eq!(gdi(&ctx, &mut memory, "GetEnhMetaFileDescriptionA", &[hemf, 20, 0x7300]), 9);
    assert_eq!(memory.read_bytes(0x7300, 9).unwrap(), b"App\0Pic\0\0");
}

#[test]
fn objects_are_created_selected_and_deleted_in_the_metafile() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    let brush = gdi(&ctx, &mut memory, "CreateSolidBrush", &[0x0000_00FF]);
    let pen = gdi(&ctx, &mut memory, "CreatePen", &[0, 3, 0x00FF_0000]);
    gdi(&ctx, &mut memory, "SelectObject", &[hdc, brush]);
    gdi(&ctx, &mut memory, "SelectObject", &[hdc, pen]);
    // Selected again: no new object.
    gdi(&ctx, &mut memory, "SelectObject", &[hdc, brush]);
    let white = gdi(&ctx, &mut memory, "GetStockObject", &[0]);
    gdi(&ctx, &mut memory, "SelectObject", &[hdc, white]);
    gdi(&ctx, &mut memory, "DeleteObject", &[brush]);
    // Its index is free for the next.
    let second = gdi(&ctx, &mut memory, "CreateHatchBrush", &[2, 0x00_8000]);
    gdi(&ctx, &mut memory, "SelectObject", &[hdc, second]);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let records = emf::parse_all(&bits_of(&ctx, &mut memory, hemf));
    let expected = vec![
        Record::CreateBrush { handle: 1, style: 0, color: 0xFF, hatch: 0 },
        Record::Value { kind: emr::SELECTOBJECT, value: 1 },
        Record::CreatePen { handle: 2, style: 0, width: (3, 0), color: 0xFF_0000 },
        Record::Value { kind: emr::SELECTOBJECT, value: 2 },
        Record::Value { kind: emr::SELECTOBJECT, value: 1 },
        Record::Value { kind: emr::SELECTOBJECT, value: emf::STOCK },
        Record::Value { kind: emr::DELETEOBJECT, value: 1 },
        Record::CreateBrush { handle: 1, style: 2, color: 0x8000, hatch: 2 },
        Record::Value { kind: emr::SELECTOBJECT, value: 1 },
        Record::Eof { palette: vec![] },
    ];
    assert_eq!(records[1..], expected[..]);
    let header = emf::Header::parse(&bits_of(&ctx, &mut memory, hemf)).unwrap();
    // The table: the metafile and the two objects at once.
    assert_eq!(header.handles, 3);
}

#[test]
fn text_records_its_advances_and_bounds() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    memory.write_bytes(0x7000, b"Hi");
    assert_eq!(gdi(&ctx, &mut memory, "TextOutA", &[hdc, 5, 6, 0x7000, 2]), 1);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let records = emf::parse_all(&bits_of(&ctx, &mut memory, hemf));
    let Record::Text(t) = &records[1] else { panic!("{:?}", records[1]) };
    assert!(t.wide);
    assert_eq!(t.chars, "Hi".encode_utf16().collect::<Vec<_>>());
    assert_eq!(t.reference, (5, 6));
    assert_eq!(t.rect, emf::EMPTY);
    // What GetTextExtentPoint32 says of each character, on a plain DC.
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let mut widths = Vec::new();
    for (i, c) in [b'H', b'i'].into_iter().enumerate() {
        memory.write_bytes(0x7100, &[c]);
        gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[dc, 0x7100, 1, 0x7200 + 8 * i as u32]);
        widths.push(memory.read_u32(0x7200 + 8 * i as u32).unwrap() as i32);
    }
    let height = memory.read_u32(0x7204).unwrap() as i32;
    assert_eq!(t.dx, widths);
    assert_eq!(t.bounds, [5, 6, 5 + widths[0] + widths[1] + 1, 6 + height + 1]);
    // GM_COMPATIBLE: the scale is the 0.01 mm a logical unit is.
    assert!(t.scale.0 > 0.0 && t.graphics_mode == 1);
}

/// A 40x40 memory DC in colour (a 32-bit DIB section), white.
fn canvas(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
    let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    put_bmi(memory, 0x00F0_0000, 40, -40i32, 32, 0, 0, 0, &[]);
    let bitmap = gdi(ctx, memory, "CreateDIBSection", &[dc, 0x00F0_0000, 0, 0x00F0_0100, 0, 0]);
    gdi(ctx, memory, "SelectObject", &[dc, bitmap]);
    gdi(ctx, memory, "PatBlt", &[dc, 0, 0, 40, 40, 0x00FF_0062]);
    dc
}

fn pixels(ctx: &ApiContext, memory: &mut Sparse, dc: u32) -> Vec<u32> {
    (0..40 * 40).map(|i| gdi(ctx, memory, "GetPixel", &[dc, i % 40, i / 40])).collect()
}

/// Some drawing of each kind.
fn scene(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) {
    let brush = gdi(ctx, memory, "CreateSolidBrush", &[0x0000_00FF]);
    let pen = gdi(ctx, memory, "CreatePen", &[0, 1, 0x00FF_0000]);
    let old_brush = gdi(ctx, memory, "SelectObject", &[hdc, brush]);
    let old_pen = gdi(ctx, memory, "SelectObject", &[hdc, pen]);
    gdi(ctx, memory, "Rectangle", &[hdc, 2, 2, 12, 12]);
    gdi(ctx, memory, "Ellipse", &[hdc, 14, 2, 30, 18]);
    gdi(ctx, memory, "MoveToEx", &[hdc, 2, 20, 0]);
    gdi(ctx, memory, "LineTo", &[hdc, 30, 28]);
    put_points(memory, POINTS, &[(20, 30), (36, 34), (24, 38)]);
    gdi(ctx, memory, "Polygon", &[hdc, POINTS, 3]);
    gdi(ctx, memory, "SetPixelV", &[hdc, 5, 30, 0x0000_FF00]);
    gdi(ctx, memory, "PatBlt", &[hdc, 32, 2, 6, 6, 0x0055_0009]);
    // A 2x2 DIB, stretched to 4x4.
    put_bmi(memory, BMI, 2, 2, 24, 0, 0, 0, &[]);
    memory.write_bytes(BITS, &[0, 0, 0xFF, 0, 0xFF, 0, 0, 0, 0xFF, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0]);
    gdi(ctx, memory, "StretchDIBits", &[hdc, 32, 10, 4, 4, 0, 0, 2, 2, BITS, BMI, 0, SRCCOPY]);
    let rgn = gdi(ctx, memory, "CreateRectRgn", &[4, 32, 10, 38]);
    let fill = gdi(ctx, memory, "CreateSolidBrush", &[0x0080_8000]);
    gdi(ctx, memory, "FillRgn", &[hdc, rgn, fill]);
    put_words(memory, 0x6000, &[30, 20, 38, 26]);
    user(ctx, memory, "FillRect", &[hdc, 0x6000, fill]);
    gdi(ctx, memory, "SelectObject", &[hdc, old_brush]);
    gdi(ctx, memory, "SelectObject", &[hdc, old_pen]);
    gdi(ctx, memory, "DeleteObject", &[brush]);
    gdi(ctx, memory, "DeleteObject", &[pen]);
    gdi(ctx, memory, "DeleteObject", &[fill]);
    gdi(ctx, memory, "DeleteObject", &[rgn]);
}

/// The rectangle a metafile's frame is at 1:1 (PlayEnhMetaFile's).
fn frame_rect(ctx: &ApiContext, memory: &mut Sparse, hemf: u32) -> [i32; 4] {
    let h = emf::Header::parse(&bits_of(ctx, memory, hemf)).unwrap();
    let px = |v: i32, mm: i32, dev: i32| (v as f64 * dev as f64 / (mm as f64 * 100.0)).round() as i32;
    [px(h.frame[0], h.millimeters.0, h.device.0), px(h.frame[1], h.millimeters.1, h.device.1), px(h.frame[2], h.millimeters.0, h.device.0), px(h.frame[3], h.millimeters.1, h.device.1)]
}

#[test]
fn a_played_metafile_draws_what_was_recorded() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let direct = canvas(&ctx, &mut memory);
    scene(&ctx, &mut memory, direct);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    scene(&ctx, &mut memory, hdc);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let header = emf::Header::parse(&bits_of(&ctx, &mut memory, hemf)).unwrap();
    assert_eq!(header.bounds, [2, 2, 37, 38]);
    let played = canvas(&ctx, &mut memory);
    let rect = frame_rect(&ctx, &mut memory, hemf).map(|v| v as u32);
    put_words(&mut memory, 0x6100, &rect);
    assert_eq!(gdi(&ctx, &mut memory, "PlayEnhMetaFile", &[played, hemf, 0x6100]), 1);
    let (want, got) = (pixels(&ctx, &mut memory, direct), pixels(&ctx, &mut memory, played));
    for (i, (w, g)) in want.iter().zip(&got).enumerate() {
        assert_eq!(g, w, "pixel ({}, {})", i % 40, i / 40);
    }
    // The DC is as it was: its objects, mode and transform.
    assert_eq!(gdi(&ctx, &mut memory, "GetGraphicsMode", &[played]), 1);
    assert_eq!(ctx.shared.borrow().gdi.dcs[&played].attrs.world, crate::win32::gdi::IDENTITY);
}

#[test]
fn a_metafile_played_into_a_bigger_rectangle_is_stretched() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    let black = gdi(&ctx, &mut memory, "GetStockObject", &[4]);
    gdi(&ctx, &mut memory, "SelectObject", &[hdc, black]);
    gdi(&ctx, &mut memory, "Rectangle", &[hdc, 0, 0, 10, 10]);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let played = canvas(&ctx, &mut memory);
    // 10 pixels (0..9) onto 20 (5..24), at (5, 5).
    let [l, t, r, b] = frame_rect(&ctx, &mut memory, hemf);
    assert_eq!([l, t, r, b], [0, 0, 9, 9]);
    put_words(&mut memory, 0x6100, &[5, 5, 23, 23]);
    gdi(&ctx, &mut memory, "PlayEnhMetaFile", &[played, hemf, 0x6100]);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[played, 4, 10]), 0xFF_FFFF);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[played, 5, 10]), 0);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[played, 20, 20]), 0);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[played, 26, 20]), 0xFF_FFFF);
}

#[test]
fn bits_copies_and_files_hold_the_same_metafile() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    gdi(&ctx, &mut memory, "Rectangle", &[hdc, 1, 1, 5, 5]);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let bits = bits_of(&ctx, &mut memory, hemf);
    // Too small a buffer takes what fits.
    assert_eq!(gdi(&ctx, &mut memory, "GetEnhMetaFileBits", &[hemf, 10, 0x9000]), 10);
    memory.write_bytes(0x9000, &bits);
    let again = gdi(&ctx, &mut memory, "SetEnhMetaFileBits", &[bits.len() as u32, 0x9000]);
    assert_ne!(again, 0);
    assert_eq!(bits_of(&ctx, &mut memory, again), bits);
    // Not a metafile.
    memory.write_bytes(0x9000, &[1, 2, 3, 4]);
    assert_eq!(gdi(&ctx, &mut memory, "SetEnhMetaFileBits", &[4, 0x9000]), 0);
    let copy = gdi(&ctx, &mut memory, "CopyEnhMetaFileW", &[hemf, 0]);
    assert_eq!(bits_of(&ctx, &mut memory, copy), bits);
    assert_eq!(gdi(&ctx, &mut memory, "DeleteEnhMetaFile", &[hemf]), 1);
    assert_eq!(gdi(&ctx, &mut memory, "DeleteEnhMetaFile", &[hemf]), 0);
    assert_eq!(gdi(&ctx, &mut memory, "GetEnhMetaFileBits", &[hemf, 0, 0]), 0);
    assert_eq!(bits_of(&ctx, &mut memory, copy), bits);
}

#[test]
fn a_played_record_draws_through_the_handle_table() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let dc = canvas(&ctx, &mut memory);
    let table = 0xA000;
    put_words(&mut memory, table, &[0, 0, 0]);
    let records = [
        Record::CreateBrush { handle: 1, style: 0, color: 0xFF, hatch: 0 },
        Record::Value { kind: emr::SELECTOBJECT, value: 1 },
        Record::Rect { kind: emr::RECTANGLE, rect: [2, 2, 5, 5] },
    ];
    for rec in &records {
        let bytes = rec.bytes();
        memory.write_bytes(0xB000, &bytes);
        assert_eq!(gdi(&ctx, &mut memory, "PlayEnhMetaFileRecord", &[dc, table, 0xB000, 3]), 1);
    }
    // The brush made is in the table.
    let brush = memory.read_u32(table + 4).unwrap();
    assert_eq!(gdi(&ctx, &mut memory, "GetObjectType", &[brush]), 2);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 3, 3]), 0xFF);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 5, 5]), 0);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 6, 6]), 0xFF_FFFF);
}

#[test]
fn a_metafile_goes_through_the_clipboard() {
    use crate::win32::clipboard::{get_data, set_data, CF_ENHMETAFILE};
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    gdi(&ctx, &mut memory, "Ellipse", &[hdc, 1, 1, 9, 7]);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let bits = bits_of(&ctx, &mut memory, hemf);
    assert!(set_data(&ctx, &mut memory, CF_ENHMETAFILE, hemf));
    let pasted = get_data(&ctx, &mut memory, CF_ENHMETAFILE);
    assert_ne!(pasted, 0);
    assert_eq!(bits_of(&ctx, &mut memory, pasted), bits);
}

#[test]
fn a_frame_rounded_from_the_bounds_plays_at_one_to_one() {
    // The frame of bounds (10,20)-(1009,519) on a 1441x839 pixel,
    // 508x296 mm screen, rounded as Windows rounds it.
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let (device, mm) = ((1441, 839), (508, 296));
    let mut r = Recorder::new(device, mm, (508_000, 296_000), None, Vec::new());
    r.bounds = Some([10, 20, 1009, 519]);
    let header = emf::Header::parse(&r.finish()).unwrap();
    assert_eq!(header.frame[..2], [353, 706]);
    let rect = [10, 20, 1009, 519];
    let p = Playback::new(&ctx, &mut memory, 0, Some(&header), Some(rect), 0, 1);
    assert_eq!(p.init, emf::IDENTITY);
    // Twice the size is twice the size.
    let p = Playback::new(&ctx, &mut memory, 0, Some(&header), Some([20, 40, 2018, 1038]), 0, 1);
    assert!((p.init[0] - 2.0).abs() < 1e-3 && (p.init[3] - 2.0).abs() < 1e-3);
}

#[test]
fn dc_brush_and_pen_colours_are_recorded_as_new_solid_objects() {
    // Wine's test_emf_DCBrush, against its dump from Windows: selecting
    // DC_BRUSH and DC_PEN records the stock objects; a colour set while
    // they are selected is a new solid brush (pen) selected in their
    // place, the last one deleted first, and both deleted at the end.
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileA", &[0, 0, 0, 0]);
    let (brush, pen) = (gdi(&ctx, &mut memory, "GetStockObject", &[18]), gdi(&ctx, &mut memory, "GetStockObject", &[19]));
    assert_ne!(gdi(&ctx, &mut memory, "SelectObject", &[hdc, brush]), 0);
    assert_ne!(gdi(&ctx, &mut memory, "SelectObject", &[hdc, pen]), 0);
    assert_eq!(gdi(&ctx, &mut memory, "SetDCBrushColor", &[hdc, 0x0055_5555]), 0xFF_FFFF);
    assert_eq!(gdi(&ctx, &mut memory, "SetDCPenColor", &[hdc, 0x0055_4433]), 0);
    gdi(&ctx, &mut memory, "Rectangle", &[hdc, 10, 10, 20, 20]);
    assert_eq!(gdi(&ctx, &mut memory, "SetDCBrushColor", &[hdc, 0x0056_3412]), 0x0055_5555);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    compare(&bits_of(&ctx, &mut memory, hemf), wine::EMF_DCBRUSH_BITS, "DC brush");
}

#[test]
fn an_extended_pen_is_recorded_whole() {
    // Wine's test_emf_ExtCreatePen, against its dump: EXTCREATEPEN with
    // the hatch the program gave and the user style's entries (and the
    // spare entry Windows writes).
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileA", &[0, 0, 0, 0]);
    put_words(&mut memory, 0x6000, &[0, 0x0089_6745, 4]);
    let pen = gdi(&ctx, &mut memory, "ExtCreatePen", &[0, 1, 0x6000, 0, 0]);
    assert_eq!(gdi(&ctx, &mut memory, "GetObjectW", &[pen, 0, 0]), 24);
    let black = gdi(&ctx, &mut memory, "GetStockObject", &[7]);
    assert_eq!(gdi(&ctx, &mut memory, "SelectObject", &[hdc, pen]), black);
    put_words(&mut memory, 0x6000, &[0, 0x0056_3412, 4]);
    put_words(&mut memory, 0x6100, &[0xABC, 0xDEF, 0x888]);
    let pen2 = gdi(&ctx, &mut memory, "ExtCreatePen", &[7, 1, 0x6000, 3, 0x6100]);
    assert_eq!(gdi(&ctx, &mut memory, "GetObjectW", &[pen2, 0, 0]), 24 + 12);
    assert_eq!(gdi(&ctx, &mut memory, "SelectObject", &[hdc, pen2]), pen);
    assert_eq!(gdi(&ctx, &mut memory, "SelectObject", &[hdc, black]), pen2);
    gdi(&ctx, &mut memory, "DeleteObject", &[pen2]);
    gdi(&ctx, &mut memory, "DeleteObject", &[pen]);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    compare(&bits_of(&ctx, &mut memory, hemf), wine::EMF_EXTPEN_BITS, "ExtCreatePen");
}

#[test]
fn geometric_pens_and_dc_colours_play_back_as_drawn() {
    // A mitred pattern pen, a dashed geometric one under a mitre limit,
    // DC_PEN and DC_BRUSH: drawn directly and through a metafile.
    let draw = |ctx: &ApiContext, memory: &mut Sparse, hdc: u32| {
        put_words(memory, 0x7000, &[0x000F_000F; 4]);
        let bitmap = gdi(ctx, memory, "CreateBitmap", &[8, 8, 1, 1, 0x7000]);
        put_words(memory, 0x6000, &[3, 0, bitmap]);
        // PS_GEOMETRIC | PS_JOIN_MITER | PS_ENDCAP_FLAT, solid.
        let pattern = gdi(ctx, memory, "ExtCreatePen", &[0x1_2200, 5, 0x6000, 0, 0]);
        gdi(ctx, memory, "DeleteObject", &[bitmap]);
        gdi(ctx, memory, "SetTextColor", &[hdc, 0x0000_00FF]);
        gdi(ctx, memory, "SetBkColor", &[hdc, 0x00FF_0000]);
        gdi(ctx, memory, "SelectObject", &[hdc, pattern]);
        put_points(memory, POINTS, &[(4, 4), (30, 6), (20, 20)]);
        gdi(ctx, memory, "Polyline", &[hdc, POINTS, 3]);
        // PS_GEOMETRIC | PS_JOIN_BEVEL | PS_ENDCAP_SQUARE, PS_DASH.
        put_words(memory, 0x6000, &[0, 0x0000_8000, 0]);
        let dashed = gdi(ctx, memory, "ExtCreatePen", &[0x1_1101, 3, 0x6000, 0, 0]);
        gdi(ctx, memory, "SelectObject", &[hdc, dashed]);
        gdi(ctx, memory, "SetMiterLimit", &[hdc, 1.5f32.to_bits(), 0]);
        put_points(memory, POINTS, &[(4, 30), (36, 30), (36, 36)]);
        gdi(ctx, memory, "Polyline", &[hdc, POINTS, 3]);
        let (brush, pen) = (gdi(ctx, memory, "GetStockObject", &[18]), gdi(ctx, memory, "GetStockObject", &[19]));
        gdi(ctx, memory, "SelectObject", &[hdc, brush]);
        gdi(ctx, memory, "SelectObject", &[hdc, pen]);
        gdi(ctx, memory, "SetDCBrushColor", &[hdc, 0x0000_FFFF]);
        gdi(ctx, memory, "SetDCPenColor", &[hdc, 0x00FF_00FF]);
        gdi(ctx, memory, "Rectangle", &[hdc, 26, 12, 38, 24]);
        gdi(ctx, memory, "DeleteObject", &[pattern]);
        gdi(ctx, memory, "DeleteObject", &[dashed]);
    };
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let direct = canvas(&ctx, &mut memory);
    draw(&ctx, &mut memory, direct);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    draw(&ctx, &mut memory, hdc);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let records = emf::parse_all(&bits_of(&ctx, &mut memory, hemf));
    let Some(Record::ExtCreatePen { brush_style: 3, dib: Some(dib), .. }) = records.iter().find(|r| matches!(r, Record::ExtCreatePen { .. })) else { panic!("{records:?}") };
    assert_eq!((dib.width(), u16::from_le_bytes([dib.bmi[14], dib.bmi[15]])), (8, 1), "a monochrome pattern");
    let played = canvas(&ctx, &mut memory);
    // The DC's colours are the metafile's to set.
    gdi(&ctx, &mut memory, "SetTextColor", &[played, 0x0000_00FF]);
    gdi(&ctx, &mut memory, "SetBkColor", &[played, 0x00FF_0000]);
    let rect = frame_rect(&ctx, &mut memory, hemf).map(|v| v as u32);
    put_words(&mut memory, 0x6100, &rect);
    assert_eq!(gdi(&ctx, &mut memory, "PlayEnhMetaFile", &[played, hemf, 0x6100]), 1);
    let (want, got) = (pixels(&ctx, &mut memory, direct), pixels(&ctx, &mut memory, played));
    assert!(want.iter().filter(|&&p| p == 0x00FF_00FF).count() > 10, "the DC pen drew");
    for (i, (w, g)) in want.iter().zip(&got).enumerate() {
        assert_eq!(g, w, "pixel ({}, {})", i % 40, i / 40);
    }
}

#[test]
fn mask_and_parallelogram_blits_record_as_windows_records_them() {
    // Wine's test_emf_mask_blit: a 4x3 24-bit DIB section of bytes 10,
    // 11, ..., a 4x3 1-bit one of 0xFF bytes (colour table all 0) as the
    // mask.
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileA", &[0, 0, 0, 0]);
    let dib_hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    put_bmi(&mut memory, BMI, 4, 3, 24, 0, 0, 0, &[]);
    let bitmap = gdi(&ctx, &mut memory, "CreateDIBSection", &[dib_hdc, BMI, 0, 0x2000, 0, 0]);
    let bits = emf::u32_at(&memory.read_bytes(0x2000, 4).unwrap(), 0);
    memory.write_bytes(bits, &(0..36).map(|i| i as u8 + 10).collect::<Vec<u8>>());
    put_bmi(&mut memory, BMI, 4, 3, 1, 0, 0, 0, &[0, 0]);
    let mask = gdi(&ctx, &mut memory, "CreateDIBSection", &[dib_hdc, BMI, 0, 0x2000, 0, 0]);
    let bits = emf::u32_at(&memory.read_bytes(0x2000, 4).unwrap(), 0);
    memory.write_bytes(bits, &[0xFF; 12]);
    gdi(&ctx, &mut memory, "SelectObject", &[dib_hdc, bitmap]);
    assert_eq!(gdi(&ctx, &mut memory, "MaskBlt", &[hdc, 0, 0, 3, 4, dib_hdc, 0, 0, mask, 0, 0, SRCCOPY]), 1);
    assert_eq!(gdi(&ctx, &mut memory, "MaskBlt", &[hdc, 0, 0, 3, 4, dib_hdc, 0, 0, 0, 0, 0, SRCCOPY]), 1);
    put_points(&mut memory, POINTS, &[(2, 1), (1, 1), (1, 2)]);
    assert_eq!(gdi(&ctx, &mut memory, "PlgBlt", &[hdc, POINTS, dib_hdc, 0, 0, 3, 4, mask, 0, 0]), 1);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    compare(&bits_of(&ctx, &mut memory, hemf), wine::EMF_MASK_BLIT_BITS, "MaskBlt and PlgBlt");
}

#[test]
fn a_mask_blit_without_the_source_records_a_pattern_blit() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    // PATCOPY both ways: a BITBLT without a bitmap.
    assert_eq!(gdi(&ctx, &mut memory, "MaskBlt", &[hdc, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0xF0F0_0021]), 1);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let records = emf::parse_all(&bits_of(&ctx, &mut memory, hemf));
    let Record::Blt(b) = &records[1] else { panic!("{:?}", records[1]) };
    assert_eq!((b.kind, b.dst, b.rop, b.dib.is_none()), (emr::BITBLT, [1, 2, 3, 4], 0xF0F0_0021, true));
}

fn trivertex(x: u32, y: u32, c: [u16; 4]) -> Vec<u8> {
    [words(&[x, y]), c.iter().flat_map(|v| v.to_le_bytes()).collect()].concat()
}

#[test]
fn a_gradient_fill_records_as_windows_records_it() {
    // Wine's test_emf_GradientFill: the fifth vertex is written though no
    // triangle uses it, and it is not in the bounds.
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    let v = [
        trivertex(1, 10, [0xFF00, 0x8000, 0, 0x8001]),
        trivertex(200, 210, [0, 0, 0xFF00, 0xFF00]),
        trivertex(180, 190, [0x1234, 0x5678, 0x9ABC, 0xDEF0]),
        trivertex(300, 310, [0xFF00, 0xFF00, 0xFF00, 0]),
        trivertex(400, 410, [0xFF00, 0xFF00, 0xFF00, 0]),
    ]
    .concat();
    memory.write_bytes(POINTS, &v);
    put_words(&mut memory, 0x6000, &[0, 1, 2, 3, 1, 0]);
    // A mesh index past the vertices, or no mesh: nothing recorded.
    put_words(&mut memory, 0x6100, &[0, 1, 5]);
    assert_eq!(gdi(&ctx, &mut memory, "GdiGradientFill", &[hdc, POINTS, 5, 0x6100, 1, 2]), 0);
    assert_eq!(gdi(&ctx, &mut memory, "GdiGradientFill", &[hdc, POINTS, 5, 0, 1, 2]), 0);
    assert_eq!(gdi(&ctx, &mut memory, "GdiGradientFill", &[hdc, POINTS, 5, 0x6000, 2, 2]), 1);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    compare(&bits_of(&ctx, &mut memory, hemf), wine::EMF_GRADIENTFILL_BITS, "GradientFill");
}

/// A mask blit, a parallelogram blit and gradients.
fn blit_scene(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, source: u32, mask: u32) {
    gdi(ctx, memory, "MaskBlt", &[hdc, 2, 2, 4, 4, source, 0, 0, mask, 0, 0, 0xAACC_0020]);
    gdi(ctx, memory, "MaskBlt", &[hdc, 8, 2, 4, 4, source, 0, 0, 0, 0, 0, SRCCOPY]);
    put_points(memory, POINTS, &[(20, 2), (28, 2), (16, 10)]);
    gdi(ctx, memory, "PlgBlt", &[hdc, POINTS, source, 0, 0, 4, 4, mask, 0, 0]);
    let v = [trivertex(2, 14, [0xFF00, 0, 0, 0]), trivertex(38, 20, [0, 0, 0xFF00, 0]), trivertex(2, 24, [0, 0xFF00, 0, 0]), trivertex(30, 38, [0xFF00, 0xFF00, 0, 0])].concat();
    memory.write_bytes(0x6800, &v);
    put_words(memory, 0x6900, &[0, 1]);
    gdi(ctx, memory, "GdiGradientFill", &[hdc, 0x6800, 4, 0x6900, 1, 1]);
    put_words(memory, 0x6900, &[2, 3, 0]);
    gdi(ctx, memory, "GdiGradientFill", &[hdc, 0x6800, 4, 0x6900, 1, 2]);
}

#[test]
fn a_played_metafile_draws_its_mask_blits_and_gradients() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    // A 4x4 source of four colours and a mask of its left half.
    let source = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    put_bmi(&mut memory, BMI, 4, -4, 32, 0, 0, 0, &[]);
    let bitmap = gdi(&ctx, &mut memory, "CreateDIBSection", &[source, BMI, 0, 0x2000, 0, 0]);
    let bits = emf::u32_at(&memory.read_bytes(0x2000, 4).unwrap(), 0);
    put_words(&mut memory, bits, &(0..16).map(|i| [0xFF_0000, 0xFF00, 0xFF, 0x80_8080][i % 4]).collect::<Vec<u32>>());
    gdi(&ctx, &mut memory, "SelectObject", &[source, bitmap]);
    memory.write_bytes(0x2100, &[0xC0, 0, 0xC0, 0, 0xC0, 0, 0xC0, 0]);
    let mask = gdi(&ctx, &mut memory, "CreateBitmap", &[4, 4, 1, 1, 0x2100]);
    let direct = canvas(&ctx, &mut memory);
    blit_scene(&ctx, &mut memory, direct, source, mask);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    blit_scene(&ctx, &mut memory, hdc, source, mask);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let records = emf::parse_all(&bits_of(&ctx, &mut memory, hemf));
    let kinds: Vec<u32> = records.iter().map(Record::kind).collect();
    assert_eq!(kinds, [emr::HEADER, emr::MASKBLT, emr::MASKBLT, emr::PLGBLT, emr::GRADIENTFILL, emr::GRADIENTFILL, emr::EOF]);
    let played = canvas(&ctx, &mut memory);
    let rect = frame_rect(&ctx, &mut memory, hemf).map(|v| v as u32);
    put_words(&mut memory, 0x6100, &rect);
    assert_eq!(gdi(&ctx, &mut memory, "PlayEnhMetaFile", &[played, hemf, 0x6100]), 1);
    let (want, got) = (pixels(&ctx, &mut memory, direct), pixels(&ctx, &mut memory, played));
    assert!(want.iter().any(|&p| p != 0xFF_FFFF));
    for (i, (w, g)) in want.iter().zip(&got).enumerate() {
        assert_eq!(g, w, "pixel ({}, {})", i % 40, i / 40);
    }
}

// ── USER32 drawing on a metafile DC (#301) ──

#[test]
fn draw_text_records_an_ext_text_out_a_line() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    memory.write_bytes(0x7000, b"Ab\nC&d\0");
    put_words(&mut memory, 0x6000, &[5, 6, 100, 60]);
    let height = user(&ctx, &mut memory, "DrawTextA", &[hdc, 0x7000, u32::MAX, 0x6000, 0]);
    assert!(height > 0);
    // DT_NOCLIP: not clipped.
    put_words(&mut memory, 0x6000, &[5, 70, 100, 90]);
    user(&ctx, &mut memory, "DrawTextA", &[hdc, 0x7000, 2, 0x6000, 0x100]);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let records = emf::parse_all(&bits_of(&ctx, &mut memory, hemf));
    let texts: Vec<&emf::Text> = records.iter().filter_map(|r| if let Record::Text(t) = r { Some(&**t) } else { None }).collect();
    assert_eq!(texts.len(), 3);
    let line = height as i32 / 2;
    assert_eq!(texts[0].chars, "Ab".encode_utf16().collect::<Vec<_>>());
    assert_eq!((texts[0].reference, texts[0].options, texts[0].rect), ((5, 6), 4, [5, 6, 100, 60]));
    // The prefix is not drawn; its letter is underlined.
    assert_eq!(texts[1].chars, "Cd".encode_utf16().collect::<Vec<_>>());
    assert_eq!(texts[1].reference, (5, 6 + line));
    assert_eq!((texts[2].reference, texts[2].options, texts[2].rect), ((5, 70), 0, emf::EMPTY));
    let underline: Vec<u32> = records.iter().filter_map(|r| if let Record::Point { kind, .. } = r { Some(*kind) } else { None }).collect();
    assert_eq!(underline, vec![emr::MOVETOEX, emr::LINETO]);
}

#[test]
fn draw_text_w_records_its_text() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    let wide: Vec<u8> = "Hi".encode_utf16().chain([0]).flat_map(|c| c.to_le_bytes()).collect();
    // Above 0x10000: lower, the W wrapper takes the pointer for an atom.
    memory.write_bytes(0x1_7000, &wide);
    put_words(&mut memory, 0x6000, &[0, 0, 50, 20]);
    user(&ctx, &mut memory, "DrawTextW", &[hdc, 0x1_7000, u32::MAX, 0x6000, 0x20]);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let records = emf::parse_all(&bits_of(&ctx, &mut memory, hemf));
    assert!(records.iter().any(|r| matches!(r, Record::Text(t) if t.chars == "Hi".encode_utf16().collect::<Vec<_>>())), "{records:?}");
}

fn blits(records: &[Record]) -> Vec<(u32, u32)> {
    records.iter().filter_map(|r| if let Record::Blt(b) = r { Some((b.kind, b.rop)) } else { None }).collect()
}

#[test]
fn draw_edge_and_draw_focus_rect_record_their_blits() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    put_words(&mut memory, 0x6000, &[2, 2, 20, 12]);
    // EDGE_RAISED, BF_RECT: eight lines, each a FillRect of a system
    // colour's brush.
    assert_eq!(user(&ctx, &mut memory, "DrawEdge", &[hdc, 0x6000, 5, 15]), 1);
    assert_eq!(user(&ctx, &mut memory, "DrawFocusRect", &[hdc, 0x6000]), 1);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let records = emf::parse_all(&bits_of(&ctx, &mut memory, hemf));
    let b = blits(&records);
    assert_eq!(b.iter().filter(|&&r| r == (emr::BITBLT, 0x00F0_0021)).count(), 8, "{b:?}");
    // The focus rectangle: its sides PATINVERTed with a pattern brush.
    assert_eq!(b.iter().filter(|&&r| r == (emr::BITBLT, 0x005A_0049)).count(), 4, "{b:?}");
    assert!(records.iter().any(|r| matches!(r, Record::PatternBrush { .. })));
}

fn test_icon(ctx: &ApiContext, colour: u32) -> u32 {
    let icon = 0x0050_1234;
    let image = crate::win32::icon::IconImage { width: 4, height: 4, pixels: (0..16).map(|i| if i % 3 == 0 { None } else { Some(colour) }).collect() };
    ctx.shared.borrow_mut().gui.icons.insert(icon, crate::win32::icon::Icon { large: image.clone(), small: image });
    icon
}

#[test]
fn a_played_metafile_draws_user32s_edges_focus_rects_and_icons() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let icon = test_icon(&ctx, 0x00_80FF);
    let draw = |ctx: &ApiContext, memory: &mut Sparse, hdc: u32| {
        put_words(memory, 0x6000, &[2, 2, 20, 12]);
        user(ctx, memory, "DrawEdge", &[hdc, 0x6000, 5, 15]);
        put_words(memory, 0x6000, &[4, 16, 30, 30]);
        user(ctx, memory, "DrawFocusRect", &[hdc, 0x6000]);
        user(ctx, memory, "DrawIcon", &[hdc, 24, 3, icon]);
    };
    let direct = canvas(&ctx, &mut memory);
    draw(&ctx, &mut memory, direct);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    draw(&ctx, &mut memory, hdc);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let played = canvas(&ctx, &mut memory);
    let rect = frame_rect(&ctx, &mut memory, hemf).map(|v| v as u32);
    put_words(&mut memory, 0x6100, &rect);
    assert_eq!(gdi(&ctx, &mut memory, "PlayEnhMetaFile", &[played, hemf, 0x6100]), 1);
    let (want, got) = (pixels(&ctx, &mut memory, direct), pixels(&ctx, &mut memory, played));
    assert!(want.iter().any(|&p| p != 0xFF_FFFF));
    let wrong: Vec<String> = want.iter().zip(&got).enumerate().filter(|(_, (w, g))| w != g).map(|(i, (w, g))| format!("({},{}) {g:06x} want {w:06x}", i % 40, i / 40)).collect();
    assert!(wrong.is_empty(), "{} pixels differ: {}", wrong.len(), wrong.iter().take(20).cloned().collect::<Vec<_>>().join("; "));
}

// ── GrayString, TabbedTextOut and DrawFrameControl on a metafile DC (#359) ──

#[test]
fn tabbed_text_out_records_an_ext_text_out_a_run() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    memory.write_bytes(0x7000, b"a\tbc\t\td");
    // One tab stop: every 20 units.
    put_words(&mut memory, 0x6000, &[20]);
    let extent = user(&ctx, &mut memory, "TabbedTextOutA", &[hdc, 5, 6, 0x7000, 7, 1, 0x6000, 0]);
    assert!(extent & 0xFFFF > 60, "{extent:x}");
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let records = emf::parse_all(&bits_of(&ctx, &mut memory, hemf));
    let texts: Vec<(Vec<u16>, Point)> = records.iter().filter_map(|r| if let Record::Text(t) = r { Some((t.chars.clone(), t.reference)) } else { None }).collect();
    // The empty run between two tabs draws nothing.
    let wide = |s: &str| s.encode_utf16().collect::<Vec<_>>();
    assert_eq!(texts, vec![(wide("a"), (5, 6)), (wide("bc"), (25, 6)), (wide("d"), (65, 6))]);
}

#[test]
fn draw_frame_control_records_its_fills() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    put_words(&mut memory, 0x6000, &[2, 2, 18, 18]);
    // DFC_SCROLL, DFCS_SCROLLUP: the face, two frames and a 4-line arrow.
    assert_eq!(user(&ctx, &mut memory, "DrawFrameControl", &[hdc, 0x6000, 3, 0]), 1);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let records = emf::parse_all(&bits_of(&ctx, &mut memory, hemf));
    let b = blits(&records);
    assert_eq!(b.iter().filter(|&&r| r == (emr::BITBLT, 0x00F0_0021)).count(), 1 + 8 + 4, "{b:?}");
    // The arrow's black: a solid brush made, selected and deleted.
    assert!(records.iter().any(|r| matches!(r, Record::Value { kind: emr::DELETEOBJECT, .. })), "{records:?}");
}

#[test]
fn gray_string_records_its_bitmap_blitted_onto_the_brush() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    memory.write_bytes(0x7000, b"Ab\0");
    assert_eq!(user(&ctx, &mut memory, "GrayStringA", &[hdc, 0, 0, 0x7000, 0, 3, 4, 0, 0]), 1);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let records = emf::parse_all(&bits_of(&ctx, &mut memory, hemf));
    // Only the blit onto the DC: the memory DC's drawing is not the
    // metafile's.
    let b: Vec<(i32, i32, u32, bool)> = records.iter().filter_map(|r| if let Record::Blt(b) = r { Some((b.dst[0], b.dst[1], b.rop, b.dib.is_some())) } else { None }).collect();
    assert_eq!(b, vec![(3, 4, 0x00E2_0746, true)]);
    assert!(!records.iter().any(|r| matches!(r, Record::Text(_))));
}

#[test]
fn gray_string_greys_the_text_with_every_other_pixel() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let dc = canvas(&ctx, &mut memory);
    memory.write_bytes(0x7000, b"WWW\0");
    // A red brush.
    let brush = gdi(&ctx, &mut memory, "CreateSolidBrush", &[0x0000_00FF]);
    assert_eq!(user(&ctx, &mut memory, "GrayStringA", &[dc, brush, 0, 0x7000, 3, 1, 1, 0, 0]), 1);
    let p = pixels(&ctx, &mut memory, dc);
    let red: Vec<usize> = (0..p.len()).filter(|&i| p[i] == 0x0000_00FF).collect();
    assert!(!red.is_empty(), "no text");
    // Everything else white; no two red pixels side by side.
    assert!(p.iter().all(|&c| c == 0x0000_00FF || c == 0xFF_FFFF));
    assert!(red.iter().all(|&i| !red.contains(&(i + 1)) && !red.contains(&(i + 40))), "not dithered");
}

#[test]
fn a_played_metafile_draws_gray_strings_tabbed_text_and_frame_controls() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let draw = |ctx: &ApiContext, memory: &mut Sparse, hdc: u32| {
        memory.write_bytes(0x7000, b"Ab\0");
        user(ctx, memory, "GrayStringA", &[hdc, 0, 0, 0x7000, 0, 2, 1, 0, 0]);
        memory.write_bytes(0x7100, b"a\tb");
        put_words(memory, 0x6100, &[16]);
        user(ctx, memory, "TabbedTextOutA", &[hdc, 2, 13, 0x7100, 3, 1, 0x6100, 0]);
        for (rect, kind, state) in [([1, 26, 13, 38], 3, 0), ([14, 26, 26, 38], 4, 0x401), ([27, 26, 39, 38], 1, 0)] {
            put_words(memory, 0x6000, &rect);
            user(ctx, memory, "DrawFrameControl", &[hdc, 0x6000, kind, state]);
        }
    };
    let direct = canvas(&ctx, &mut memory);
    draw(&ctx, &mut memory, direct);
    // Read now: the canvases' bits are at fixed addresses, which the
    // heap's blocks (the played file's) may come to overlap.
    let want = pixels(&ctx, &mut memory, direct);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    draw(&ctx, &mut memory, hdc);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let played = canvas(&ctx, &mut memory);
    let rect = frame_rect(&ctx, &mut memory, hemf).map(|v| v as u32);
    put_words(&mut memory, 0x6200, &rect);
    assert_eq!(gdi(&ctx, &mut memory, "PlayEnhMetaFile", &[played, hemf, 0x6200]), 1);
    let got = pixels(&ctx, &mut memory, played);
    assert!(want.iter().any(|&p| p != 0xFF_FFFF));
    let wrong: Vec<String> = want.iter().zip(&got).enumerate().filter(|(_, (w, g))| w != g).map(|(i, (w, g))| format!("({},{}) {g:06x} want {w:06x}", i % 40, i / 40)).collect();
    assert!(wrong.is_empty(), "{} pixels differ: {}", wrong.len(), wrong.iter().take(20).cloned().collect::<Vec<_>>().join("; "));
}


#[test]
fn a_frameless_metafiles_header_is_windows() {
    // caps1032b `frame` (#1039, Windows Server 2025 and 2022): a
    // 1024 x 768 screen is 271 x 203 mm, 270933 x 203200 micrometres,
    // and a metafile recorded without a frame gets its bounds in 0.01
    // mm of those whole millimetres, rounded: all 222 headers.
    let text = include_str!("../testdata/caps1032b-frame-windows.txt");
    assert!(text.starts_with("frame screen HORZSIZE 271 VERTSIZE 203 HORZRES 1024 VERTRES 768"));
    assert_eq!((gdi::screen_mm(1024), gdi::screen_mm(768)), (271, 203));
    let mut n = 0;
    for line in text.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let at = |key: &str| f.iter().rposition(|w| *w == key).unwrap() + 1;
        let nums = |i: usize, k: usize| -> Vec<i32> { f[i..i + k].iter().map(|v| v.parse().unwrap()).collect() };
        let (bounds, frame) = (nums(at("bounds"), 4), nums(at("frame"), 4));
        assert_eq!(nums(at("mm"), 2), [271, 203]);
        assert_eq!(nums(at("um"), 2), [gdi::screen_um(1024) as i32, gdi::screen_um(768) as i32]);
        let mut r = Recorder::new((1024, 768), (271, 203), (gdi::screen_um(1024), gdi::screen_um(768)), None, Vec::new());
        r.bounds = Some([bounds[0], bounds[1], bounds[2], bounds[3]]);
        let header = emf::Header::parse(&r.finish()).unwrap();
        assert_eq!(header.frame.to_vec(), frame, "{line}");
        assert_eq!(header.micrometers, (270_933, 203_200));
        n += 1;
    }
    assert_eq!(n, 222);
}
