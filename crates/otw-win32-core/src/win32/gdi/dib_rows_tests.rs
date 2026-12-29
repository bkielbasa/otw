//! A section's rows on their way into a blit (#1785): the 32-bit rows
//! taken straight from the bytes are the ones the decoder gives, and rows
//! that are the whole surface are handed over, not copied. Counted in
//! pixels copied.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::dib_rows::{give_decoded_rows, plain_rows};
use super::*;

fn info(width: i32, height: i32) -> DibInfo {
    DibInfo { width, height, bpp: 32, compression: 0, size_image: 0, header_size: 40, colors: Vec::new(), color_count: 0, masks: None, table_va: 0 }
}

#[test]
fn the_rows_taken_straight_are_the_decoders() {
    let (width, lines) = (37usize, 9usize);
    let data: Vec<u8> = (0..width * lines * 4).map(|i| (i * 7 + i / 5) as u8).collect();
    for bottom_up in [true, false] {
        for alpha in [true, false] {
            let mut surface = if alpha { Surface::with_alpha(width as i32, lines as i32) } else { Surface::new(width as i32, lines as i32, 24) };
            let height = if bottom_up { lines as i32 } else { -(lines as i32) };
            decode_dib(&info(width as i32, height), &data, &mut surface, 0, lines);
            let ours = plain_rows(&data, width, lines, bottom_up, surface.keep()).unwrap();
            assert_eq!(ours, surface.pixels, "bottom-up {bottom_up}, alpha {alpha}");
        }
    }
    // Too few bytes, or no rows at all: the decoder's to deal with.
    assert_eq!(plain_rows(&data[..data.len() - 1], width, lines, true, u32::MAX), None);
    assert_eq!(plain_rows(&data, 0, lines, true, u32::MAX), None);
    assert_eq!(plain_rows(&data, width, 0, true, u32::MAX), Some(Vec::new()));
}

fn section(shared: &mut SharedState, width: i32, height: i32) -> u32 {
    let section = DibSection { bits: 0x5000, width, height, bpp: 32, colors: Vec::new(), masks: None };
    shared.gdi.insert(GdiObject::Bitmap(Bitmap { surface: Surface::new(width, height, 32), dib: Some(section) }))
}

#[test]
fn rows_that_are_the_whole_surface_are_handed_over_and_others_copied() {
    let mut shared = SharedState::default();
    let handle = section(&mut shared, 4, 3);
    // All three rows: none copied, and the old pixels come back.
    let mut whole = DecodedRows { handle, bits: 0x5000, top: 0, bottom: 3, pixels: (1..=12).collect() };
    assert_eq!(give_decoded_rows(&mut shared, &mut whole), Some(0), "pixels copied");
    assert_eq!(shared.gdi.bitmap_surface(handle).unwrap().pixels, (1..=12).collect::<Vec<u32>>());
    assert_eq!(whole.pixels, [0; 12]);
    // Two of them: copied, the third left.
    let mut part = DecodedRows { handle, bits: 0x5000, top: 1, bottom: 3, pixels: vec![7; 8] };
    assert_eq!(give_decoded_rows(&mut shared, &mut part), Some(8));
    assert_eq!(shared.gdi.bitmap_surface(handle).unwrap().pixels, [1, 2, 3, 4, 7, 7, 7, 7, 7, 7, 7, 7]);
    // A section that changed meanwhile takes neither.
    for mut rows in [
        DecodedRows { handle, bits: 0x6000, top: 0, bottom: 3, pixels: vec![9; 12] },
        DecodedRows { handle, bits: 0x5000, top: 0, bottom: 3, pixels: vec![9; 11] },
        DecodedRows { handle: handle + 4, bits: 0x5000, top: 0, bottom: 3, pixels: vec![9; 12] },
    ] {
        assert_eq!(give_decoded_rows(&mut shared, &mut rows), None);
    }
    assert_eq!(shared.gdi.bitmap_surface(handle).unwrap().pixels, [1, 2, 3, 4, 7, 7, 7, 7, 7, 7, 7, 7]);
}

/// Memory that can be read without the process's lock, as the bare-metal
/// kernel's, or not.
struct Unlocked(crate::win32::nt6::testing::Sparse, bool);

impl GuestMemory for Unlocked {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn read_bytes_unlocked(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        if self.1 { self.0.read_bytes(va, len) } else { None }
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
}

/// A 256 x 80 section, bottom-up or top-down, blitted whole and then in
/// part into a bitmap twice (the second with other pixels): the bitmap
/// after each.
fn blits(unlocked: bool, bottom_up: bool) -> Vec<Vec<u32>> {
    let ctx = ApiContext::default();
    let mut memory = Unlocked(crate::win32::nt6::testing::Sparse::new(8), unlocked);
    let call = |memory: &mut Unlocked, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
    };
    let (w, h) = (256u32, 80u32);
    let height = if bottom_up { h } else { (-(h as i32)) as u32 };
    let header: Vec<u8> = [40u32, w, height].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(0x1000, &header);
    let source = call(&mut memory, "CreateCompatibleDC", &[0]);
    let section = call(&mut memory, "CreateDIBSection", &[source, 0x1000, 0, 0x2000, 0, 0]);
    call(&mut memory, "SelectObject", &[source, section]);
    let bits = memory.read_bytes(0x2000, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
    let target = call(&mut memory, "CreateCompatibleDC", &[0]);
    let bitmap = call(&mut memory, "CreateCompatibleBitmap", &[source, w, h]);
    call(&mut memory, "SelectObject", &[target, bitmap]);
    let mut shown = Vec::new();
    for round in 0..2u32 {
        let picture: Vec<u8> = (0..w * h).flat_map(|i| (0xAA00_0000 | (i.wrapping_mul(0x9E37_79B1) >> 8) ^ round).to_le_bytes()).collect();
        memory.write_bytes(bits, &picture);
        for (y, rows) in [(0, h), (4, 64)] {
            assert_eq!(call(&mut memory, "BitBlt", &[target, 0, y, w, rows, source, 0, y, 0x00CC_0020]), 1);
            shown.push(ctx.shared.borrow().gdi.bitmap_surface(bitmap).unwrap().pixels.clone());
        }
    }
    shown
}

#[test]
fn a_whole_section_blitted_without_the_lock_is_the_picture_read_with_it() {
    for bottom_up in [true, false] {
        let with_lock = blits(false, bottom_up);
        assert!(blits(true, bottom_up) == with_lock, "bottom-up {bottom_up}");
        assert!(with_lock[0] != with_lock[2] && with_lock[0].iter().any(|&p| p != 0), "pictures that differ");
    }
}
