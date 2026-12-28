//! What an image list of the screen's depth (ILC_COLORDDB) keeps of a
//! bitmap only part of which has alpha (#2003), painted as Lazarus's
//! TBitBtn paints a button's glyph and caption, against Windows' answers
//! to `scripts/windows-oracle/ilddb2003.c` with comctl32 6
//! (testdata/ilddb2003v6-windows.txt).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/ilddb2003v6-windows.txt");
const W: u32 = 8;
const H: u32 = 4;
const BITS: u32 = 0x1_0000;
const RECT: u32 = 0x1_0400;
const ILC_MASK: u32 = 1;
const ILC_COLOR32: u32 = 0x20;
const ILC_COLORDDB: u32 = 0xFE;
const CLR_NONE: u32 = 0xFFFF_FFFF;
/// The probe's glyph (0xAARRGGBB), every row alike.
const GLYPH: [u32; 8] = [0, 0, 0xFF33_6699, 0x80CC_2211, 0, 0x01FF_FFFF, 0, 0];

/// The colours of the line after `header` (or of the line `header`), the
/// alpha left out: OTW's list draws them without.
fn measured(header: &str) -> Vec<u32> {
    let mut lines = WINDOWS.lines().skip_while(|line| !line.starts_with(header));
    let first = lines.next().unwrap_or_else(|| panic!("{header} measured"));
    let line = if header.ends_with(" bits") { first } else { lines.next().unwrap() };
    line.split_once(':').unwrap().1.split_whitespace().map(|v| u32::from_str_radix(v, 16).unwrap() & 0xFF_FFFF).collect()
}

struct Bench {
    ctx: ApiContext,
    memory: Sparse,
}

impl Bench {
    fn new(ptr: u32) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().uxtheme.themed = true;
        Bench { ctx, memory: Sparse::new(ptr) }
    }

    fn gdi(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(&self.ctx, &mut self.memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
    }

    fn list(&mut self, name: &str, args: &[u32]) -> u32 {
        dispatch(&self.ctx, &mut self.memory, name, args).unwrap().value
    }

    /// Columns `x`.. filled by a brush of `colour` (a COLORREF).
    fn column(&mut self, dc: u32, x: i32, count: i32, colour: u32) {
        let brush = self.gdi("CreateSolidBrush", &[colour]);
        let rect: Vec<u8> = [x, 0, x + count, H as i32].iter().flat_map(|v| v.to_le_bytes()).collect();
        self.memory.write_bytes(RECT, &rect);
        let import = ImportName::ByName("FillRect".into());
        crate::win32::dispatch_with_memory(&self.ctx, &mut self.memory, "USER32.dll", &import, &[dc, RECT, brush], 0).unwrap();
    }

    /// A bitmap of `width` x `height` in a DC of its own: (the DC, it).
    fn canvas(&mut self) -> (u32, u32) {
        let dc = self.gdi("CreateCompatibleDC", &[0]);
        let bitmap = self.gdi("CreateBitmap", &[W, H, 1, 32, 0]);
        self.gdi("SelectObject", &[dc, bitmap]);
        (dc, bitmap)
    }

    /// The probe's source: the button's face, a black and a blue column by
    /// a brush (as text, alpha 0) and, with `glyph`, the glyph over it.
    fn source(&mut self, glyph: bool) -> u32 {
        let (dc, bitmap) = self.canvas();
        self.column(dc, 0, W as i32, 0x00F0_F0F0);
        self.column(dc, 1, 1, 0);
        self.column(dc, 4, 1, 0x0080_0000);
        if glyph {
            let bits: Vec<u8> = (0..W * H).flat_map(|i| GLYPH[(i % W) as usize].to_le_bytes()).collect();
            self.memory.write_bytes(BITS, &bits);
            let image = self.gdi("CreateBitmap", &[W, H, 1, 32, BITS]);
            let list = self.list("ImageList_Create", &[W, H, ILC_COLOR32, 1, 0]);
            assert_eq!(self.list("ImageList_Add", &[list, image, 0]), 0);
            assert_eq!(self.list("ImageList_DrawEx", &[list, 0, dc, 0, 0, W, H, CLR_NONE, CLR_NONE, 1]), 1);
        }
        bitmap
    }

    /// Row 1 of `bitmap`, the colours.
    fn row(&self, bitmap: u32) -> Vec<u32> {
        let shared = self.ctx.shared.borrow();
        let surface = shared.gdi.bitmap_surface(bitmap).unwrap();
        (0..W as i32).map(|x| surface.get(x, 1).unwrap() & 0xFF_FFFF).collect()
    }

    /// `source` added to a list of `flags` and drawn over green.
    fn drawn(&mut self, flags: u32, source: u32, masked: bool) -> Vec<u32> {
        let list = self.list("ImageList_Create", &[W, H, flags, 1, 0]);
        let added = if masked { self.list("ImageList_AddMasked", &[list, source, 0x00F0_F0F0]) } else { self.list("ImageList_Add", &[list, source, 0]) };
        assert_eq!(added, 0);
        let (dc, target) = self.canvas();
        self.column(dc, 0, W as i32, 0x0000_FF00);
        assert_eq!(self.list("ImageList_DrawEx", &[list, 0, dc, 0, 0, W, H, CLR_NONE, CLR_NONE, 0]), 1);
        self.row(target)
    }
}

/// Without column 5: a glyph's pixel that came out in the key's colour,
/// but for its alpha of 1, is not see-through to Windows; OTW compares
/// the colours alone.
fn but_column_5(mut row: Vec<u32>) -> Vec<u32> {
    row.remove(5);
    row
}

#[test]
fn a_list_of_the_screens_depth_keeps_a_caption_beside_a_glyph_with_alpha() {
    for ptr in [4u32, 8] {
        let mut b = Bench::new(ptr);
        let source = b.source(true);
        assert_eq!(b.row(source), measured("ddb-glyph bits"));
        for (list, flags) in [("ddb+mask", ILC_COLORDDB | ILC_MASK), ("ddb", ILC_COLORDDB)] {
            assert_eq!(b.drawn(flags, source, false), measured(&format!("{list} ddb-glyph Add:")), "{list}, {ptr}");
        }
        let row = b.drawn(ILC_COLORDDB | ILC_MASK, source, true);
        assert_eq!(row[1], 0, "the caption is black");
        assert_eq!(but_column_5(row), but_column_5(measured("ddb+mask ddb-glyph AddMasked")));
        let plain = b.source(false);
        assert_eq!(b.drawn(ILC_COLORDDB | ILC_MASK, plain, true), measured("ddb+mask ddb-plain AddMasked"));
    }
}

/// The lists that do look at the alpha go on doing so.
#[test]
fn lists_of_32_and_24_bits_go_by_the_alpha() {
    let mut b = Bench::new(8);
    let source = b.source(true);
    assert_eq!(b.drawn(ILC_COLOR32 | ILC_MASK, source, true), measured("32+mask ddb-glyph AddMasked"));
    let row = b.drawn(0x18 | ILC_MASK, source, true);
    assert_eq!(but_column_5(row), but_column_5(measured("24+mask ddb-glyph AddMasked")));
}
