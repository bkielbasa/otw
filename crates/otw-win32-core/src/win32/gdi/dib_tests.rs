//! Tests of DIB sections kept in step with guest memory, DIBs decoded and bitmap files.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{Reads, bitfields_header, bitfields_section, gdi, setup};

#[test]
fn a_deleted_dib_sections_bits_go_back_to_the_heap() {
    // VLC's Qt makes a window-sized DIB section as its backing store
    // and deletes it when the video window changes, each time the clip
    // loops: their bits stayed in the heap until it was full and
    // CreateDIBSection failed (Qt's qFatal, "createDIB: CreateDIBSection
    // failed", at about the ninth loop).
    let ctx = ApiContext::default();
    let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
    let header: Vec<u8> = [40u32, 16, 8].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(0x1000, &header);
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let bits_of = |memory: &mut Reads| memory.read_bytes(0x2000, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
    let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x2000, 0, 0]);
    let bits = bits_of(&mut memory);
    assert_eq!(ctx.shared.borrow().heap.size_of(bits), Some(16 * 8 * 4));
    assert_eq!(gdi(&ctx, &mut memory, "DeleteObject", &[section]), 1);
    assert_eq!(ctx.shared.borrow().heap.size_of(bits), None, "the bits are free");
    assert_eq!(gdi(&ctx, &mut memory, "DeleteObject", &[section]), 0, "deleted once");
    // One still selected into a DC keeps its bits: the program may
    // still draw there through the DC.
    let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x2000, 0, 0]);
    let bits = bits_of(&mut memory);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, section]);
    assert_eq!(gdi(&ctx, &mut memory, "DeleteObject", &[section]), 1);
    assert!(ctx.shared.borrow().heap.size_of(bits).is_some(), "selected: kept");
    // Deselected, they go (#1365).
    let brush = gdi(&ctx, &mut memory, "GetStockObject", &[0]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, brush]);
    assert!(ctx.shared.borrow().heap.size_of(bits).is_some(), "a brush does not deselect it");
    let other = gdi(&ctx, &mut memory, "CreateBitmap", &[1, 1, 1, 1, 0]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, other]);
    assert_eq!(ctx.shared.borrow().heap.size_of(bits), None, "deselected: freed");
}

/// A 100x100 top-down 32-bit section made in `dc` and selected there:
/// (section, bits). Its header is at 0x1000, its bits' address at 0x2000.
fn selected_section(ctx: &ApiContext, memory: &mut Reads, dc: u32) -> (u32, u32) {
    let header: Vec<u8> = [40u32, 100, (-100i32) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(0x1000, &header);
    let section = gdi(ctx, memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x2000, 0, 0]);
    assert_ne!(section, 0, "CreateDIBSection");
    let bits = memory.read_bytes(0x2000, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
    assert_ne!(gdi(ctx, memory, "SelectObject", &[dc, section]), 0);
    (section, bits)
}

/// The pixel at (x, y) of a 100-wide 32-bit top-down section, read
/// through its bits.
fn pixel_at(memory: &mut Reads, bits: u32, x: u32, y: u32) -> u32 {
    memory.read_bytes(bits + (y * 100 + x) * 4, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap()
}

#[test]
fn thousands_of_sections_made_drawn_on_and_deleted_leave_the_heap_as_it_was() {
    // A DIB section per line, per frame or per repaint: deleted before
    // or after it is deselected, each one's 40,000 bytes go back. 3,000
    // of them are 120 MB, the whole of a 32-bit process's heap: the
    // ones deleted while selected stayed, and after a few thousand
    // nothing was drawn any more (#1365).
    let ctx = ApiContext::default();
    let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let first = gdi(&ctx, &mut memory, "CreateBitmap", &[1, 1, 1, 1, 0]);
    let original = gdi(&ctx, &mut memory, "SelectObject", &[dc, first]);
    let before = ctx.shared.borrow().heap.blocks();
    for round in 0..3000u32 {
        let (section, bits) = selected_section(&ctx, &mut memory, dc);
        let (x, y) = (round % 100, round / 100 % 100);
        assert_eq!(gdi(&ctx, &mut memory, "SetPixel", &[dc, x, y, 0x0000_00FF]), 0x0000_00FF, "round {round}");
        assert_eq!(pixel_at(&mut memory, bits, x, y), 0x00FF_0000, "round {round}: drawn into the bits");
        if round % 2 == 0 {
            gdi(&ctx, &mut memory, "SelectObject", &[dc, first]);
            assert_eq!(gdi(&ctx, &mut memory, "DeleteObject", &[section]), 1);
        } else {
            assert_eq!(gdi(&ctx, &mut memory, "DeleteObject", &[section]), 1);
            gdi(&ctx, &mut memory, "SelectObject", &[dc, first]);
        }
        assert_eq!(ctx.shared.borrow().heap.blocks(), before, "round {round}: the heap as it was");
    }
    gdi(&ctx, &mut memory, "SelectObject", &[dc, original]);
    assert_eq!(gdi(&ctx, &mut memory, "DeleteDC", &[dc]), 1);
    assert!(ctx.shared.borrow().gdi.orphan_bits.is_empty());
}

#[test]
fn a_section_deleted_while_selected_is_freed_with_its_dc() {
    let ctx = ApiContext::default();
    let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
    let before = ctx.shared.borrow().heap.blocks();
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let (section, bits) = selected_section(&ctx, &mut memory, dc);
    assert_eq!(gdi(&ctx, &mut memory, "DeleteObject", &[section]), 1);
    // The program may still write to the bits it was given.
    assert!(ctx.shared.borrow().heap.size_of(bits).is_some(), "selected: kept");
    memory.write_bytes(bits, &[1, 2, 3, 4]);
    assert_eq!(pixel_at(&mut memory, bits, 0, 0), 0x0403_0201);
    assert_eq!(gdi(&ctx, &mut memory, "DeleteDC", &[dc]), 1);
    assert_eq!(ctx.shared.borrow().heap.size_of(bits), None, "the DC gone: freed");
    assert_eq!(ctx.shared.borrow().heap.blocks(), before);
}

#[test]
fn a_section_deleted_while_selected_is_freed_when_restore_dc_deselects_it() {
    let ctx = ApiContext::default();
    let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    assert_eq!(gdi(&ctx, &mut memory, "SaveDC", &[dc]), 1);
    let (section, bits) = selected_section(&ctx, &mut memory, dc);
    assert_eq!(gdi(&ctx, &mut memory, "DeleteObject", &[section]), 1);
    assert!(ctx.shared.borrow().heap.size_of(bits).is_some(), "selected: kept");
    assert_eq!(gdi(&ctx, &mut memory, "RestoreDC", &[dc, (-1i32) as u32]), 1);
    assert_eq!(ctx.shared.borrow().heap.size_of(bits), None, "the saved bitmap back: freed");
}

#[test]
fn a_freed_sections_bits_are_the_next_sections() {
    // OTW's heap gives the lowest free block that fits: a section of
    // the same size made after one is freed gets its bits.
    let ctx = ApiContext::default();
    let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let (section, bits) = selected_section(&ctx, &mut memory, dc);
    let plain = gdi(&ctx, &mut memory, "CreateBitmap", &[1, 1, 1, 1, 0]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, plain]);
    gdi(&ctx, &mut memory, "DeleteObject", &[section]);
    let (_, again) = selected_section(&ctx, &mut memory, dc);
    assert_eq!(again, bits);
    assert_eq!(pixel_at(&mut memory, again, 0, 0), 0, "a new section's bits are zero");
}

#[test]
fn a_section_deleted_twice_is_freed_once() {
    let ctx = ApiContext::default();
    let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let plain = gdi(&ctx, &mut memory, "CreateBitmap", &[1, 1, 1, 1, 0]);
    // Deleted twice while selected, then deselected.
    let (section, bits) = selected_section(&ctx, &mut memory, dc);
    assert_eq!(gdi(&ctx, &mut memory, "DeleteObject", &[section]), 1);
    assert_eq!(gdi(&ctx, &mut memory, "DeleteObject", &[section]), 0, "already deleted");
    gdi(&ctx, &mut memory, "SelectObject", &[dc, plain]);
    assert_eq!(ctx.shared.borrow().heap.size_of(bits), None);
    // The next section has the same bits; deleting the first again, or
    // selecting and deselecting, does not free them under it.
    let (next, again) = selected_section(&ctx, &mut memory, dc);
    assert_eq!(again, bits);
    assert_eq!(gdi(&ctx, &mut memory, "DeleteObject", &[section]), 0);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, plain]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, next]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, plain]);
    assert!(ctx.shared.borrow().heap.size_of(again).is_some(), "the next section's bits are its own");
    assert!(ctx.shared.borrow().gdi.orphan_bits.is_empty());
}

#[test]
fn a_blit_from_a_dib_section_reads_only_the_rows_it_copies() {
    // Qt flushes a few rows of its window-sized backing store (a DIB
    // section) at a time: VLC's BitBlts read and decoded the whole
    // 1080p section, and copied it, each time, 5 ms under the
    // process's lock (#176). A 16x8 32-bit bottom-up section, rows 2
    // and 3 copied to (1, 1) of a bitmap.
    let ctx = ApiContext::default();
    let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
    // BITMAPINFOHEADER at 0x1000: 16x8 (bottom-up), 32 bpp, BI_RGB.
    let header: Vec<u8> = [40u32, 16, 8].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(0x1000, &header);
    let source = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[source, 0x1000, 0, 0x2000, 0, 0]);
    assert_ne!(section, 0);
    gdi(&ctx, &mut memory, "SelectObject", &[source, section]);
    let bits = memory.read_bytes(0x2000, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
    // Each pixel says where it is (top-down row y, column x), with an
    // alpha byte that is not drawn.
    for y in 0..8u32 {
        let line = 7 - y;
        let row: Vec<u8> = (0..16u32).flat_map(|x| (0xAA00_0000 | y << 8 | x).to_le_bytes()).collect();
        memory.write_bytes(bits + line * 64, &row);
    }
    let target = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    // (Compatible with the section's DC: a colour bitmap.)
    let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[source, 8, 4]);
    gdi(&ctx, &mut memory, "SelectObject", &[target, bitmap]);
    gdi(&ctx, &mut memory, "PatBlt", &[target, 0, 0, 8, 4, 0x00FF_0062]);
    memory.1 = 0;
    assert_eq!(gdi(&ctx, &mut memory, "BitBlt", &[target, 1, 1, 5, 2, source, 3, 2, 0x00CC_0020]), 1);
    assert!(memory.1 <= 2 * 64, "read {} bytes of the section for two rows", memory.1);
    let pixel = |memory: &mut Reads, x: u32, y: u32| gdi(&ctx, memory, "GetPixel", &[target, x, y]);
    // (GetPixel gives COLORREF: 0x00BBGGRR.)
    assert_eq!(pixel(&mut memory, 1, 1), 0x0003_0200, "source (3, 2)");
    assert_eq!(pixel(&mut memory, 5, 2), 0x0007_0300, "source (7, 3)");
    assert_eq!(pixel(&mut memory, 0, 1), 0xFF_FFFF, "left of the copy");
    assert_eq!(pixel(&mut memory, 6, 1), 0xFF_FFFF, "right of it");
    assert_eq!(pixel(&mut memory, 1, 3), 0xFF_FFFF, "below it");
    // The section itself is still whole for what reads all of it.
    let whole = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let copy = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[source, 16, 8]);
    gdi(&ctx, &mut memory, "SelectObject", &[whole, copy]);
    gdi(&ctx, &mut memory, "BitBlt", &[whole, 0, 0, 16, 8, source, 0, 0, 0x00CC_0020]);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[whole, 15, 7]), 0x000F_0700);
}

#[test]
fn get_pixel_of_a_dib_section_reads_its_row_and_writes_nothing() {
    // #937: GetPixel read and decoded the whole section, then encoded
    // it and wrote it back, for each pixel. It reads the pixel's row
    // of the program's bits now (what the program wrote there last),
    // and leaves the bits as they are. A 16x8 32-bit bottom-up
    // section whose pixels say where they are, with an alpha byte.
    let ctx = ApiContext::default();
    let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
    let header: Vec<u8> = [40u32, 16, 8].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(0x1000, &header);
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x2000, 0, 0]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, section]);
    let bits = memory.read_bytes(0x2000, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
    for y in 0..8u32 {
        let row: Vec<u8> = (0..16u32).flat_map(|x| (0xAA00_0000 | y << 8 | x).to_le_bytes()).collect();
        memory.write_bytes(bits + (7 - y) * 64, &row);
    }
    let before = memory.read_bytes(bits, 16 * 8 * 4).unwrap();
    memory.1 = 0;
    // (GetPixel gives COLORREF: 0x00BBGGRR.)
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 3, 2]), 0x0003_0200);
    assert!(memory.1 <= 64, "read {} bytes of the section for a pixel", memory.1);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 15, 7]), 0x000F_0700);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 16, 7]), u32::MAX, "outside");
    assert_eq!(memory.read_bytes(bits, 16 * 8 * 4).unwrap(), before, "the bits as they were, alpha too");
    // What the program writes into its bits is what the next one reads.
    memory.write_bytes(bits + 5 * 64 + 4 * 4, &0x0012_3456u32.to_le_bytes());
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 4, 2]), 0x0056_3412);
    // And a drawing call still finds the whole section as the program
    // left it (only GetPixel's row was read into its surface).
    let copy = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[dc, 16, 8]);
    gdi(&ctx, &mut memory, "SelectObject", &[copy, bitmap]);
    memory.write_bytes(bits, &0x0065_4321u32.to_le_bytes());
    gdi(&ctx, &mut memory, "BitBlt", &[copy, 0, 0, 16, 8, dc, 0, 0, 0x00CC_0020]);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[copy, 0, 7]), 0x0021_4365, "bottom row, written last");
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[copy, 4, 2]), 0x0056_3412);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[copy, 9, 6]), 0x0009_0600);
}

#[test]
fn the_tests_pixels_are_what_get_pixel_gives() {
    // `pixels` (#937) reads a DC's picture at once: what GetPixel gives
    // at each pixel, a mirrored DC's and one with a clip region too.
    let ctx = ApiContext::default();
    let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let header: Vec<u8> = [40u32, 12, 6].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(0x1000, &header);
    let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x2000, 0, 0]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, section]);
    let bits = memory.read_bytes(0x2000, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
    let picture: Vec<u8> = (0..72u32).flat_map(|i| (i * 0x0003_0507).to_le_bytes()).collect();
    memory.write_bytes(bits, &picture);
    let each = |memory: &mut Reads| (0..8).flat_map(|y| (0..14).map(move |x| (x, y))).map(|(x, y)| gdi(&ctx, memory, "GetPixel", &[dc, x, y])).collect::<Vec<u32>>();
    let plain = each(&mut memory);
    assert_eq!(pixels(&ctx, &mut memory, dc, 14, 8), plain);
    assert!(plain.contains(&u32::MAX) && plain.iter().any(|&p| p != u32::MAX));
    gdi(&ctx, &mut memory, "SetLayout", &[dc, 1]);
    let mirrored = each(&mut memory);
    assert_ne!(mirrored, plain);
    assert_eq!(pixels(&ctx, &mut memory, dc, 14, 8), mirrored);
    gdi(&ctx, &mut memory, "SetLayout", &[dc, 0]);
    gdi(&ctx, &mut memory, "IntersectClipRect", &[dc, 2, 1, 7, 4]);
    let clipped = each(&mut memory);
    assert_ne!(clipped, plain);
    assert_eq!(pixels(&ctx, &mut memory, dc, 14, 8), clipped);
}

/// Memory that can be read without the process's lock (as the
/// bare-metal kernel's: `read_bytes_unlocked`), or not (`unlocked`
/// false): notes, for each big read, whether it was made so and
/// whether the process's lock was held.
struct Unlocked {
    memory: crate::win32::nt6::testing::Sparse,
    unlocked: bool,
    big_reads: Vec<(&'static str, bool)>,
}

impl GuestMemory for Unlocked {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        if len >= 4096 {
            self.big_reads.push(("locked", crate::kernel::lock::holding()));
        }
        self.memory.read_bytes(va, len)
    }
    fn read_bytes_unlocked(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        if !self.unlocked {
            return None;
        }
        self.big_reads.push(("unlocked", crate::kernel::lock::holding()));
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
}

/// A 256x80 32-bit bottom-up DIB section whose pixels say where they
/// are (row << 12 | column, with an alpha byte), blitted (rows 4..68,
/// all of each) to a bitmap of a DC of its own as Qt flushes its
/// backing store, with the process's lock held: each big read of the
/// program's memory, whether the lock was given up, and the bitmap's
/// pixels.
fn blit_big_section(unlocked: bool) -> (Vec<(&'static str, bool)>, Vec<bool>, Vec<u32>) {
    let ctx = ApiContext::default();
    let mut memory = Unlocked { memory: crate::win32::nt6::testing::Sparse::new(8), unlocked, big_reads: Vec::new() };
    let call = |memory: &mut Unlocked, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
    };
    let (w, h) = (256u32, 80u32);
    let header: Vec<u8> = [40u32, w, h].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(0x1000, &header);
    let source = call(&mut memory, "CreateCompatibleDC", &[0]);
    let section = call(&mut memory, "CreateDIBSection", &[source, 0x1000, 0, 0x2000, 0, 0]);
    call(&mut memory, "SelectObject", &[source, section]);
    let bits = memory.read_bytes(0x2000, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
    for y in 0..h {
        let row: Vec<u8> = (0..w).flat_map(|x| (0xAA00_0000 | y << 12 | x).to_le_bytes()).collect();
        memory.write_bytes(bits + (h - 1 - y) * w * 4, &row);
    }
    let target = call(&mut memory, "CreateCompatibleDC", &[0]);
    let bitmap = call(&mut memory, "CreateCompatibleBitmap", &[source, w, 64]);
    call(&mut memory, "SelectObject", &[target, bitmap]);
    memory.big_reads.clear();
    crate::win32::slow::take_released();
    let (_lock, _hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "BitBlt");
    assert_eq!(call(&mut memory, "BitBlt", &[target, 0, 0, w, 64, source, 0, 4, 0x00CC_0020]), 1);
    let released = crate::win32::slow::take_released();
    let pixels = ctx.shared.borrow().gdi.bitmap_surface(bitmap).unwrap().pixels.clone();
    (memory.big_reads, released, pixels)
}

#[test]
fn a_blit_reads_and_decodes_its_source_rows_without_the_process_lock() {
    // Qt's BitBlt of its 1080p backing store held vlc.exe's lock 1.4
    // ms a call, reading and decoding the rows (#212): now they are
    // read through `read_bytes_unlocked` with the lock given up, and
    // only put in place with it.
    let (reads, released, pixels) = blit_big_section(true);
    assert_eq!(reads, [("unlocked", false)], "one read of the rows, without the lock");
    assert_eq!(released, [true], "the lock given up once");
    for (y, x) in [(0u32, 0u32), (0, 255), (31, 100), (63, 0), (63, 255)] {
        // (The compatible bitmap is the display's 32 bits: it keeps
        // the alpha, #268.)
        assert_eq!(pixels[(y * 256 + x) as usize], 0xAA00_0000 | (y + 4) << 12 | x, "({x}, {y}): source row {}", y + 4);
    }
}

#[test]
fn source_rows_that_cannot_be_read_without_the_lock_are_read_with_it() {
    // The hosted runner (no `read_bytes_unlocked`): the same picture,
    // read with the lock.
    let (reads, _, pixels) = blit_big_section(false);
    assert_eq!(reads, [("locked", true)]);
    assert_eq!(pixels, blit_big_section(true).2);
}

#[test]
fn decoded_rows_are_not_put_into_a_section_that_changed_meanwhile() {
    // Another thread may delete or replace the section while the rows
    // are decoded without the lock: then they are read again with it.
    let mut shared = SharedState::default();
    let section = DibSection { bits: 0x5000, width: 4, height: 2, bpp: 32, colors: Vec::new(), masks: None };
    let handle = shared.gdi.insert(GdiObject::Bitmap(Bitmap { surface: Surface::new(4, 2, 32), dib: Some(section) }));
    let rows = DecodedRows { handle, bits: 0x5000, top: 1, bottom: 2, pixels: vec![7; 4] };
    assert!(put_decoded_rows(&mut shared, &rows));
    assert_eq!(shared.gdi.bitmap_surface(handle).unwrap().pixels, [0, 0, 0, 0, 7, 7, 7, 7]);
    assert!(!put_decoded_rows(&mut shared, &DecodedRows { bits: 0x6000, ..rows }), "other bits");
    let rows = DecodedRows { handle, bits: 0x5000, top: 0, bottom: 2, pixels: vec![9; 4] };
    assert!(!put_decoded_rows(&mut shared, &rows), "rows of another size");
    shared.gdi.objects.remove(&handle);
    assert!(!put_decoded_rows(&mut shared, &DecodedRows { handle, bits: 0x5000, top: 0, bottom: 1, pixels: vec![1; 4] }), "gone");
}

#[test]
fn plain_rows_decode_as_pixel_by_pixel_would() {
    // 24- and 32-bit rows go straight into the surface's rows (#212):
    // bottom-up and top-down, the alpha byte dropped, a surface
    // narrower than the rows cut, rows below it skipped.
    for bpp in [24u16, 32] {
        for height in [3i32, -3] {
            let info = DibInfo { width: 5, height, bpp, compression: 0, size_image: 0, header_size: 40, colors: Vec::new(), color_count: 0, masks: None, table_va: 0 };
            let stride = info.stride();
            let bits: Vec<u8> = (0..stride * 3).map(|i| (i * 7 + 1) as u8).collect();
            let mut fast = Surface::new(4, 2, 32);
            decode_dib(&info, &bits, &mut fast, 0, 3);
            let mut want = Surface::new(4, 2, 32);
            for line in 0..3usize {
                let y = if height > 0 { 2 - line } else { line } as i32;
                for x in 0..5usize {
                    let p = &bits[line * stride + x * (bpp as usize / 8)..];
                    want.put(x as i32, y, u32::from_le_bytes([p[0], p[1], p[2], 0]));
                }
            }
            assert_eq!(fast.pixels, want.pixels, "{bpp} bpp, height {height}");
        }
    }
}

#[test]
fn dib_round_trip_24bpp() {
    let info = DibInfo {
        width: 3,
        height: 2,
        bpp: 24,
        compression: 0,
        size_image: 0,
        header_size: 40,
        colors: Vec::new(),
        color_count: 0,
        masks: None,
        table_va: 0,
    };
    let mut surface = Surface::new(3, 2, 24);
    surface.put(0, 0, 0x112233);
    surface.put(2, 1, 0xABCDEF);
    let bits = encode_dib(&info, &surface, 0, 2);
    assert_eq!(bits.len(), 24);
    let mut decoded = Surface::new(3, 2, 24);
    decode_dib(&info, &bits, &mut decoded, 0, 2);
    assert_eq!(decoded.get(0, 0), Some(0x112233));
    assert_eq!(decoded.get(2, 1), Some(0xABCDEF));
}

/// A 2x2 24-bit .bmp file, bottom-up: red, green / blue, white.
fn bmp_2x2() -> Vec<u8> {
    let mut file = b"BM".to_vec();
    file.extend((14u32 + 40 + 16).to_le_bytes());
    file.extend([0; 4]);
    file.extend(54u32.to_le_bytes());
    for value in [40u32, 2, 2] {
        file.extend(value.to_le_bytes());
    }
    file.extend(1u16.to_le_bytes());
    file.extend(24u16.to_le_bytes());
    file.extend([0; 24]);
    // Bottom row (blue, white), then the top row (red, green); BGR,
    // rows padded to 4 bytes.
    file.extend([0xFF, 0, 0, 0xFF, 0xFF, 0xFF, 0, 0]);
    file.extend([0, 0, 0xFF, 0, 0xFF, 0, 0, 0]);
    file
}

#[test]
fn bitmap_files_are_read() {
    let surface = surface_from_bmp_file(&bmp_2x2()).unwrap();
    assert_eq!((surface.width, surface.height), (2, 2));
    assert_eq!(surface.get(0, 0), Some(0xFF0000));
    assert_eq!(surface.get(1, 0), Some(0x00FF00));
    assert_eq!(surface.get(0, 1), Some(0x0000FF));
    assert_eq!(surface.get(1, 1), Some(0xFFFFFF));
    assert!(surface_from_bmp_file(b"GIF89a").is_none());
    assert!(surface_from_bmp_file(&bmp_2x2()[..20]).is_none());
}

#[test]
fn bitmaps_scale_to_the_size_asked_for() {
    let surface = surface_from_bmp_file(&bmp_2x2()).unwrap();
    let big = scaled_surface(&surface, 4, 6);
    assert_eq!((big.width, big.height), (4, 6));
    assert_eq!(big.get(1, 2), Some(0xFF0000));
    assert_eq!(big.get(3, 0), Some(0x00FF00));
    assert_eq!(big.get(3, 5), Some(0xFFFFFF));
    // #350: LoadImage's cx and cy are the program's; 64 Ki a side is
    // no surface (the caller fails it), not 16 Gi pixels.
    assert_eq!(scaled_surface(&surface, 0x1_0000, 0x1_0000).width, 2);
    // An RLE bitmap's biSizeImage of 4 GiB in a file of a few bytes
    // pads no further than a surface's pixels.
    let mut rle = bmp_2x2();
    rle[30..34].copy_from_slice(&1u32.to_le_bytes()); // BI_RLE8
    rle[28..30].copy_from_slice(&8u16.to_le_bytes());
    rle[34..38].copy_from_slice(&u32::MAX.to_le_bytes());
    let _ = surface_from_bmp_file(&rle);
}

/// A BITMAPINFOHEADER (`size` bytes, the rest of a V4/V5 header 0) of
/// a `w` by `h` (top-down) DIB with `bpp` bits and `masks`
/// (BI_BITFIELDS, at offset 40 whatever the header's size).
#[test]
fn a_24_bit_section_takes_no_room_for_the_colours_its_header_leaves_as_it_was() {
    // Windows 95 Paint's picture: a 24-bit BITMAPINFOHEADER whose
    // biClrUsed it never set (0x7FB77A72 on OTW). Room for that many
    // colours was 8,570,923,464 bytes, and the bare-metal kernel
    // stopped when its heap could not give them (#336). Windows makes
    // the section; only a table of up to 256 colours is read.
    let (ctx, mut memory) = setup();
    let mut header = bitfields_header(40, 4, 2, 24, None);
    header[32..36].copy_from_slice(&0x7FB7_7A72u32.to_le_bytes());
    memory.write_bytes(0x1000, &header);
    let info = read_dib_info(&mut memory, 0x1000, 0, &default_palette()).expect("a valid header");
    assert!(info.colors.is_empty());
    assert_eq!(info.colors.capacity(), 0, "no room asked for the colours above 8 bits a pixel");
    let (dc, _, bits) = bitfields_section(&ctx, &mut memory, &header, 0x1000);
    assert_ne!(bits, 0);
    gdi(&ctx, &mut memory, "SetPixelV", &[dc, 1, 0, 0x00_33_22_11]);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 1, 0]), 0x00_33_22_11);
    // (Top-down: the first row's second pixel, as blue, green, red.)
    assert_eq!(memory.read_bytes(bits + 3, 3).unwrap(), [0x33, 0x22, 0x11]);
    // An 8-bit header's biClrUsed past 256 means the whole table.
    let mut header = bitfields_header(40, 4, 2, 8, None);
    header[32..36].copy_from_slice(&0x7FB7_7A72u32.to_le_bytes());
    memory.write_bytes(0x3000, &header);
    let info = read_dib_info(&mut memory, 0x3000, 0, &default_palette()).expect("a valid header");
    assert_eq!((info.color_count, info.colors.len()), (256, 256));
}

#[test]
fn a_palette_is_never_resized_past_a_words_entries() {
    // #350: ResizePalette(4 Gi) made 16 GiB of entries.
    let (ctx, mut memory) = setup();
    let log: Vec<u8> = [0x300u16, 1].iter().flat_map(|v| v.to_le_bytes()).chain([1u8, 2, 3, 0]).collect();
    memory.write_bytes(0x1000, &log);
    let palette = gdi(&ctx, &mut memory, "CreatePalette", &[0x1000]);
    assert_ne!(palette, 0);
    assert_eq!(gdi(&ctx, &mut memory, "ResizePalette", &[palette, u32::MAX]), 0);
    assert_eq!(gdi(&ctx, &mut memory, "ResizePalette", &[palette, 0x1_0000]), 0);
    assert_eq!(gdi(&ctx, &mut memory, "ResizePalette", &[palette, 16]), 1);
    assert_eq!(gdi(&ctx, &mut memory, "GetPaletteEntries", &[palette, 0, 0, 0]), 16);
}

#[test]
fn a_bitmap_too_large_to_make_is_null_and_not_the_kernels_heap() {
    // CreateBitmap / CreateCompatibleBitmap with sizes a program got
    // wrong (#348): 65535 by 65535 is 16 GiB of pixels. Windows
    // returns NULL with ERROR_NOT_ENOUGH_MEMORY; so does OTW, without
    // asking its heap.
    let (ctx, mut memory) = setup();
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    assert_eq!(gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[dc, 0xFFFF, 0xFFFF]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 8);
    ctx.shared.borrow_mut().last_error = 0;
    for bpp in [1, 24, 32] {
        assert_eq!(gdi(&ctx, &mut memory, "CreateBitmap", &[0x7FFF_FFFF, 0x7FFF_FFFF, 1, bpp, 0]), 0, "{bpp} bits");
        assert_eq!(ctx.shared.borrow().last_error, 8);
    }
    // One that fits is made.
    assert_ne!(gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[dc, 640, 480]), 0);
    assert_ne!(gdi(&ctx, &mut memory, "CreateBitmap", &[16, 16, 1, 32, 0]), 0);
    // GetDIBits with a header whose numbers no bitmap has: 0, with no
    // buffer of 8 GiB made for the lines (a width of 2^31 at 32 bits)
    // nor for a depth of 65535 bits.
    let bitmap = gdi(&ctx, &mut memory, "CreateBitmap", &[16, 16, 1, 32, 0]);
    for (width, bpp) in [(0x7FFF_FFFFu32, 32u16), (16, 0xFFFF)] {
        let header: Vec<u8> = [40u32, width, 1].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, bpp].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        memory.write_bytes(0x1000, &header);
        assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, bitmap, 0, 1, 0x8000, 0x1000, 0]), 0, "{width:#x} {bpp}");
    }
    // As it should be: the lines there are.
    let header: Vec<u8> = [40u32, 16, 16].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(0x1000, &header);
    assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, bitmap, 0, 0x7FFF_FFFF, 0x8000, 0x1000, 0]), 16);
    // A surface asked for anyway (a place that cannot fail) is empty,
    // and a resize past the limit keeps the size it had.
    let mut surface = crate::win32::gfx::Surface::new(1 << 20, 1 << 20, 24);
    assert_eq!((surface.width, surface.height, surface.pixels.len()), (0, 0, 0));
    surface.resize(4, 4, 0);
    surface.resize(1 << 20, 1 << 20, 0);
    assert_eq!((surface.width, surface.height), (4, 4));
}
