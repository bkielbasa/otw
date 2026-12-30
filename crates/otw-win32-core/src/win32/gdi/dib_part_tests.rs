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

/// Memory that counts the bytes read and written, and of them those of
/// one range (a section's bits).
pub(super) struct Moved {
    memory: crate::win32::nt6::testing::Sparse,
    read: usize,
    written: usize,
    of: std::ops::Range<u32>,
    read_of: usize,
    written_of: usize,
}

impl GuestMemory for Moved {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.read += len;
        self.read_of += if self.of.contains(&va) { len } else { 0 };
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.written += bytes.len();
        self.written_of += if self.of.contains(&va) { bytes.len() } else { 0 };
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

pub(super) struct Bench {
    pub(super) ctx: ApiContext,
    pub(super) memory: Moved,
}

/// A section selected into a DC of its own.
pub(super) struct Section {
    pub(super) dc: u32,
    pub(super) bits: u32,
    stride: usize,
    bytes: usize,
}

impl Bench {
    pub(super) fn new() -> Self {
        let memory = crate::win32::nt6::testing::Sparse::new(8);
        Bench { ctx: ApiContext::default(), memory: Moved { memory, read: 0, written: 0, of: 0..0, read_of: 0, written_of: 0 } }
    }

    pub(super) fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        if name == "DrawIconEx" {
            // (The call is in another crate.)
            self.icon(args[0], [args[1], args[2], args[4], args[5]].map(|v| v as i32), args[3] != 0);
            return 1;
        }
        crate::win32::dispatch_with_memory(&self.ctx, &mut self.memory, dll, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    /// A round icon of 16 x 16 pixels at (`x`, `y`), `w` by `h`, by its
    /// `planes` or as an image.
    fn icon(&mut self, dc: u32, [x, y, w, h]: [i32; 4], planes: bool) {
        use crate::win32::{icon, user::icon_planes};
        let pixels = (0..256).map(|i| ((i % 16 - 8) * (i % 16 - 8) + (i / 16 - 8) * (i / 16 - 8) < 50).then_some(0x20_80C0 + i as u32)).collect();
        let image = icon::IconImage { width: 16, height: 16, pixels };
        if planes {
            let planes = icon_planes::IconPlanes::of_image(&image);
            icon_planes::draw_icon_planes(&self.ctx, &mut self.memory, dc, x, y, &planes, (w, h), 3);
        } else {
            icon::draw_image_at(&self.ctx, &mut self.memory, dc, x, y, &image, Some((w, h)), false, 255);
        }
    }

    pub(super) fn gdi(&mut self, name: &str, args: &[u32]) -> u32 {
        self.call("GDI32.dll", name, args)
    }

    /// The bytes of `section`'s bits a call reads and writes.
    fn moved(&mut self, section: &Section, dll: &str, name: &str, args: &[u32]) -> (usize, usize) {
        self.memory.of = section.bits..section.bits + section.bytes as u32;
        (self.memory.read_of, self.memory.written_of) = (0, 0);
        self.call(dll, name, args);
        (self.memory.read_of, self.memory.written_of)
    }

    pub(super) fn put(&mut self, at: u32, values: &[i32]) -> u32 {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.memory.write_bytes(at, &bytes);
        at
    }

    /// A `bpp`-bit section (a paletted one in evenly spaced greys), its
    /// bits, padding too, from `seed`.
    pub(super) fn section(&mut self, (w, h): (i32, i32), bpp: u16, seed: u32) -> Section {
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

    pub(super) fn bits(&mut self, section: &Section) -> Vec<u8> {
        self.memory.read_bytes(section.bits, section.bytes).unwrap()
    }

    /// A colour bitmap's DC with `section`'s picture, and the bitmap.
    pub(super) fn copy_of(&mut self, section: &Section, (w, h): (i32, i32)) -> (u32, u32) {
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
    assert_eq!((b.memory.read, b.memory.written), (source + 29 * 96, 29 * 96), "of {} bytes", window.bytes);
    // A blit wholly outside the clip moves nothing of the section.
    b.gdi("IntersectClipRect", &[window.dc, 0, 0, 10, 10]);
    (b.memory.read, b.memory.written) = (0, 0);
    b.gdi("BitBlt", &[window.dc, 551, 7, 32, 29, style.dc, 346, 165, SRCCOPY]);
    assert_eq!((b.memory.read, b.memory.written), (source, 0));
}

const FULL: (i32, i32) = (1920, 1080);

/// The calls counted, each drawing near (100, 200) of a DC: the DLL, the
/// name, the arguments, and the pixels it may read and write at most.
fn calls(b: &mut Bench, dc: u32) -> Vec<(&'static str, &'static str, Vec<u32>, usize)> {
    let (gdi, user) = ("GDI32.dll", "USER32.dll");
    let source = b.section((64, 64), 32, 9).dc;
    let rect = b.put(0x3000, &[100, 200, 180, 220]);
    let points = b.put(0x3100, &[100, 200, 150, 230, 120, 260]);
    let rgn = b.gdi("CreateRectRgn", &[100, 200, 150, 240]);
    let (brush, white) = (b.gdi("CreateSolidBrush", &[0x20_4060]), b.gdi("GetStockObject", &[0]));
    let text = 0x3200;
    b.memory.write_bytes(text, b"Hello\0");
    let info = b.put(0x3300, &[40, 1920, 1080, 0x20_0001, 0, 0, 0, 0, 0, 0]);
    let small = b.put(0x3400, &[40, 20, 10, 0x20_0001, 0, 0, 0, 0, 0, 0]);
    let section = b.gdi("GetCurrentObject", &[dc, 7]);
    let data = 0x40_0000;
    b.memory.write_bytes(data, &vec![0x5A; 1920 * 4 * 3]);
    // TRIVERTEXes of a 60 x 20 gradient.
    let corner = |x: i32, y: i32| [x, y, 0x4000_8000, 0x0000_1000];
    let vertices = b.put(0x3500, &[corner(100, 200), corner(160, 220)].concat());
    let mesh = b.put(0x3600, &[0, 1]);
    vec![
        (user, "FillRect", vec![dc, rect, brush], 80 * 20),
        (user, "FrameRect", vec![dc, rect, white], 82 * 22),
        (user, "InvertRect", vec![dc, rect], 82 * 22),
        (user, "DrawFocusRect", vec![dc, rect], 82 * 22),
        (user, "DrawEdge", vec![dc, rect, 5, 15], 84 * 24),
        (user, "DrawIconEx", vec![dc, 100, 200, 0, 32, 32, 0, 0, 3], 38 * 38),
        (user, "DrawIconEx", vec![dc, 300, 200, 1, 32, 32, 0, 0, 3], 38 * 38),
        (gdi, "PatBlt", vec![dc, 100, 200, 60, 30, PATCOPY], 60 * 30),
        (gdi, "PatBlt", vec![dc, 100, 200, 60, 30, 0x005A_0049], 60 * 30),
        (gdi, "SetPixel", vec![dc, 100, 200, 0x12_3456], 1),
        (gdi, "MoveToEx", vec![dc, 100, 200, 0], 0),
        (gdi, "LineTo", vec![dc, 160, 210], 68 * 18),
        (gdi, "Polygon", vec![dc, points, 3], 58 * 68),
        (gdi, "Rectangle", vec![dc, 100, 200, 150, 240], 58 * 48),
        (gdi, "Ellipse", vec![dc, 100, 200, 150, 240], 58 * 48),
        (gdi, "RoundRect", vec![dc, 100, 200, 150, 240, 8, 8], 58 * 48),
        (gdi, "FillRgn", vec![dc, rgn, brush], 54 * 44),
        (gdi, "TextOutA", vec![dc, 100, 200, text, 5], 130 * 110),
        (gdi, "BitBlt", vec![dc, 100, 200, 30, 20, source, 0, 0, SRCCOPY], 30 * 20),
        (gdi, "StretchBlt", vec![dc, 100, 200, 60, 40, source, 0, 0, 30, 20, SRCCOPY], 62 * 42),
        (gdi, "GdiAlphaBlend", vec![dc, 100, 200, 30, 20, source, 0, 0, 30, 20, 0x0180_0000], 30 * 20),
        (gdi, "GdiTransparentBlt", vec![dc, 100, 200, 30, 20, source, 0, 0, 30, 20, 0], 32 * 22),
        (gdi, "GdiGradientFill", vec![dc, vertices, 2, mesh, 1, 0], 64 * 24),
        (gdi, "SetDIBitsToDevice", vec![dc, 100, 200, 20, 10, 0, 0, 0, 10, data, small, 0], 22 * 12),
        (gdi, "StretchDIBits", vec![dc, 100, 200, 40, 20, 0, 0, 20, 10, data, small, 0, SRCCOPY], 42 * 22),
        (gdi, "SetDIBits", vec![dc, section, 500, 3, data, info, 0], 1920 * 3),
    ]
}

/// What each kind of call moves of a full-screen section is what it draws
/// on (and little around it), not the section's 8 MB.
#[test]
fn each_call_moves_the_part_it_draws_on() {
    for (bpp, bytes) in [(32u16, 4usize), (24, 3), (16, 2)] {
        let mut b = Bench::new();
        let to = b.section(FULL, bpp, 1);
        for (dll, name, args, pixels) in calls(&mut b, to.dc) {
            let before = b.bits(&to);
            let (read, written) = b.moved(&to, dll, name, &args);
            assert!(read.max(written) <= pixels * bytes, "{name} at {bpp} bits: {read} read, {written} written, not {}", pixels * bytes);
            assert_eq!(b.bits(&to) != before, name != "MoveToEx", "{name} at {bpp} bits draws");
        }
    }
}

/// A call that writes all of its box reads none of it (of a section whose
/// pixels are whole bytes that go there and back).
#[test]
fn what_a_call_covers_is_not_read() {
    for (bpp, bytes) in [(32u16, 4usize), (24, 3)] {
        let mut b = Bench::new();
        let to = b.section(FULL, bpp, 1);
        let covering = ["FillRect", "PatBlt", "SetDIBits"];
        for (dll, name, args, pixels) in calls(&mut b, to.dc) {
            if covering.contains(&name) && args.last() != Some(&0x005A_0049) {
                assert_eq!(b.moved(&to, dll, name, &args), (0, pixels * bytes), "{name} at {bpp} bits");
            }
        }
    }
}

/// Text in a TrueType face moves its glyphs' box.
#[test]
fn truetype_text_moves_its_glyphs_box() {
    let mut b = Bench::new();
    let to = b.section(FULL, 32, 1);
    b.memory.write_bytes(0x3000, b"DejaVu Sans\0");
    b.memory.write_bytes(0x3100, b"Hello\0");
    let font = b.gdi("CreateFontA", &[-16i32 as u32, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 4, 0, 0x3000]);
    b.gdi("SelectObject", &[to.dc, font]);
    b.gdi("SetBkMode", &[to.dc, 1]);
    let (read, written) = b.moved(&to, "GDI32.dll", "TextOutA", &[to.dc, 100, 200, 0x3100, 5]);
    assert!(written > 0 && read == written && written <= 60 * 26 * 4, "{read} read, {written} written");
}

/// A call that does not say where it draws (FloodFill) moves the clip's
/// bounds.
#[test]
fn a_call_that_may_draw_anywhere_moves_the_clip() {
    let mut b = Bench::new();
    let to = b.section(FULL, 32, 1);
    b.gdi("IntersectClipRect", &[to.dc, 10, 20, 60, 50]);
    assert_eq!(b.moved(&to, "GDI32.dll", "FloodFill", &[to.dc, 20, 30, 0]), (50 * 30 * 4, 50 * 30 * 4));
}

/// A blit over more than half of a section leaves the bytes around it.
#[test]
fn a_blit_over_most_of_a_section_moves_only_that() {
    let mut b = Bench::new();
    let to = b.section((100, 50), 24, 1);
    let from = b.section((100, 50), 24, 2);
    assert_eq!(b.moved(&to, "GDI32.dll", "BitBlt", &[to.dc, 0, 0, 90, 45, from.dc, 0, 0, SRCCOPY]).1, 90 * 45 * 3);
}

/// Pixels a call does not draw keep their very bits: the highest bit of a
/// 16-bit one, which no colour holds, and an index whose colour another
/// one has too.
#[test]
fn undrawn_pixels_keep_bits_no_colour_holds() {
    let mut b = Bench::new();
    let to = b.section((40, 30), 16, 1);
    b.memory.write_bytes(to.bits, &vec![0xFF; to.bytes]);
    // An ellipse: its box's corners are read, not drawn.
    b.gdi("Ellipse", &[to.dc, 5, 5, 35, 25]);
    let after = b.bits(&to);
    let at = |x: usize, y: usize| u16::from_le_bytes([after[(29 - y) * to.stride + x * 2], after[(29 - y) * to.stride + x * 2 + 1]]);
    assert_eq!((at(5, 5), at(34, 24), at(0, 0)), (0xFFFF, 0xFFFF, 0xFFFF));
    assert_eq!(at(20, 5) & 0x7FFF, 0, "the pen's black");

    let to = b.section((40, 30), 8, 1);
    b.put(0x3000, &[0x33_3333, 0x33_3333]);
    b.gdi("SetDIBColorTable", &[to.dc, 6, 2, 0x3000]);
    b.memory.write_bytes(to.bits, &vec![7; to.bytes]);
    b.gdi("Ellipse", &[to.dc, 5, 5, 35, 25]);
    let after = b.bits(&to);
    let at = |x: usize, y: usize| after[(29 - y) * to.stride + x];
    assert_eq!((at(5, 5), at(34, 24), at(0, 0)), (7, 7, 7));
    assert_ne!(at(20, 5), 7);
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
