//! Tests of BI_BITFIELDS sections: 565, 555, 10-10-10 and a V5 header's masks.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{BLUE, RED, WHITE, bitfields_header, bitfields_section, cc_section, colour_dc, gdi, halfwords, le_words, setup, words};

#[test]
fn a_field_reads_its_top_8_bits_repeating_short_ones_and_writes_its_top_bits() {
    // 565: red 5 bits, green 6.
    let (red, green) = (Field::of(0xF800), Field::of(0x07E0));
    assert_eq!((red.put(0xFF), green.put(0xFF), red.put(0x84)), (0xF800, 0x07E0, 0x8000));
    assert_eq!((red.get(0xF800), green.get(0x07E0), red.get(0x0800), green.get(0x0020)), (0xFF, 0xFF, 0x08, 0x04));
    // 10 bits: the top 8 read, written with the low 2 bits 0.
    let wide = Field::of(0x3FF0_0000);
    assert_eq!((wide.put(0xFF), wide.put(0x80), wide.get(0x3FF0_0000), wide.get(0x2030_0000)), (0x3FC0_0000, 0x2000_0000, 0xFF, 0x80));
    // A mask of 0, and one of all 32 bits (its top byte).
    assert_eq!((Field::of(0).put(0xFF), Field::of(0).get(!0)), (0, 0));
    assert_eq!((Field::of(!0).put(0xAB), Field::of(!0).get(0xAB00_0000)), (0xAB00_0000, 0xAB));
    // Only the lowest run of a broken mask counts.
    assert_eq!(Field::of(0xF0F0), Field::of(0x00F0));
}

#[test]
fn a_565_section_gets_565_pixels_and_keeps_the_ones_it_does_not_draw() {
    let (ctx, mut memory) = setup();
    let header = bitfields_header(40, 4, 1, 16, Some((0xF800, 0x07E0, 0x001F)));
    let (dc, section, bits) = bitfields_section(&ctx, &mut memory, &header, 0x1000);
    memory.write_bytes(bits, &[0x34, 0x12, 0x34, 0x12, 0x34, 0x12, 0xFF, 0xFF]);
    gdi(&ctx, &mut memory, "SetPixelV", &[dc, 0, 0, RED]);
    gdi(&ctx, &mut memory, "SetPixelV", &[dc, 1, 0, 0x00_FF00]);
    gdi(&ctx, &mut memory, "SetPixelV", &[dc, 2, 0, BLUE]);
    assert_eq!(halfwords(&mut memory, bits, 4), [0xF800, 0x07E0, 0x001F, 0xFFFF]);
    // GetPixel reads 565: 0x1234 is (2, 17, 20), (0x10, 0x45, 0xA5).
    memory.write_bytes(bits, &[0x34, 0x12]);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 0, 0]), 0xA5_4510);
    // GetObject: a DIBSECTION with BI_BITFIELDS and the masks.
    assert_eq!(gdi(&ctx, &mut memory, "GetObjectA", &[section, 84, 0x3000]), 84);
    assert_eq!(words(&mut memory, 0x3000 + 24 + 16, 1), [3]);
    assert_eq!(words(&mut memory, 0x3000 + 64, 3), [0xF800, 0x07E0, 0x001F]);
}

#[test]
fn a_16_bit_bi_rgb_section_is_555_and_keeps_its_top_bit() {
    let (ctx, mut memory) = setup();
    let header = bitfields_header(40, 2, 1, 16, None);
    let (dc, section, bits) = bitfields_section(&ctx, &mut memory, &header, 0x1000);
    memory.write_bytes(bits, &[0xFF, 0xFF, 0xFF, 0xFF]);
    gdi(&ctx, &mut memory, "SetPixelV", &[dc, 0, 0, RED]);
    assert_eq!(halfwords(&mut memory, bits, 2), [0x7C00, 0xFFFF]);
    // As on Windows its DIBSECTION says BI_BITFIELDS, 555.
    gdi(&ctx, &mut memory, "GetObjectA", &[section, 84, 0x3000]);
    assert_eq!(words(&mut memory, 0x3000 + 40, 1), [3]);
    assert_eq!(words(&mut memory, 0x3000 + 64, 3), [0x7C00, 0x03E0, 0x001F]);
}

#[test]
fn a_pixel_drawn_in_the_colour_it_had_is_written_whole() {
    // A bottom-up 3x2 555 section (rows of 8 bytes, 2 of them padding),
    // all 0xFF: each pixel white with the unused top bit set. Windows
    // writes a drawn pixel whole, white as 0x7FFF, though it was white
    // already; the others keep their top bit (#321).
    let (ctx, mut memory) = setup();
    let mut header = bitfields_header(40, 3, 2, 16, None);
    header[8..12].copy_from_slice(&2i32.to_le_bytes());
    let (dc, _, bits) = bitfields_section(&ctx, &mut memory, &header, 0x1000);
    memory.write_bytes(bits, &[0xFF; 16]);
    // (1, 0): the top row, the section's second line.
    gdi(&ctx, &mut memory, "SetPixelV", &[dc, 1, 0, WHITE]);
    assert_eq!(halfwords(&mut memory, bits, 8), [0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF, 0x7FFF, 0xFFFF, 0xFFFF]);
    // WHITENESS over the first two pixels of the bottom row.
    gdi(&ctx, &mut memory, "PatBlt", &[dc, 0, 1, 2, 1, 0x00FF_0062]);
    assert_eq!(halfwords(&mut memory, bits, 8), [0x7FFF, 0x7FFF, 0xFFFF, 0xFFFF, 0xFFFF, 0x7FFF, 0xFFFF, 0xFFFF]);
    // A copy from a white bitmap (the rows' fast path) onto (2, 0).
    let white = colour_dc(&ctx, &mut memory, 1, 1, WHITE);
    gdi(&ctx, &mut memory, "BitBlt", &[dc, 2, 0, 1, 1, white, 0, 0, 0x00CC_0020]);
    assert_eq!(halfwords(&mut memory, bits, 8), [0x7FFF, 0x7FFF, 0xFFFF, 0xFFFF, 0xFFFF, 0x7FFF, 0x7FFF, 0xFFFF]);
    // SetDIBits writes the lines it is given whole: line 0 (the bottom row).
    let mut info = bitfields_header(40, 3, 2, 16, None);
    info[8..12].copy_from_slice(&2i32.to_le_bytes());
    memory.write_bytes(0x2000, &info);
    memory.write_bytes(0x2100, &[0xFF, 0x7F, 0xFF, 0x7F, 0xFF, 0x7F, 0, 0]);
    let section = gdi(&ctx, &mut memory, "GetCurrentObject", &[dc, 7]);
    let other = gdi(&ctx, &mut memory, "CreateBitmap", &[1, 1, 1, 1, 0]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, other]);
    memory.write_bytes(bits, &[0xFF; 16]);
    assert_eq!(gdi(&ctx, &mut memory, "SetDIBits", &[0, section, 0, 1, 0x2100, 0x2000, 0]), 1);
    assert_eq!(halfwords(&mut memory, bits, 8), [0x7FFF, 0x7FFF, 0x7FFF, 0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF]);
}

#[test]
fn without_knowing_what_was_drawn_a_pixel_of_the_colour_it_had_keeps_its_bits() {
    // 555 pixels, the second line's: 0xFFFF and 0x7FFF are both white.
    let fields = Fields::of(masks_of(16, None));
    let old = [0xFF, 0xFF, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00];
    let mut new = [0xFF, 0x7F, 0x1F, 0x00, 0xFF, 0x7F, 0x00, 0x00];
    keep_undrawn(fields, (16, 2, -2), None, &old, &mut new);
    assert_eq!(new, [0xFF, 0xFF, 0x1F, 0x00, 0xFF, 0xFF, 0x00, 0x00]);
    // Knowing it: the pixel drawn (bit 2, the second line's first) whole.
    let mut new = [0xFF, 0x7F, 0x1F, 0x00, 0xFF, 0x7F, 0x00, 0x00];
    keep_undrawn(fields, (16, 2, -2), Some(&[0b100]), &old, &mut new);
    assert_eq!(new, [0xFF, 0xFF, 0x00, 0x00, 0xFF, 0x7F, 0x00, 0x00]);
}

#[test]
fn a_10_10_10_section_gets_its_fields_and_keeps_the_pixels_it_does_not_draw() {
    let (ctx, mut memory) = setup();
    let header = bitfields_header(40, 3, 1, 32, Some((0x3FF0_0000, 0x000F_FC00, 0x0000_03FF)));
    let (dc, _, bits) = bitfields_section(&ctx, &mut memory, &header, 0x1000);
    memory.write_bytes(bits, &le_words(&[0, 0xFFFF_FFFF, 0x200F_F004]));
    gdi(&ctx, &mut memory, "SetPixelV", &[dc, 0, 0, WHITE]);
    assert_eq!(words(&mut memory, bits, 3), [0x3FCF_F3FC, 0xFFFF_FFFF, 0x200F_F004]);
    // Not 0x00RRGGBB: GetPixel reads the fields (0x200, 0x3FC, 0x004).
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 2, 0]), 0x01_FF80);
}

#[test]
fn a_v5_headers_masks_are_its_own_fields() {
    // A BITMAPV5HEADER (124 bytes) with BI_BITFIELDS: bV5RedMask.. at
    // offset 40, no masks after the header.
    let (ctx, mut memory) = setup();
    let header = bitfields_header(124, 1, 1, 16, Some((0xF800, 0x07E0, 0x001F)));
    assert_eq!(header.len(), 124);
    let (dc, section, bits) = bitfields_section(&ctx, &mut memory, &header, 0x1000);
    gdi(&ctx, &mut memory, "SetPixelV", &[dc, 0, 0, 0x00_FF00]);
    assert_eq!(halfwords(&mut memory, bits, 1), [0x07E0]);
    gdi(&ctx, &mut memory, "GetObjectA", &[section, 84, 0x3000]);
    assert_eq!(words(&mut memory, 0x3000 + 64, 3), [0xF800, 0x07E0, 0x001F]);
    // StretchDIBits of a V5 565 DIB: its pixels after the 124 bytes.
    let (dst, dst_bits) = cc_section(&ctx, &mut memory, 1, 1, 0x4000);
    memory.write_bytes(0x5000, &header);
    memory.write_bytes(0x5100, &[0x1F, 0x00]);
    gdi(&ctx, &mut memory, "StretchDIBits", &[dst, 0, 0, 1, 1, 0, 0, 1, 1, 0x5100, 0x5000, 0, 0x00CC_0020]);
    assert_eq!(words(&mut memory, dst_bits, 1)[0] & 0xFF_FFFF, 0xFF);
}

#[test]
fn bitfields_windows_refuses() {
    let (ctx, mut memory) = setup();
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let mut create = |header: Vec<u8>, usage: u32| {
        memory.write_bytes(0x1000, &header);
        gdi(&ctx, &mut memory, "CreateDIBSection", &[dc, 0x1000, usage, 0x1800, 0, 0])
    };
    // A mask of 0; BI_BITFIELDS at 24 bits; with DIB_PAL_COLORS.
    assert_eq!(create(bitfields_header(40, 2, 2, 16, Some((0, 0, 0))), 0), 0);
    assert_eq!(create(bitfields_header(40, 2, 2, 16, Some((3, 0, 7))), 0), 0);
    assert_eq!(create(bitfields_header(40, 2, 2, 24, Some((0xFF_0000, 0xFF00, 0xFF))), 0), 0);
    assert_eq!(create(bitfields_header(40, 2, 2, 16, Some((0xF800, 0x07E0, 0x001F))), 1), 0);
    // Garbage is fine.
    assert_ne!(create(bitfields_header(40, 2, 2, 16, Some((0x55, 0x44, 0x33))), 0), 0);
    // SetDIBits refuses a 0 mask too; StretchDIBits does not.
    let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[0, 2, 2]);
    memory.write_bytes(0x2000, &bitfields_header(40, 2, 2, 16, Some((0, 0, 0))));
    assert_eq!(gdi(&ctx, &mut memory, "SetDIBits", &[dc, bitmap, 0, 1, 0x3000, 0x2000, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 87);
    assert_ne!(gdi(&ctx, &mut memory, "StretchDIBits", &[dc, 0, 0, 1, 1, 0, 0, 1, 1, 0x3000, 0x2000, 0, 0x00CC_0020]), 0);
}

#[test]
fn get_dibits_writes_the_sections_masks_and_lays_pixels_out_by_them() {
    let (ctx, mut memory) = setup();
    let header = bitfields_header(40, 2, 1, 16, Some((0xF800, 0x07E0, 0x001F)));
    let (dc, section, bits) = bitfields_section(&ctx, &mut memory, &header, 0x1000);
    memory.write_bytes(bits, &[0x00, 0xF8, 0x1F, 0x00]);
    // The query: 16 bits, BI_BITFIELDS, the masks not yet.
    memory.write_bytes(0x2000, &[0u8; 52]);
    memory.write_bytes(0x2000, &40u32.to_le_bytes());
    assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 0, 0, 0x2000, 0]), 1);
    assert_eq!(halfwords(&mut memory, 0x2000 + 14, 1), [16]);
    assert_eq!(words(&mut memory, 0x2000 + 16, 1), [3]);
    assert_eq!(words(&mut memory, 0x2000 + 40, 3), [0, 0, 0]);
    // With bits: the section's masks, its pixels as they are.
    assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 1, 0x3000, 0x2000, 0]), 1);
    assert_eq!(words(&mut memory, 0x2000 + 40, 3), [0xF800, 0x07E0, 0x001F]);
    assert_eq!(halfwords(&mut memory, 0x3000, 2), [0xF800, 0x001F]);
    // Asked for BI_RGB: 555 pixels (no masks written past the header, #383).
    memory.write_bytes(0x2000 + 16, &0u32.to_le_bytes());
    gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 1, 0x3000, 0x2000, 0]);
    assert_eq!(halfwords(&mut memory, 0x3000, 2), [0x7C00, 0x001F]);
    // 32-bit BI_BITFIELDS with the caller's masks, red and blue swapped.
    memory.write_bytes(0x4000, &bitfields_header(40, 2, 1, 32, Some((0xFF, 0xFF00, 0xFF_0000))));
    gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 1, 0x5000, 0x4000, 0]);
    assert_eq!(words(&mut memory, 0x4000 + 40, 3), [0xFF, 0xFF00, 0xFF_0000]);
    assert_eq!(words(&mut memory, 0x5000, 2), [0xFF, 0xFF_0000]);
    // BI_BITFIELDS at 24 bits fails.
    memory.write_bytes(0x4000, &bitfields_header(40, 2, 1, 24, Some((0xFF, 0xFF00, 0xFF_0000))));
    assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 1, 0x5000, 0x4000, 0]), 0);
}

#[test]
fn get_dibits_asked_for_bi_rgb_writes_nothing_past_a_bitmapinfoheader() {
    // #383: Qt (qt_imageFromWinIconHBITMAP) reads its own 32-bit
    // BI_RGB section back with GetDIBits into a BITMAPINFO on its
    // stack (a 40-byte header and one colour); the masks written at
    // +40..+52 ran over the /GS cookie after it.
    let (ctx, mut memory) = setup();
    let (dc, section, bits) = bitfields_section(&ctx, &mut memory, &bitfields_header(40, 2, 1, 32, None), 0x1000);
    memory.write_bytes(bits, &le_words(&[0x0012_3456, 0x00AB_CDEF]));
    memory.write_bytes(0x2000, &bitfields_header(40, 2, 1, 32, None));
    memory.write_bytes(0x2000 + 40, &le_words(&[0xC0C0_C0C0, 0xC0C0_C0C0, 0xC0C0_C0C0]));
    assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 1, 0x3000, 0x2000, 0]), 1);
    assert_eq!(words(&mut memory, 0x2000 + 40, 3), [0xC0C0_C0C0; 3], "nothing written past the header");
    assert_eq!(words(&mut memory, 0x3000, 2), [0x0012_3456, 0x00AB_CDEF]);
    // A 16-bit one too.
    let (dc, section, _) = bitfields_section(&ctx, &mut memory, &bitfields_header(40, 2, 1, 16, Some((0xF800, 0x07E0, 0x001F))), 0x5000);
    memory.write_bytes(0x2000, &bitfields_header(40, 2, 1, 16, None));
    memory.write_bytes(0x2000 + 40, &le_words(&[0xC0C0_C0C0, 0xC0C0_C0C0, 0xC0C0_C0C0]));
    assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 1, 0x3000, 0x2000, 0]), 1);
    assert_eq!(words(&mut memory, 0x2000 + 40, 3), [0xC0C0_C0C0; 3]);
    // A V5 header has the masks as its own fields: they are filled in.
    memory.write_bytes(0x6000, &bitfields_header(124, 2, 1, 16, None));
    assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 1, 0x3000, 0x6000, 0]), 1);
    assert_eq!(words(&mut memory, 0x6000 + 40, 3), [0xF800, 0x07E0, 0x001F]);
}

#[test]
fn set_dibits_and_a_dib_file_decode_by_the_masks() {
    let (ctx, mut memory) = setup();
    let (dc, _, bits) = bitfields_section(&ctx, &mut memory, &bitfields_header(40, 2, 1, 32, None), 0x1000);
    let bitmap = gdi(&ctx, &mut memory, "GetCurrentObject", &[dc, 7]);
    // A 565 DIB into a 32-bit section.
    memory.write_bytes(0x2000, &bitfields_header(40, 2, 1, 16, Some((0xF800, 0x07E0, 0x001F))));
    memory.write_bytes(0x3000, &[0xE0, 0x07, 0x00, 0xF8]);
    assert_eq!(gdi(&ctx, &mut memory, "SetDIBits", &[dc, bitmap, 0, 1, 0x3000, 0x2000, 0]), 1);
    assert_eq!(words(&mut memory, bits, 2), [0x00_FF00, 0xFF_0000]);
    // A packed 10-10-10 DIB (a .bmp's), its pixels after the masks.
    let mut file = bitfields_header(40, 1, 1, 32, Some((0x3FF0_0000, 0x000F_FC00, 0x0000_03FF)));
    file.extend(le_words(&[0x3FF0_0000]));
    let mut bmp = b"BM".to_vec();
    bmp.extend(le_words(&[14 + file.len() as u32, 0, 0]));
    bmp.extend(&file);
    let surface = surface_from_bmp_file(&bmp).unwrap();
    assert_eq!(surface.get(0, 0), Some(0xFF_0000));
}
