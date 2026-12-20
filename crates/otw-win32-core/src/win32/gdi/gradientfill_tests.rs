//! Tests of GradientFill.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{BLACK, GREEN, RECT_H, RECT_V, RED, Reads, TRIANGLE, WHITE, cc_section, colour_dc, fill, gdi, gradient_args, mono, row, setup, vertex, words};

// ── GradientFill (#267) ──

use crate::win32::gradient::{tests as gradient_tests, Vertex};

/// dib.c's 512x512 bottom-up section of `bpp` bits (BI_BITFIELDS with
/// `masks`) filled with 0xCC bytes; its DC, bits and size.
fn dib_c_section(ctx: &ApiContext, memory: &mut Reads, bpp: u32, masks: Option<[u32; 3]>) -> (u32, u32, usize) {
    let compression = if masks.is_some() { 3u32 } else { 0 };
    let mut header: Vec<u8> = [40u32, 512, 512].iter().flat_map(|v| v.to_le_bytes()).collect();
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&(bpp as u16).to_le_bytes());
    header.extend_from_slice(&compression.to_le_bytes());
    header.extend_from_slice(&[0u8; 20]);
    for mask in masks.unwrap_or_default() {
        header.extend_from_slice(&mask.to_le_bytes());
    }
    memory.write_bytes(0x1000, &header);
    let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    let section = gdi(ctx, memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x1100, 0, 0]);
    let bits = memory.read_bytes(0x1100, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
    let size = 512 * 512 * bpp as usize / 8;
    memory.write_bytes(bits, &vec![0xCC; size]);
    gdi(ctx, memory, "SelectObject", &[dc, section]);
    (dc, bits, size)
}

/// dib.c's gradient calls through GdiGradientFill on such a section,
/// as dib.c makes them: the SHA-1 of the bits after the rectangles and
/// after the triangles, each from 0xCC bytes.
fn dib_c_gradients(ctx: &ApiContext, memory: &mut Reads, bpp: u32, masks: Option<[u32; 3]>) -> [String; 2] {
    let (dc, bits, size) = dib_c_section(ctx, memory, bpp, masks);
    let hash = |memory: &mut Reads| -> String {
        let picture = memory.read_bytes(bits, size).unwrap();
        memory.write_bytes(bits, &vec![0xCC; size]);
        crate::win32::hash::sha1(&picture).iter().map(|b| format!("{b:02x}")).collect()
    };
    let (mut v, rects) = gradient_tests::dib_c_rects();
    let mesh: Vec<usize> = rects.iter().flatten().copied().collect();
    assert_eq!(fill(ctx, memory, dc, &v, &mesh, RECT_H), 1);
    v.iter_mut().for_each(|v| v.y += 250);
    assert_eq!(fill(ctx, memory, dc, &v, &mesh, RECT_V), 1);
    let rectangles = hash(memory);
    let (mut v, triangles) = gradient_tests::dib_c_triangles();
    let mesh: Vec<usize> = triangles.iter().flatten().copied().collect();
    assert_eq!(fill(ctx, memory, dc, &v, &mesh[..21], TRIANGLE), 1);
    v.iter_mut().for_each(|v| v.y += 100);
    assert_eq!(fill(ctx, memory, dc, &v, &mesh[21..], TRIANGLE), 1);
    [rectangles, hash(memory)]
}

#[test]
fn gradient_fill_draws_windows_pictures_into_32_bit_sections_with_their_alpha() {
    let (ctx, mut memory) = setup();
    assert_eq!(dib_c_gradients(&ctx, &mut memory, 32, None), gradient_tests::WINDOWS_A8R8G8B8);
    // With BI_BITFIELDS (the standard masks) Windows writes alpha 0.
    let (ctx, mut memory) = setup();
    let masks = Some([0xFF_0000, 0xFF00, 0xFF]);
    assert_eq!(dib_c_gradients(&ctx, &mut memory, 32, masks), gradient_tests::WINDOWS_A8R8G8B8_BITFIELDS);
}

#[test]
fn gradient_fill_draws_windows_pictures_into_24_and_16_bit_sections() {
    let (ctx, mut memory) = setup();
    assert_eq!(dib_c_gradients(&ctx, &mut memory, 24, None), gradient_tests::WINDOWS_24);
    // Dithered, and the unused top bit of the 0xCCCC pixels not drawn
    // kept (#269).
    let (ctx, mut memory) = setup();
    assert_eq!(dib_c_gradients(&ctx, &mut memory, 16, None), gradient_tests::WINDOWS_R5G5B5);
}

#[test]
fn gradient_fill_draws_windows_pictures_into_sections_with_other_masks() {
    let (ctx, mut memory) = setup();
    assert_eq!(dib_c_gradients(&ctx, &mut memory, 32, Some([0xFF, 0xFF00, 0xFF_0000])), gradient_tests::WINDOWS_A8B8G8R8);
    let (ctx, mut memory) = setup();
    assert_eq!(dib_c_gradients(&ctx, &mut memory, 32, Some([0x3FF0_0000, 0xF_FC00, 0x3FF])), gradient_tests::WINDOWS_R10G10B10);
    // Fields under 8 bits: many triangle pixels come out in the colour
    // the 0xCC bytes already had, and are written whole all the same,
    // 0 outside the masks (#321).
    let (ctx, mut memory) = setup();
    assert_eq!(dib_c_gradients(&ctx, &mut memory, 32, Some([0x3_F000, 0xFC0, 0x3F])), gradient_tests::WINDOWS_R6G6B6);
    let (ctx, mut memory) = setup();
    assert_eq!(dib_c_gradients(&ctx, &mut memory, 16, Some([0xF00, 0xF0, 0xF])), gradient_tests::WINDOWS_R4G4B4);
}

#[test]
fn gradient_fill_writes_the_alpha_of_32_bit_rgb_sections_only() {
    // Alpha 0x8000 to 0xFF00 over two pixels: 0x80 and 0xBF; the
    // pixel past the right vertex keeps its 0xCC bytes.
    let pair = [vertex(0, 0, 0xFF00, 0, 0, 0x8000), vertex(2, 1, 0, 0, 0xFF00, 0xFF00)];
    let (ctx, mut memory) = setup();
    let (dc, bits) = cc_section(&ctx, &mut memory, 3, 1, 0x1000);
    assert_eq!(fill(&ctx, &mut memory, dc, &pair, &[0, 1], RECT_H), 1);
    assert_eq!(words(&mut memory, bits, 3), [0x80FF_0000, 0xBF7F_007F, 0xCCCC_CCCC]);
    // A 24-bit bitmap: the colours alone.
    let dc24 = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let bitmap = gdi(&ctx, &mut memory, "CreateBitmap", &[2, 1, 1, 24, 0]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc24, bitmap]);
    assert_eq!(fill(&ctx, &mut memory, dc24, &pair, &[0, 1], RECT_H), 1);
    assert_eq!(row(&ctx, &mut memory, dc24, 0, 2), [0x00_00FF, 0x7F_007F]);
    // With BI_BITFIELDS (the standard masks) the alpha is 0: Wine's
    // "Windows bug: no alpha on a8r8g8b8 created with bitfields".
    let mut header: Vec<u8> = [40u32, 3, (-1i32) as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
    header.extend_from_slice(&[1, 0, 32, 0, 3, 0, 0, 0]);
    header.extend_from_slice(&[0u8; 20]);
    for mask in [0xFF_0000u32, 0xFF00, 0xFF] {
        header.extend_from_slice(&mask.to_le_bytes());
    }
    memory.write_bytes(0x1000, &header);
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x1100, 0, 0]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, section]);
    let bits = memory.read_bytes(0x1100, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
    memory.write_bytes(bits, &[0xCC; 12]);
    assert_eq!(fill(&ctx, &mut memory, dc, &pair, &[0, 1], RECT_H), 1);
    assert_eq!(words(&mut memory, bits, 3), [0x00FF_0000, 0x007F_007F, 0xCCCC_CCCC]);
}

#[test]
fn gradient_fill_goes_through_the_mapping_mode_and_the_clip() {
    let (ctx, mut memory) = setup();
    let dc = colour_dc(&ctx, &mut memory, 6, 1, WHITE);
    // The viewport origin moves the vertices two pixels right; the
    // clip leaves out the first of the four columns.
    gdi(&ctx, &mut memory, "SetViewportOrgEx", &[dc, 2, 0, 0]);
    gdi(&ctx, &mut memory, "IntersectClipRect", &[dc, 1, 0, 10, 1]);
    let pair = [vertex(0, 0, 0xFF00, 0, 0, 0), vertex(4, 1, 0, 0, 0, 0)];
    assert_eq!(fill(&ctx, &mut memory, dc, &pair, &[0, 1], RECT_H), 1);
    // GetPixel too reads logical points, and outside the clip gives
    // CLR_INVALID.
    assert_eq!(row(&ctx, &mut memory, dc, 0, 4), [u32::MAX, 0xBF, 0x7F, 0x3F]);
    // Red 255, 191, 127, 63 from device x = 2; the first is clipped.
    gdi(&ctx, &mut memory, "SetViewportOrgEx", &[dc, 0, 0, 0]);
    gdi(&ctx, &mut memory, "SelectClipRgn", &[dc, 0]);
    assert_eq!(row(&ctx, &mut memory, dc, 0, 6), [WHITE, WHITE, WHITE, 0xBF, 0x7F, 0x3F]);
}

#[test]
fn gradient_fill_dithers_into_16_bit_and_monochrome_bitmaps() {
    // 16 bits: red 0x8400 is 16 or 17 of 31 by the 4x4 matrix.
    let (ctx, mut memory) = setup();
    let mut header: Vec<u8> = [40u32, 4, (-1i32) as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
    header.extend_from_slice(&[1, 0, 16, 0]);
    header.extend_from_slice(&[0u8; 24]);
    memory.write_bytes(0x1000, &header);
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x1100, 0, 0]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, section]);
    let bits = memory.read_bytes(0x1100, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
    let flat = vertex(0, 0, 0x8400, 0, 0, 0);
    assert_eq!(fill(&ctx, &mut memory, dc, &[flat, Vertex { x: 4, y: 1, ..flat }], &[0, 1], RECT_H), 1);
    let pixels: Vec<u16> = memory.read_bytes(bits, 8).unwrap().chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    assert_eq!(pixels, [16 << 10, 17 << 10, 16 << 10, 17 << 10]);
    // Monochrome: black to white is 0, 0, 127 and 254 grey after the
    // 16x16 matrix's 0, 128, 32, 160; the nearest of black and white.
    let mono_dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let bitmap = mono(&ctx, &mut memory, &["0000"]);
    gdi(&ctx, &mut memory, "SelectObject", &[mono_dc, bitmap]);
    let ramp = [vertex(0, 0, 0, 0, 0, 0), vertex(4, 1, 0xFF00, 0xFF00, 0xFF00, 0)];
    assert_eq!(fill(&ctx, &mut memory, mono_dc, &ramp, &[0, 1], RECT_H), 1);
    assert_eq!(row(&ctx, &mut memory, mono_dc, 0, 4), [BLACK, BLACK, BLACK, WHITE]);
}

#[test]
fn gradient_fill_fails_as_windows_does() {
    // dlls/gdi32/tests/bitmap.c's test_GdiGradientFill, on Windows.
    let (ctx, mut memory) = setup();
    let dc = colour_dc(&ctx, &mut memory, 32, 32, WHITE);
    let vt = [
        vertex(2, 2, 0xff00, 0, 0, 0x8000),
        vertex(10, 10, 0, 0xff00, 0, 0x8000),
        vertex(20, 10, 0, 0, 0xff00, 0xff00),
    ];
    let (v, mesh) = gradient_args(&mut memory, &vt, &[0, 1, 2, 3]);
    let call = |memory: &mut Reads, args: [u32; 6]| -> (u32, u32) {
        ctx.shared.borrow_mut().last_error = 0xDEAD_BEEF;
        let result = gdi(&ctx, memory, "GdiGradientFill", &args);
        (result, ctx.shared.borrow().last_error)
    };
    assert_eq!(call(&mut memory, [dc, v, 3, mesh, 1, RECT_H]).0, 1);
    const INVALID: u32 = 87; // ERROR_INVALID_PARAMETER
    for args in [
        [dc, v, 3, mesh, 1, 3],
        [0xDEAD, v, 3, mesh, 1, RECT_H],
        [0, 0, 0, mesh, 1, RECT_H],
        [dc, 0, 0, mesh, 1, RECT_H],
        [dc, 0, 3, mesh, 1, RECT_H],
        [dc, v, 3, 0, 0, RECT_H],
        [dc, v, 3, 0, 1, RECT_H],
        [dc, v, 3, mesh, 0, RECT_H],
    ] {
        assert_eq!(call(&mut memory, args), (0, INVALID), "{args:x?}");
    }
    // An index past the vertices ({2, 3}): no error set.
    assert_eq!(call(&mut memory, [dc, v, 3, mesh, 2, RECT_H]), (0, 0xDEAD_BEEF));
    // One vertex: {0, 0} draws nothing and succeeds.
    let (v, mesh) = gradient_args(&mut memory, &vt, &[0, 0, 0, 0, 1, 2, 0, 2, 1, 0, 1, 1]);
    assert_eq!(call(&mut memory, [dc, v, 1, mesh, 1, RECT_H]).0, 1);
    assert_eq!(call(&mut memory, [dc, v, 1, mesh, 0, TRIANGLE]), (0, INVALID));
    assert_eq!(call(&mut memory, [dc, v, 1, mesh, 1, TRIANGLE]).0, 1);
    assert_eq!(call(&mut memory, [dc, v, 3, mesh, 3, TRIANGLE]).0, 1);
    // {0, 1, 1}: no area but rows to draw; fails, no error set.
    assert_eq!(call(&mut memory, [dc, v, 3, mesh, 4, TRIANGLE]), (0, 0xDEAD_BEEF));
    // {1, 1, 1}: nothing to draw.
    let (v, mesh) = gradient_args(&mut memory, &vt, &[1, 1, 1]);
    assert_eq!(call(&mut memory, [dc, v, 3, mesh, 1, TRIANGLE]).0, 1);
}

#[test]
fn msimg32_gradient_fill_is_gdi32s_gdi_gradient_fill() {
    let (ctx, mut memory) = setup();
    let dc = colour_dc(&ctx, &mut memory, 2, 1, WHITE);
    let (v, mesh) = gradient_args(&mut memory, &[vertex(0, 0, 0, 0xFF00, 0, 0), vertex(1, 1, 0, 0, 0, 0)], &[0, 1]);
    let result = crate::win32::dispatch_with_memory(&ctx, &mut memory, "MSIMG32.dll", &ImportName::ByName("GradientFill".into()), &[dc, v, 2, mesh, 1, RECT_V], 0);
    assert_eq!(result.map(|r| r.value), Some(1));
    assert_eq!(row(&ctx, &mut memory, dc, 0, 2), [GREEN, WHITE]);
}

#[test]
fn gradient_fill_draws_the_guests_small_pictures() {
    let (ctx, mut memory) = setup();
    // Vertical, moved a row down by the viewport origin: rows 1 to 4
    // from green down to (not including) black.
    let tall = colour_dc(&ctx, &mut memory, 1, 6, WHITE);
    gdi(&ctx, &mut memory, "SetViewportOrgEx", &[tall, 0, 1, 0]);
    assert_eq!(fill(&ctx, &mut memory, tall, &[vertex(0, 0, 0, 0xFF00, 0, 0), vertex(1, 4, 0, 0, 0, 0)], &[0, 1], RECT_V), 1);
    gdi(&ctx, &mut memory, "SetViewportOrgEx", &[tall, 0, 0, 0]);
    let column: Vec<u32> = (0..6).map(|y| gdi(&ctx, &mut memory, "GetPixel", &[tall, 0, y])).collect();
    assert_eq!(column, [WHITE, GREEN, 0x00_BF00, 0x00_7F00, 0x00_3F00, WHITE]);
    // A triangle: red (0, 0), green (4, 0), blue (0, 4); at (1, 1) the
    // weights 8, 4, 4 of 16. Rows of 4, 3, 2, 1 pixels.
    let square = colour_dc(&ctx, &mut memory, 5, 5, WHITE);
    let tri = [vertex(0, 0, 0xFF00, 0, 0, 0), vertex(4, 0, 0, 0xFF00, 0, 0), vertex(0, 4, 0, 0, 0xFF00, 0)];
    assert_eq!(fill(&ctx, &mut memory, square, &tri, &[2, 0, 1], TRIANGLE), 1);
    let at = |memory: &mut Reads, x: u32, y: u32| gdi(&ctx, memory, "GetPixel", &[square, x, y]);
    assert_eq!([at(&mut memory, 0, 0), at(&mut memory, 1, 1)], [RED, 0x3F_3F7F]);
    assert_eq!([at(&mut memory, 3, 0), at(&mut memory, 4, 0)], [0x00_BF3F, WHITE]);
    assert_eq!([at(&mut memory, 2, 2), at(&mut memory, 0, 3), at(&mut memory, 1, 3)], [WHITE, 0xBF_003F, WHITE]);
    // (4, 0), (0, 4), (0, 4): rows but no area. Refused, no error set.
    ctx.shared.borrow_mut().last_error = 0xDEAD_BEEF;
    assert_eq!(fill(&ctx, &mut memory, square, &tri, &[1, 2, 2], TRIANGLE), 0);
    assert_eq!(ctx.shared.borrow().last_error, 0xDEAD_BEEF);
}
