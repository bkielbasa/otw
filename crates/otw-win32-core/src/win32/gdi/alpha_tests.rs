//! Tests of AlphaBlend and of the alpha bytes of 32-bit sections and bitmaps.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{BLACK, BLUE, GREEN, RED, Reads, WHITE, blend, cc_section, colour_dc, gdi, le_words, mono, row, section_dc, setup, words};

// ── AlphaBlend, GetRegionData, ExtCreateRegion (#257, #258) ──

const PINK: u32 = 0x007F_7FFF; // RGB(255, 127, 127)

#[test]
fn alpha_blend_mixes_by_the_constant_alpha_and_stretches() {
    let (ctx, mut memory) = setup();
    // A quarter of blue over black: 255 * 64 / 255, rounded.
    let src = colour_dc(&ctx, &mut memory, 1, 1, BLUE);
    let dst = colour_dc(&ctx, &mut memory, 2, 1, BLACK);
    assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 1, 1, src, 0, 0, 1, 1, blend(0x40, 0)]), 1);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 2), [0x40_0000, BLACK]);
    // Half of red over white.
    let red = colour_dc(&ctx, &mut memory, 1, 1, RED);
    let white = colour_dc(&ctx, &mut memory, 1, 1, WHITE);
    gdi(&ctx, &mut memory, "GdiAlphaBlend", &[white, 0, 0, 1, 1, red, 0, 0, 1, 1, blend(128, 0)]);
    assert_eq!(row(&ctx, &mut memory, white, 0, 1), [PINK]);
    // Fully opaque and stretched: a StretchBlt.
    let pair = colour_dc(&ctx, &mut memory, 2, 1, RED);
    gdi(&ctx, &mut memory, "SetPixelV", &[pair, 1, 0, GREEN]);
    let wide = colour_dc(&ctx, &mut memory, 4, 2, WHITE);
    assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[wide, 0, 0, 4, 2, pair, 0, 0, 2, 1, blend(255, 0)]), 1);
    for y in 0..2 {
        assert_eq!(row(&ctx, &mut memory, wide, y, 4), [RED, RED, GREEN, GREEN]);
    }
}

#[test]
fn alpha_blend_with_source_alpha_reads_a_premultiplied_32_bit_section() {
    let (ctx, mut memory) = setup();
    // Half-transparent red (premultiplied), then a clear pixel.
    let (src, _) = section_dc(&ctx, &mut memory, 2, &[0x8080_0000, 0x0000_0000], 0x1000);
    let dst = colour_dc(&ctx, &mut memory, 2, 1, WHITE);
    // MSIMG32's AlphaBlend is GDI32's GdiAlphaBlend.
    let alpha_blend = |memory: &mut Reads, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "MSIMG32.dll", &ImportName::ByName("AlphaBlend".into()), args, 0).unwrap().value;
    assert_eq!(alpha_blend(&mut memory, &[dst, 0, 0, 2, 1, src, 0, 0, 2, 1, blend(255, 1)]), 1);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 2), [PINK, WHITE]);
    // The constant alpha on top: half of opaque white over black.
    let black = colour_dc(&ctx, &mut memory, 1, 1, BLACK);
    let (opaque, _) = section_dc(&ctx, &mut memory, 1, &[0xFFFF_FFFF], 0x1400);
    alpha_blend(&mut memory, &[black, 0, 0, 1, 1, opaque, 0, 0, 1, 1, blend(128, 1)]);
    assert_eq!(row(&ctx, &mut memory, black, 0, 1), [0x80_8080]);
}

#[test]
fn alpha_blend_into_a_32_bit_section_blends_its_alpha_and_keeps_the_rest() {
    let (ctx, mut memory) = setup();
    let (src, _) = section_dc(&ctx, &mut memory, 1, &[0x8080_0000], 0x1000);
    let (dst, bits) = section_dc(&ctx, &mut memory, 2, &[0x11FF_FFFF, 0x22FF_FFFF], 0x1400);
    assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 1, 1, src, 0, 0, 1, 1, blend(255, 1)]), 1);
    // 0x80 + 0x11 * 127 / 255 rounded; the other pixel's alpha kept.
    assert_eq!(words(&mut memory, bits, 2), [0x88FF_7F7F, 0x22FF_FFFF]);
}

// ── Alpha bytes of 32-bit sections and bitmaps through GDI (#264, #265) ──

#[test]
fn drawing_into_a_32_bit_section_keeps_the_alpha_of_pixels_it_does_not_draw() {
    let (ctx, mut memory) = setup();
    let (dc, bits) = cc_section(&ctx, &mut memory, 4, 1, 0x1000);
    // One pixel by SetPixel, one by PatBlt with a brush: alpha 0.
    gdi(&ctx, &mut memory, "SetPixelV", &[dc, 0, 0, RED]);
    let brush = gdi(&ctx, &mut memory, "CreateSolidBrush", &[BLUE]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, brush]);
    gdi(&ctx, &mut memory, "PatBlt", &[dc, 1, 0, 1, 1, 0x00F0_0021]);
    assert_eq!(words(&mut memory, bits, 4), [0x00FF_0000, 0x0000_00FF, 0xCCCC_CCCC, 0xCCCC_CCCC]);
    // GetPixel reads the colour only.
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 3, 0]), 0xCC_CCCC);
}

#[test]
fn raster_operations_work_on_a_32_bit_sections_alpha_byte_as_windows() {
    let (ctx, mut memory) = setup();
    let (dc, bits) = cc_section(&ctx, &mut memory, 5, 1, 0x1000);
    let brush = gdi(&ctx, &mut memory, "CreateSolidBrush", &[WHITE]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, brush]);
    // DSTINVERT inverts the alpha too; PATINVERT (with alpha 0)
    // keeps it; WHITENESS sets it; BLACKNESS clears it; PATCOPY: 0.
    for (x, rop) in [(0, 0x0055_0009u32), (1, 0x005A_0049), (2, 0x00FF_0062), (3, 0x0000_0042), (4, 0x00F0_0021)] {
        gdi(&ctx, &mut memory, "PatBlt", &[dc, x, 0, 1, 1, rop]);
    }
    assert_eq!(words(&mut memory, bits, 5), [0x3333_3333, 0xCC33_3333, 0xFFFF_FFFF, 0, 0x00FF_FFFF]);
    // A pen's ROP2: R2_NOT inverts, R2_XORPEN keeps, R2_COPYPEN clears.
    let (dc, bits) = cc_section(&ctx, &mut memory, 3, 1, 0x2000);
    for (x, mode) in [(0u32, 6u32), (1, 7), (2, 13)] {
        gdi(&ctx, &mut memory, "SetROP2", &[dc, mode]);
        gdi(&ctx, &mut memory, "MoveToEx", &[dc, x, 0, 0]);
        gdi(&ctx, &mut memory, "LineTo", &[dc, x + 1, 0]);
    }
    assert_eq!(words(&mut memory, bits, 3), [0x3333_3333, 0xCCCC_CCCC, 0]);
}

#[test]
fn a_copy_between_32_bit_sections_copies_alpha_and_one_from_24_bits_sets_0() {
    let (ctx, mut memory) = setup();
    let (src, _) = section_dc(&ctx, &mut memory, 2, &[0x8011_2233, 0x0044_5566], 0x1000);
    let (dst, bits) = cc_section(&ctx, &mut memory, 6, 1, 0x2000);
    gdi(&ctx, &mut memory, "BitBlt", &[dst, 0, 0, 2, 1, src, 0, 0, 0x00CC_0020]);
    // StretchBlt, twice as wide, pixel by pixel.
    gdi(&ctx, &mut memory, "StretchBlt", &[dst, 2, 0, 4, 1, src, 0, 0, 2, 1, 0x00CC_0020]);
    assert_eq!(words(&mut memory, bits, 6), [0x8011_2233, 0x0044_5566, 0x8011_2233, 0x8011_2233, 0x0044_5566, 0x0044_5566]);
    // SRCAND: the alpha bytes ANDed.
    let (dst, bits) = cc_section(&ctx, &mut memory, 2, 1, 0x3000);
    gdi(&ctx, &mut memory, "BitBlt", &[dst, 0, 0, 2, 1, src, 0, 0, 0x0088_00C6]);
    assert_eq!(words(&mut memory, bits, 2), [0x8000_0000, 0x0044_4444]);
    // From a 24-bit bitmap: alpha 0.
    let plain = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let bitmap = gdi(&ctx, &mut memory, "CreateBitmap", &[1, 1, 1, 24, 0]);
    gdi(&ctx, &mut memory, "SelectObject", &[plain, bitmap]);
    gdi(&ctx, &mut memory, "SetPixelV", &[plain, 0, 0, WHITE]);
    gdi(&ctx, &mut memory, "BitBlt", &[dst, 1, 0, 1, 1, plain, 0, 0, 0x00CC_0020]);
    assert_eq!(words(&mut memory, bits, 2), [0x8000_0000, 0x00FF_FFFF]);
    // Into a 24-bit bitmap the alpha goes nowhere.
    gdi(&ctx, &mut memory, "BitBlt", &[plain, 0, 0, 1, 1, src, 0, 0, 0x00CC_0020]);
    assert_eq!(ctx.shared.borrow().gdi.bitmap_surface(bitmap).unwrap().pixels, [0x11_2233]);
}

#[test]
fn stretch_dibits_of_a_32_bit_dib_into_a_32_bit_section_copies_its_alpha() {
    let (ctx, mut memory) = setup();
    let (dst, bits) = cc_section(&ctx, &mut memory, 2, 1, 0x1000);
    let header: Vec<u8> = [40u32, 1, 1].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(0x2000, &header);
    memory.write_bytes(0x2100, &le_words(&[0x4012_3456]));
    gdi(&ctx, &mut memory, "StretchDIBits", &[dst, 0, 0, 1, 1, 0, 0, 1, 1, 0x2100, 0x2000, 0, 0x00CC_0020]);
    assert_eq!(words(&mut memory, bits, 2), [0x4012_3456, 0xCCCC_CCCC]);
}

#[test]
fn text_drawn_into_a_32_bit_section_has_alpha_0_and_the_rest_keeps_its_own() {
    let (ctx, mut memory) = setup();
    let (dc, bits) = section_dc(&ctx, &mut memory, 40, &[0xFF00_0000; 40 * 20], 0x1000);
    gdi(&ctx, &mut memory, "SetBkMode", &[dc, 1]);
    gdi(&ctx, &mut memory, "SetTextColor", &[dc, WHITE]);
    memory.write_bytes(0x3000, b"Ii");
    gdi(&ctx, &mut memory, "TextOutA", &[dc, 2, 2, 0x3000, 2]);
    let pixels = words(&mut memory, bits, 40 * 20);
    assert!(pixels.iter().any(|p| p & 0xFF_FFFF != 0), "some text");
    assert!(pixels.iter().all(|p| (p & 0xFF_FFFF != 0) == (p >> 24 == 0)), "alpha 0 exactly where text is");
}

#[test]
fn a_32_bit_bitmap_keeps_the_alpha_it_is_given_and_gives_it_back() {
    let (ctx, mut memory) = setup();
    // CreateBitmap(2, 1, 1, 32, bits): the alpha kept.
    memory.write_bytes(0x1000, &le_words(&[0x8080_0000, 0x00FF_FFFF]));
    let bitmap = gdi(&ctx, &mut memory, "CreateBitmap", &[2, 1, 1, 32, 0x1000]);
    // BITMAP: bmWidthBytes 8, bmBitsPixel 32.
    assert_eq!(gdi(&ctx, &mut memory, "GetObjectA", &[bitmap, 24, 0x2000]), 24);
    assert_eq!(words(&mut memory, 0x200C, 1), [8]);
    assert_eq!(memory.read_bytes(0x2012, 2).unwrap(), [32, 0]);
    // GetBitmapBits: its size without a buffer, then the bytes.
    assert_eq!(gdi(&ctx, &mut memory, "GetBitmapBits", &[bitmap, 0, 0]), 8);
    assert_eq!(gdi(&ctx, &mut memory, "GetBitmapBits", &[bitmap, 100, 0x3000]), 8);
    assert_eq!(words(&mut memory, 0x3000, 2), [0x8080_0000, 0x00FF_FFFF]);
    // SetBitmapBits, then GetDIBits as 32-bit BI_RGB.
    memory.write_bytes(0x1000, &le_words(&[0x4020_1008, 0xC0FF_EEDD]));
    assert_eq!(gdi(&ctx, &mut memory, "SetBitmapBits", &[bitmap, 8, 0x1000]), 8);
    let header: Vec<u8> = [40u32, 2, (-1i32) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(0x4000, &header);
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, bitmap, 0, 1, 0x5000, 0x4000, 0]), 1);
    assert_eq!(words(&mut memory, 0x5000, 2), [0x4020_1008, 0xC0FF_EEDD]);
    // Of a part of a row, only its whole pixels: 6 bytes, 1 pixel.
    memory.write_bytes(0x1000, &le_words(&[0x1111_1111, 0x2222_2222]));
    assert_eq!(gdi(&ctx, &mut memory, "SetBitmapBits", &[bitmap, 6, 0x1000]), 6);
    assert_eq!(gdi(&ctx, &mut memory, "GetBitmapBits", &[bitmap, 8, 0x3000]), 8);
    assert_eq!(words(&mut memory, 0x3000, 2), [0x1111_1111, 0xC0FF_EEDD]);
    // AlphaBlend uses it: premultiplied half red over white.
    memory.write_bytes(0x1000, &le_words(&[0x8080_0000]));
    let half = gdi(&ctx, &mut memory, "CreateBitmap", &[1, 1, 1, 32, 0x1000]);
    let src = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    gdi(&ctx, &mut memory, "SelectObject", &[src, half]);
    let dst = colour_dc(&ctx, &mut memory, 1, 1, WHITE);
    assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 1, 1, src, 0, 0, 1, 1, blend(255, 1)]), 1);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 1), [PINK]);
}

#[test]
fn alpha_blend_refuses_what_windows_refuses_and_draws_nothing() {
    let (ctx, mut memory) = setup();
    let src = colour_dc(&ctx, &mut memory, 2, 2, RED);
    let dst = colour_dc(&ctx, &mut memory, 4, 4, WHITE);
    let try_blend = |memory: &mut Reads, d: [i32; 4], s: [i32; 4], function: u32| {
        let args = [dst, d[0] as u32, d[1] as u32, d[2] as u32, d[3] as u32, src, s[0] as u32, s[1] as u32, s[2] as u32, s[3] as u32, function];
        gdi(&ctx, memory, "GdiAlphaBlend", &args)
    };
    // No mirroring.
    assert_eq!(try_blend(&mut memory, [4, 0, -4, 2], [0, 0, 2, 2], blend(255, 0)), 0);
    assert_eq!(try_blend(&mut memory, [0, 0, 2, 2], [2, 0, -2, 2], blend(255, 0)), 0);
    // The source rectangle inside the source.
    assert_eq!(try_blend(&mut memory, [0, 0, 2, 2], [1, 0, 2, 2], blend(255, 0)), 0);
    assert_eq!(try_blend(&mut memory, [0, 0, 2, 2], [-1, 0, 2, 2], blend(255, 0)), 0);
    // Only AC_SRC_OVER, and no AlphaFormat but AC_SRC_ALPHA.
    assert_eq!(try_blend(&mut memory, [0, 0, 2, 2], [0, 0, 2, 2], blend(255, 0) | 1), 0);
    assert_eq!(try_blend(&mut memory, [0, 0, 2, 2], [0, 0, 2, 2], blend(255, 2)), 0);
    assert!((0..4).all(|y| row(&ctx, &mut memory, dst, y, 4) == [WHITE; 4]), "nothing drawn");
    // AC_SRC_ALPHA wants 32 bits a pixel: not a 24-bit section, nor a
    // monochrome bitmap. A compatible bitmap is the display's 32 bits
    // (#268), so it can.
    let header: Vec<u8> = [40u32, 2, 2].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 24].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(0x1800, &header);
    let low = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[low, 0x1800, 0, 0x1900, 0, 0]);
    gdi(&ctx, &mut memory, "SelectObject", &[low, section]);
    assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 2, 2, low, 0, 0, 2, 2, blend(255, 1)]), 0);
    let mask = mono(&ctx, &mut memory, &["11", "11"]);
    let mono_dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    gdi(&ctx, &mut memory, "SelectObject", &[mono_dc, mask]);
    assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 2, 2, mono_dc, 0, 0, 2, 2, blend(255, 1)]), 0);
    let compatible = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let red = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[0, 2, 2]);
    gdi(&ctx, &mut memory, "SelectObject", &[compatible, red]);
    gdi(&ctx, &mut memory, "BitBlt", &[compatible, 0, 0, 2, 2, src, 0, 0, 0x00CC_0020]);
    assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 2, 2, compatible, 0, 0, 2, 2, blend(255, 1)]), 1);
    // The copy gave its pixels the source's alpha, 0: red added to white.
    assert_eq!(row(&ctx, &mut memory, dst, 0, 4), [WHITE; 4]);
    assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 2, 2, compatible, 0, 0, 2, 2, blend(255, 0)]), 1);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 4), [RED, RED, WHITE, WHITE], "without AC_SRC_ALPHA it is opaque");
    // A 32-bit DDB's own alpha counts: SetPixel left it 0, so red is
    // added to white.
    assert_eq!(try_blend(&mut memory, [0, 2, 2, 2], [0, 0, 2, 2], blend(255, 1)), 1);
    assert_eq!(row(&ctx, &mut memory, dst, 2, 4), [WHITE, WHITE, WHITE, WHITE]);
    // Overlapping rectangles on one DC.
    assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 1, 1, 2, 2, dst, 0, 0, 2, 2, blend(255, 0)]), 0);
    assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 2, 2, 2, 2, dst, 0, 0, 2, 2, blend(255, 0)]), 1);
}
