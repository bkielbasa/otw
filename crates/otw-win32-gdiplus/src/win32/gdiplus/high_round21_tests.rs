//! Round 21 of #2028 (#2225): the image calls and the drawing calls look
//! a 64-bit program's GDI+ objects up whole. OTW's objects are small
//! numbers below 4 GiB: a pointer above it whose low half is one of them
//! is none of OTW's (InvalidParameter), and the image, graphics, brush,
//! pen, path, region, matrix or attributes at its low half is neither
//! read, drawn with nor changed. The same calls with the object itself
//! succeed. Every out is above 4 GiB, in a heap whose low half is 0:
//! nothing is written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::High;

/// Where the program's heap is: above 4 GiB, its low half 0.
const HEAP: u64 = 0x8_0000_0000;
const ARGB: u64 = 0x26_200A;
const RED: u32 = 0xFFFF_0000;
const BLUE: u32 = 0xFF00_00FF;

fn gdip(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u32 {
    let outcome = call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} is not offered"));
    outcome.wide.unwrap_or(u64::from(outcome.value)) as u32
}

/// An object made by `name(args.., &object)`.
fn make(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let mut all = args.to_vec();
    all.push(HEAP + 0xF00);
    assert_eq!(gdip(ctx, m, name, &all), OK, "{name}");
    let object = read_pointer(m, HEAP + 0xF00);
    assert!(object != 0 && object < 1 << 32, "{name}: {object:x}");
    object
}

fn alias(object: u64) -> u64 {
    (1 << 32) | object
}

fn pixel(ctx: &ApiContext, m: &mut High, image: u64, x: u64, y: u64) -> u32 {
    assert_eq!(gdip(ctx, m, "GdipBitmapGetPixel", &[image, x, y, HEAP + 0xF10]), OK);
    read_dword(m, HEAP + 0xF10).unwrap()
}

fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

struct World {
    ctx: ApiContext,
    m: High,
    /// A 2x2 image, its first pixel red.
    image: u64,
    /// A 3x3 image, clear, and a graphics on it.
    target: u64,
    graphics: u64,
}

fn world() -> World {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let _ = m.write_bytes_at(HEAP + 0x100, &1u32.to_le_bytes());
    assert_eq!(gdip(&ctx, &mut m, "GdiplusStartup", &[HEAP, HEAP + 0x100, 0]), OK);
    let image = make(&ctx, &mut m, "GdipCreateBitmapFromScan0", &[2, 2, 0, ARGB, 0]);
    assert_eq!(gdip(&ctx, &mut m, "GdipBitmapSetPixel", &[image, 0, 0, u64::from(RED)]), OK);
    let target = make(&ctx, &mut m, "GdipCreateBitmapFromScan0", &[3, 3, 0, ARGB, 0]);
    let graphics = make(&ctx, &mut m, "GdipGetImageGraphicsContext", &[target]);
    World { ctx, m, image, target, graphics }
}

/// The image calls: an image above 4 GiB is none of OTW's, and the one at
/// its low half keeps its pixels, size, resolution and lock.
#[test]
fn an_image_above_4_gib_is_none_of_otws_images() {
    let World { ctx, mut m, image, .. } = world();
    let high = alias(image);
    let out = HEAP + 0x200;
    let half = 0.5f32.to_bits() as u64;
    for (name, args) in [
        ("GdipGetImageWidth", vec![high, out]),
        ("GdipGetImageHeight", vec![high, out]),
        ("GdipGetImagePixelFormat", vec![high, out]),
        ("GdipGetImageDimension", vec![high, out, out + 4]),
        ("GdipGetImageBounds", vec![high, out, out + 16]),
        ("GdipImageForceValidation", vec![high]),
        ("GdipBitmapGetPixel", vec![high, 0, 0, out]),
        ("GdipBitmapSetPixel", vec![high, 0, 0, u64::from(BLUE)]),
        ("GdipBitmapSetResolution", vec![high, half, half]),
        ("GdipImageRotateFlip", vec![high, 1]),
        ("GdipCloneImage", vec![high, out]),
        ("GdipCloneBitmapAreaI", vec![0, 0, 1, 1, ARGB, high, out]),
        ("GdipBitmapLockBits", vec![high, 0, 1, ARGB, out]),
        ("GdipBitmapUnlockBits", vec![high, out]),
        ("GdipGetImageGraphicsContext", vec![high, out]),
        ("GdipGetImageThumbnail", vec![high, 1, 1, out, 0, 0]),
        ("GdipCreateHBITMAPFromBitmap", vec![high, out, 0]),
        ("GdipCreateTexture", vec![high, 0, out]),
        ("GdipCreateTexture2I", vec![high, 0, 0, 0, 1, 1, out]),
        ("GdipGetPropertyCount", vec![high, out]),
        ("GdipImageGetFrameDimensionsCount", vec![high, out]),
        ("GdipGetImagePaletteSize", vec![high, out]),
    ] {
        let _ = m.write_bytes_at(out, &[0xEE; 24]);
        assert_eq!(gdip(&ctx, &mut m, name, &args), INVALID_PARAMETER, "{name}");
        assert_eq!(m.read_bytes_at(out, 24).unwrap(), [0xEE; 24], "{name} gave nothing");
    }
    // The image at the low half is as it was, and takes the same calls.
    assert_eq!(pixel(&ctx, &mut m, image, 0, 0), RED);
    assert_eq!(gdip(&ctx, &mut m, "GdipGetImageWidth", &[image, out]), OK);
    assert_eq!(read_dword(&mut m, out), Some(2));
    assert_eq!(gdip(&ctx, &mut m, "GdipBitmapLockBits", &[image, 0, 1, ARGB, HEAP + 0x300]), OK, "not locked by the call above");
    let scan0 = read_pointer(&mut m, HEAP + 0x300 + 16);
    assert_eq!(read_dword(&mut m, scan0), Some(RED), "Scan0 at the x64 offset, the pixels there");
    assert_eq!(gdip(&ctx, &mut m, "GdipBitmapUnlockBits", &[image, HEAP + 0x300]), OK);
    assert_eq!(gdip(&ctx, &mut m, "GdipBitmapSetPixel", &[image, 0, 0, u64::from(BLUE)]), OK);
    assert_eq!(pixel(&ctx, &mut m, image, 0, 0), BLUE);
    let clone = make(&ctx, &mut m, "GdipCloneImage", &[image]);
    assert_eq!(pixel(&ctx, &mut m, clone, 0, 0), BLUE);
    nothing_low(&m);
}

/// The drawing calls: the graphics, the pen or brush, and the image, path,
/// region or attributes after them. One above 4 GiB draws nothing on the
/// target; the objects themselves draw.
#[test]
fn drawing_with_an_object_above_4_gib_draws_nothing() {
    let World { ctx, mut m, image, target, graphics } = world();
    let brush = make(&ctx, &mut m, "GdipCreateSolidFill", &[u64::from(BLUE)]);
    let pen = make(&ctx, &mut m, "GdipCreatePen1", &[u64::from(BLUE), 1.0f32.to_bits() as u64, 2]);
    let path = make(&ctx, &mut m, "GdipCreatePath", &[0]);
    assert_eq!(gdip(&ctx, &mut m, "GdipAddPathRectangleI", &[path, 0, 0, 3, 3]), OK);
    let region = make(&ctx, &mut m, "GdipCreateRegion", &[]);
    let attributes = make(&ctx, &mut m, "GdipCreateImageAttributes", &[]);
    let pixel_unit = 2;
    let calls = |g: u64, image: u64, brush: u64, pen: u64, path: u64, region: u64, attributes: u64| {
        vec![
            ("GdipDrawImageI", vec![g, image, 0, 0]),
            ("GdipDrawImageRectI", vec![g, image, 0, 0, 2, 2]),
            ("GdipDrawImageRectRectI", vec![g, image, 0, 0, 2, 2, 0, 0, 2, 2, pixel_unit, attributes, 0, 0]),
            ("GdipFillRectangleI", vec![g, brush, 0, 0, 3, 3]),
            ("GdipDrawRectangleI", vec![g, pen, 0, 0, 2, 2]),
            ("GdipDrawLineI", vec![g, pen, 0, 0, 2, 2]),
            ("GdipFillPath", vec![g, brush, path]),
            ("GdipDrawPath", vec![g, pen, path]),
            ("GdipFillRegion", vec![g, brush, region]),
        ]
    };
    let clear = |ctx: &ApiContext, m: &mut High| (0..3).all(|y| (0..3).all(|x| pixel(ctx, m, target, x, y) == 0));
    // One object above 4 GiB at a time, the others OTW's own.
    for which in 0..7 {
        let mut objects = [graphics, image, brush, pen, path, region, attributes];
        objects[which] = alias(objects[which]);
        let [g, i, b, p, pa, r, at] = objects;
        for (name, args) in calls(g, i, b, p, pa, r, at) {
            // (Only the calls that take the object in question.)
            if !args.contains(&objects[which]) {
                continue;
            }
            assert_eq!(gdip(&ctx, &mut m, name, &args), INVALID_PARAMETER, "{name} with object {which} above 4 GiB");
            assert!(clear(&ctx, &mut m), "{name} with object {which} above 4 GiB drew");
        }
    }
    // The same calls with the objects themselves draw.
    for (name, args) in calls(graphics, image, brush, pen, path, region, attributes) {
        assert_eq!(gdip(&ctx, &mut m, "GdipGraphicsClear", &[graphics, 0]), OK);
        assert!(clear(&ctx, &mut m), "cleared before {name}");
        assert_eq!(gdip(&ctx, &mut m, name, &args), OK, "{name}");
        assert!(!clear(&ctx, &mut m), "{name} drew");
    }
    nothing_low(&m);
}

/// The object a call takes after its first: a matrix, region, path,
/// brush, graphics or line cap above 4 GiB is none of OTW's, and the one
/// at its low half is not read or written.
#[test]
fn a_second_object_above_4_gib_is_none_of_otws() {
    let World { ctx, mut m, graphics, .. } = world();
    let out = HEAP + 0x200;
    let matrix = make(&ctx, &mut m, "GdipCreateMatrix2", &[2.0f32.to_bits() as u64, 0, 0, 2.0f32.to_bits() as u64, 0, 0]);
    let other = make(&ctx, &mut m, "GdipCreateMatrix", &[]);
    let region = make(&ctx, &mut m, "GdipCreateRegion", &[]);
    let region2 = make(&ctx, &mut m, "GdipCreateRegion", &[]);
    let path = make(&ctx, &mut m, "GdipCreatePath", &[0]);
    let path2 = make(&ctx, &mut m, "GdipCreatePath", &[0]);
    assert_eq!(gdip(&ctx, &mut m, "GdipAddPathRectangleI", &[path2, 0, 0, 3, 3]), OK);
    let brush = make(&ctx, &mut m, "GdipCreateSolidFill", &[u64::from(BLUE)]);
    let pen = make(&ctx, &mut m, "GdipCreatePen1", &[u64::from(RED), 1.0f32.to_bits() as u64, 2]);
    let calls = |matrix: u64, region2: u64, path2: u64, brush: u64, graphics2: u64| {
        vec![
            ("GdipSetWorldTransform", vec![graphics, matrix]),
            ("GdipMultiplyWorldTransform", vec![graphics, matrix, 0]),
            ("GdipGetWorldTransform", vec![graphics, matrix]),
            ("GdipMultiplyMatrix", vec![other, matrix, 0]),
            ("GdipIsMatrixEqual", vec![other, matrix, out]),
            ("GdipSetPenTransform", vec![pen, matrix]),
            ("GdipGetPenTransform", vec![pen, matrix]),
            ("GdipTransformRegion", vec![region, matrix]),
            ("GdipSetClipRegion", vec![graphics, region2, 0]),
            ("GdipGetClip", vec![graphics, region2]),
            ("GdipCombineRegionRegion", vec![region, region2, 0]),
            ("GdipIsEqualRegion", vec![region, region2, graphics, out]),
            ("GdipSetClipPath", vec![graphics, path2, 0]),
            ("GdipCombineRegionPath", vec![region, path2, 0]),
            ("GdipAddPathPath", vec![path, path2, 0]),
            ("GdipCreateRegionPath", vec![path2, out]),
            ("GdipSetPenBrushFill", vec![pen, brush]),
            ("GdipSetClipGraphics", vec![graphics, graphics2, 0]),
        ]
    };
    for (name, args) in calls(alias(matrix), alias(region2), alias(path2), alias(brush), alias(graphics)) {
        assert_eq!(gdip(&ctx, &mut m, name, &args), INVALID_PARAMETER, "{name}");
    }
    // Nothing was read from or written to the objects at the low halves:
    // the matrix is still the scaling, the pen's brush still red, the
    // path still empty.
    assert_eq!(gdip(&ctx, &mut m, "GdipGetMatrixElements", &[matrix, out]), OK);
    let elements: Vec<f32> = m.read_bytes_at(out, 24).unwrap().chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    // (Its elements are floats in registers, which the test's memory gives
    // as 0: a matrix of zeros, not the identity.)
    assert_eq!(elements, [0.0; 6]);
    assert_eq!(gdip(&ctx, &mut m, "GdipIsMatrixIdentity", &[other, out]), OK);
    assert_eq!(read_dword(&mut m, out), Some(1), "not multiplied");
    assert_eq!(gdip(&ctx, &mut m, "GdipGetPenColor", &[pen, out]), OK);
    assert_eq!(read_dword(&mut m, out), Some(RED));
    assert_eq!(gdip(&ctx, &mut m, "GdipGetPointCount", &[path, out]), OK);
    assert_eq!(read_dword(&mut m, out), Some(0));
    // The same calls with the objects themselves.
    for (name, args) in calls(matrix, region2, path2, brush, graphics) {
        assert_eq!(gdip(&ctx, &mut m, name, &args), OK, "{name}");
    }
    assert_eq!(gdip(&ctx, &mut m, "GdipGetPointCount", &[path, out]), OK);
    assert_eq!(read_dword(&mut m, out), Some(4), "GdipAddPathPath added the rectangle");
    nothing_low(&m);
}
