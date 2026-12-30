//! A blit onto a DIB section reads and writes back the part it draws on
//! (#2986), and leaves the same picture as one that takes all of the
//! section. Counted in bytes of the program's memory.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const SRCCOPY: u32 = 0x00CC_0020;
const SRCINVERT: u32 = 0x0066_0046;
const PATCOPY: u32 = 0x00F0_0021;

/// Memory that counts the bytes read and written.
struct Moved {
    memory: crate::win32::nt6::testing::Sparse,
    read: usize,
    written: usize,
}

impl GuestMemory for Moved {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.read += len;
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.written += bytes.len();
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.written += 4;
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
}

struct Bench {
    ctx: ApiContext,
    memory: Moved,
}

/// A section selected into a DC of its own.
struct Section {
    dc: u32,
    bits: u32,
    stride: usize,
    bytes: usize,
}

impl Bench {
    fn new() -> Self {
        Bench { ctx: ApiContext::default(), memory: Moved { memory: crate::win32::nt6::testing::Sparse::new(8), read: 0, written: 0 } }
    }

    fn gdi(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(&self.ctx, &mut self.memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    /// A `bpp`-bit section (a paletted one in evenly spaced greys), its
    /// bits, padding too, from `seed`.
    fn section(&mut self, (w, h): (i32, i32), bpp: u16, seed: u32) -> Section {
        let colours = if bpp <= 8 { 1u32 << bpp } else { 0 };
        let mut header: Vec<u8> = [40u32, w as u32, h as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, bpp].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        header.extend((0..colours).flat_map(|i| (i * 255 / (colours - 1) * 0x01_0101).to_le_bytes()));
        self.memory.write_bytes(0x1000, &header);
        let dc = self.gdi("CreateCompatibleDC", &[0]);
        let section = self.gdi("CreateDIBSection", &[dc, 0x1000, 0, 0x2000, 0, 0]);
        assert_ne!(section, 0);
        self.gdi("SelectObject", &[dc, section]);
        let bits = u32::from_le_bytes(self.memory.read_bytes(0x2000, 4).unwrap().try_into().unwrap());
        let stride = (w as usize * bpp as usize).div_ceil(32) * 4;
        let bytes = stride * h.unsigned_abs() as usize;
        let data: Vec<u8> = (0..bytes as u32).map(|i| ((i ^ seed).wrapping_mul(0x9E37_79B1) >> 23) as u8).collect();
        self.memory.write_bytes(bits, &data);
        Section { dc, bits, stride, bytes }
    }

    fn bits(&mut self, section: &Section) -> Vec<u8> {
        self.memory.read_bytes(section.bits, section.bytes).unwrap()
    }

    /// A colour bitmap's DC with `section`'s picture, and the bitmap.
    fn copy_of(&mut self, section: &Section, (w, h): (i32, i32)) -> (u32, u32) {
        let window = self.ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Screen);
        let dc = self.gdi("CreateCompatibleDC", &[0]);
        let bitmap = self.gdi("CreateCompatibleBitmap", &[window, w as u32, h as u32]);
        self.gdi("SelectObject", &[dc, bitmap]);
        self.gdi("BitBlt", &[dc, 0, 0, w as u32, h as u32, section.dc, 0, 0, SRCCOPY]);
        (dc, bitmap)
    }

    fn pixels(&self, bitmap: u32) -> Vec<u32> {
        self.ctx.shared.borrow().gdi.bitmap_surface(bitmap).unwrap().pixels.iter().map(|p| p & 0xFF_FFFF).collect()
    }
}

#[test]
fn a_tile_into_a_window_sized_section_moves_the_tile() {
    // What Dev-C++'s style does 2,300 times for a window's background.
    let mut b = Bench::new();
    let window = b.section((1936, 1096), 24, 1);
    let style = b.section((520, 720), 24, 2);
    (b.memory.read, b.memory.written) = (0, 0);
    assert_eq!(b.gdi("BitBlt", &[window.dc, 551, 7, 32, 29, style.dc, 346, 165, SRCCOPY]), 1);
    let source = 29 * style.stride;
    // (Its columns widened to a multiple of eight: 40 of 3 bytes.)
    assert_eq!((b.memory.read, b.memory.written), (source + 29 * 120, 29 * 120), "of {} bytes", window.bytes);
    // A blit wholly outside the clip moves nothing of the section.
    b.gdi("IntersectClipRect", &[window.dc, 0, 0, 10, 10]);
    (b.memory.read, b.memory.written) = (0, 0);
    b.gdi("BitBlt", &[window.dc, 551, 7, 32, 29, style.dc, 346, 165, SRCCOPY]);
    assert_eq!((b.memory.read, b.memory.written), (source, 0));
}

/// The blits compared, onto a DC 101 x 40 from one as large.
fn blits(b: &mut Bench, to: u32, from: u32, brush: u32) {
    let n = |v: i32| v as u32;
    b.gdi("SelectObject", &[to, brush]);
    b.gdi("BitBlt", &[to, 13, 5, 9, 7, from, 3, 2, SRCCOPY]);
    b.gdi("BitBlt", &[to, 30, 6, 17, 9, from, 50, 20, SRCINVERT]);
    b.gdi("BitBlt", &[to, 61, 3, 5, 11, 0, 0, 0, PATCOPY]);
    // Past the edges, right and bottom, left and top.
    b.gdi("BitBlt", &[to, 95, 33, 20, 20, from, 40, 0, SRCCOPY]);
    b.gdi("BitBlt", &[to, n(-4), n(-3), 9, 8, from, 60, 9, SRCCOPY]);
    // Stretched, and turned round.
    b.gdi("StretchBlt", &[to, 45, 20, 21, 13, from, 7, 9, 10, 5, SRCCOPY]);
    b.gdi("StretchBlt", &[to, 44, 38, n(-17), n(-12), from, 7, 9, 8, 6, SRCCOPY]);
    b.gdi("GdiTransparentBlt", &[to, 70, 18, 14, 9, from, 20, 20, 14, 9, 0]);
    // On a mirrored DC, and inside a clip region.
    b.gdi("SetLayout", &[to, 1]);
    b.gdi("BitBlt", &[to, 10, 12, 11, 6, from, 33, 12, SRCCOPY]);
    b.gdi("SetLayout", &[to, 0]);
    b.gdi("IntersectClipRect", &[to, 3, 25, 12, 31]);
    b.gdi("BitBlt", &[to, 1, 22, 30, 15, from, 1, 1, SRCCOPY]);
    b.gdi("SelectClipRgn", &[to, 0]);
    // The section onto itself, over its own pixels.
    b.gdi("BitBlt", &[to, 6, 14, 12, 6, to, 9, 12, SRCCOPY]);
}

#[test]
fn a_section_gets_the_picture_a_bitmap_gets() {
    for bpp in [1, 4, 8, 24, 32] {
        for height in [40, -40] {
            let size = (101, height);
            let mut b = Bench::new();
            let to = b.section(size, bpp, 3);
            let from = b.section(size, bpp, 4);
            let (reference, expected) = b.copy_of(&to, (101, 40));
            let white = b.gdi("GetStockObject", &[0]);
            blits(&mut b, to.dc, from.dc, white);
            blits(&mut b, reference, from.dc, white);
            let (_, shown) = b.copy_of(&to, (101, 40));
            assert!(b.pixels(shown) == b.pixels(expected), "{bpp} bits, height {height}");
        }
    }
}

#[test]
fn a_caret_of_a_section_shows_the_bits_the_program_wrote_around_a_blit() {
    // (The blit brings in its own part only: what takes the picture of a
    // section outside GDI reads the program's bits itself.)
    let mut b = Bench::new();
    let look = b.section((32, 32), 32, 5);
    let small = b.section((32, 32), 32, 6);
    b.gdi("BitBlt", &[look.dc, 8, 8, 8, 8, small.dc, 0, 0, SRCCOPY]);
    let expected: Vec<u32> = b.bits(&look).chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0])).collect::<Vec<_>>().chunks_exact(32).rev().flatten().copied().collect();
    let bitmap = b.gdi("GetCurrentObject", &[look.dc, 7]);
    let user32 = ImportName::ByName("CreateCaret".into());
    crate::win32::dispatch_with_memory(&b.ctx, &mut b.memory, "USER32.dll", &user32, &[0x999, bitmap, 0, 0], 0).unwrap();
    let crate::win32::caret::Look::Bitmap { pixels, .. } = b.ctx.shared.borrow().gui.caret_look.clone() else { panic!("no bitmap's look") };
    assert!(*pixels == expected);
}

#[test]
fn the_bits_around_a_blit_stay_as_they_were() {
    for (bpp, first, bytes) in [(1u16, 1, 2), (4, 4, 8), (8, 8, 16), (24, 24, 48), (32, 32, 64)] {
        let mut b = Bench::new();
        let to = b.section((101, 40), bpp, 3);
        let from = b.section((101, 40), bpp, 4);
        let before = b.bits(&to);
        // Columns 10 to 21 of rows 5 to 11, bottom-up lines 28 to 34; in
        // whole bytes of columns 8 to 24.
        b.gdi("BitBlt", &[to.dc, 10, 5, 11, 7, from.dc, 0, 0, SRCCOPY]);
        let after = b.bits(&to);
        assert!(before != after);
        for (i, (old, new)) in before.iter().zip(&after).enumerate() {
            let (line, column) = (i / to.stride, i % to.stride);
            if !(28..35).contains(&line) || !(first..first + bytes).contains(&column) {
                assert_eq!(old, new, "{bpp} bits, line {line}, byte {column}");
            }
        }
    }
}
