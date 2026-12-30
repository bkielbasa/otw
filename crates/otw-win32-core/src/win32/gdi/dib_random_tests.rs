//! Drawing on a DIB section, of which each call reads and writes back only
//! the part it can touch (#2997), leaves the picture that drawing on a
//! plain bitmap does: calls picked by a seeded generator, under clips,
//! world transforms and mirroring, compared after each one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::dib_part_tests::{Bench, Section};
use super::*;

const GDI: &str = "GDI32.dll";
const USER: &str = "USER32.dll";
const SIZE: (i32, i32) = (75, 53);
/// Calls made on each section.
const CALLS: usize = 220;

/// A generator (xorshift) of the same numbers each run.
struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn within(&mut self, low: i32, high: i32) -> i32 {
        low + (self.next() >> 8) as i32 % (high - low)
    }

    fn of<T: Copy>(&mut self, from: &[T]) -> T {
        from[(self.next() >> 8) as usize % from.len()]
    }

    /// A point on the surface or a little outside.
    fn point(&mut self) -> [i32; 2] {
        [self.within(-12, SIZE.0 + 12), self.within(-12, SIZE.1 + 12)]
    }

    /// Extents, now and then turned round.
    fn extents(&mut self) -> [i32; 2] {
        let sign = self.of(&[1, 1, 1, -1]);
        [self.within(0, 34) * sign, self.within(0, 26)]
    }
}

/// What the calls draw with.
struct Things {
    source: u32,
    brushes: Vec<u32>,
    pens: Vec<u32>,
    fonts: Vec<u32>,
}

const RECT: u32 = 0x3000;
const POINTS: u32 = 0x3100;
const TEXT: u32 = 0x3200;
const FACE: u32 = 0x3300;
const INFO: u32 = 0x3400;
const VERTICES: u32 = 0x3500;
const MESH: u32 = 0x3600;
const STEPS: u32 = 0x3700;
const DATA: u32 = 0x40_0000;
/// The DC drawn on, as a blit's source.
const ITSELF: i32 = 0x7E57_7E57;

impl Things {
    fn new(b: &mut Bench) -> Things {
        let source = b.section((40, 40), 32, 77).dc;
        let (white, hatched) = (b.gdi("GetStockObject", &[0]), b.gdi("CreateHatchBrush", &[4, 0x10_80F0]));
        let brushes = vec![white, hatched, b.gdi("CreateSolidBrush", &[0x40_90C0]), b.gdi("GetStockObject", &[5])];
        let pens = vec![
            b.gdi("GetStockObject", &[7]),
            b.gdi("GetStockObject", &[8]),
            b.gdi("CreatePen", &[0, 5, 0x30_20D0]),
            b.gdi("CreatePen", &[2, 1, 0x80_4010]),
            b.gdi("CreatePen", &[6, 4, 0x10_A050]),
        ];
        b.memory.write_bytes(FACE, b"DejaVu Sans\0");
        let mut font = |height: i32, slant: u32, italic: u32, under: u32| b.gdi("CreateFontA", &[height as u32, 0, slant, slant, 400, italic, under, under, 0, 0, 0, 4, 0, FACE]);
        let mut fonts = vec![font(-11, 0, 0, 0), font(-15, 0, 1, 1), font(-12, 300, 0, 0)];
        fonts.push(b.gdi("GetStockObject", &[13]));
        fonts.push(b.gdi("GetStockObject", &[17]));
        b.memory.write_bytes(TEXT, b"Wag &jf");
        b.put(INFO, &[40, 20, 16, 0x20_0001, 0, 0, 0, 0, 0, 0]);
        let data: Vec<u8> = (0..20u32 * 16 * 4).map(|i| (i.wrapping_mul(0x9E37_79B1) >> 24) as u8).collect();
        b.memory.write_bytes(DATA, &data);
        b.put(MESH, &[0, 1, 2]);
        Things { source, brushes, pens, fonts }
    }
}

/// A call to make on a DC: the DLL, its name and its arguments after the
/// DC; what it reads is in memory. `plain` (24 and 32 bits): blends and
/// gradients too, whose colours a section of fewer bits may round (or
/// dither) otherwise than a bitmap's picture brought to its colours.
fn pick(b: &mut Bench, r: &mut Random, t: &Things, plain: bool) -> (&'static str, &'static str, Vec<i32>) {
    let ([x, y], [w, h]) = (r.point(), r.extents());
    let ([u, v], [p, q]) = (r.point(), r.point());
    b.put(RECT, &[x, y, x + w.abs(), y + h]);
    b.put(POINTS, &[x, y, u, v, p, q, x + w, y + h]);
    b.put(STEPS, &[9, -4, 7, 0, 12, 6, 5]);
    let rop = r.of(&[0x00CC_0020, 0x0066_0046, 0x0088_00C6, 0x00EE_0086, 0x00C0_00CA]);
    let pattern = r.of(&[0x00F0_0021, 0x005A_0049, 0x0055_0009, 0x0000_0042, 0x00FF_0062]);
    let brush = r.of(&t.brushes) as i32;
    let source = r.of(&[t.source as i32, t.source as i32, ITSELF]);
    let (sx, sy) = (r.within(0, 10), r.within(0, 10));
    // (StretchBlt of a larger or a smaller piece.)
    let (sw, sh) = (r.within(1, 30), r.within(1, 30));
    match r.within(0, if plain { 34 } else { 31 }) {
        0 => (USER, "FillRect", vec![RECT as i32, brush]),
        1 => (USER, "FrameRect", vec![RECT as i32, brush]),
        2 => (USER, "InvertRect", vec![RECT as i32]),
        3 => (USER, "DrawFocusRect", vec![RECT as i32]),
        4 => (USER, "DrawEdge", vec![RECT as i32, r.of(&[5, 6, 9, 10]), r.of(&[15, 0x800F, 0x200F])]),
        5 => (USER, "DrawIconEx", vec![x, y, r.of(&[0, 1]), r.of(&[16, 32, 24]), r.of(&[16, 32, 24]), 0, 0, 3]),
        6 => (USER, "DrawTextA", vec![TEXT as i32, 7, RECT as i32, r.of(&[0, 1, 2, 0x25, 0x110])]),
        7 => (GDI, "PatBlt", vec![x, y, w, h, pattern]),
        8 => (GDI, "SetPixel", vec![x, y, 0x20_7030]),
        9 | 10 => (GDI, "LineTo", vec![x, y]),
        11 => (GDI, "Polyline", vec![POINTS as i32, 4]),
        12 => (GDI, "Polygon", vec![POINTS as i32, 4]),
        13 => (GDI, "PolyBezier", vec![POINTS as i32, 4]),
        14 => (GDI, "Rectangle", vec![x, y, x + w, y + h]),
        15 => (GDI, "Ellipse", vec![x, y, x + w, y + h]),
        16 => (GDI, "RoundRect", vec![x, y, x + w, y + h, 7, 9]),
        17 => (GDI, r.of(&["Arc", "Pie", "Chord", "ArcTo"]), vec![x, y, x + w, y + h, u, v, p, q]),
        18..=20 => (GDI, "TextOutA", vec![x, y, TEXT as i32, 7]),
        21 => (GDI, "ExtTextOutA", vec![x, y, r.of(&[0, 2, 4, 6]), RECT as i32, TEXT as i32, 7, r.of(&[0, STEPS as i32])]),
        22 | 23 => (GDI, "BitBlt", vec![x, y, w, h, source, sx, sy, rop]),
        24 => (GDI, "StretchBlt", vec![x, y, w, h, source, sx, sy, sw, sh, rop]),
        25 => (GDI, "GdiTransparentBlt", vec![x, y, w.abs(), h, source, sx, sy, sw, sh, 0]),
        26 => (GDI, "StretchDIBits", vec![x, y, w, h, 1, 2, 13, 11, DATA as i32, INFO as i32, 0, rop]),
        27 => (GDI, "SetDIBitsToDevice", vec![x, y, 14, 12, 3, 2, 0, 16, DATA as i32, INFO as i32, 0]),
        28 => (GDI, "PlgBlt", vec![POINTS as i32, source, sx, sy, sw, sh, 0, 0, 0]),
        29 => (GDI, "FloodFill", vec![x, y, 0]),
        30 => (GDI, "MoveToEx", vec![x, y, 0]),
        31 | 32 => (GDI, "GdiAlphaBlend", vec![x, y, w.abs(), h, source, sx, sy, sw.min(29), sh.min(29), r.of(&[0x00FF_0000, 0x0080_0000, 0x01FF_0000])]),
        _ => {
            let corner = |x: i32, y: i32, c: i32| [x, y, c, c ^ 0x7000_3000];
            b.put(VERTICES, &[corner(x, y, 0x2000_F000), corner(u, v, 0x7F00_1000), corner(p, q, 0x5000_0500)].concat());
            let mode = r.of(&[0, 1, 2]);
            (GDI, "GdiGradientFill", vec![VERTICES as i32, 3, MESH as i32, 1, mode])
        }
    }
}

/// Now and then another object, clip, transform, layout or alignment.
fn settle(b: &mut Bench, r: &mut Random, t: &Things, dcs: [u32; 2]) {
    let both = |b: &mut Bench, name: &str, args: &[i32]| {
        for dc in dcs {
            let args: Vec<u32> = [dc].into_iter().chain(args.iter().map(|a| *a as u32)).collect();
            b.gdi(name, &args);
        }
    };
    match r.within(0, 15) {
        0 => both(b, "SelectObject", &[r.of(&t.brushes) as i32]),
        1 => both(b, "SelectObject", &[r.of(&t.pens) as i32]),
        2 => both(b, "SelectObject", &[r.of(&t.fonts) as i32]),
        // (Often, for the clips below only grow smaller.)
        3 | 12..=14 => both(b, "SelectClipRgn", &[0]),
        4 => {
            let ([x, y], [w, h]) = (r.point(), r.extents());
            both(b, "SelectClipRgn", &[0]);
            both(b, "IntersectClipRect", &[x, y, x + w.abs() + 9, y + h + 9]);
        }
        5 => {
            // (A clip of more than one rectangle.)
            let [x, y] = r.point();
            both(b, "ExcludeClipRect", &[x, y, x + 9, y + 14]);
        }
        6 => both(b, "SetLayout", &[r.of(&[0, 0, 1])]),
        7 => both(b, "SetTextAlign", &[r.of(&[0, 0, 1, 2, 6, 24])]),
        8 => both(b, "SetBkMode", &[r.of(&[1, 2])]),
        9 => both(b, "SetROP2", &[r.of(&[13, 13, 7, 6, 9])]),
        10 => {
            let matrix = r.of(&[[1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0], [1.5, 0.0, 0.0, 0.75, 3.0, -2.0], [0.8, 0.6, -0.6, 0.8, 20.0, -9.0], [-1.0, 0.0, 0.0, 1.0, 70.0, 0.0]]);
            both(b, "SetGraphicsMode", &[2]);
            let matrix: Vec<i32> = matrix.iter().map(|v| v.to_bits() as i32).collect();
            let at = b.put(0x3800, &matrix) as i32;
            both(b, "SetWorldTransform", &[at]);
        }
        _ => {
            both(b, "SetTextColor", &[r.of(&[0, 0x10_60B0])]);
            both(b, "SetBkColor", &[r.of(&[0xFF_FFFF, 0x80_C040])]);
        }
    }
}

/// The picture in a section's bits.
fn shown(b: &mut Bench, section: &Section, info: &DibInfo, like: &Surface) -> Vec<u32> {
    let bits = b.bits(section);
    let mut picture = Surface { drawn: None, ..like.clone() };
    decode_dib(info, &bits, &mut picture, 0, SIZE.1 as usize);
    picture.pixels
}

fn bitmap_of(b: &mut Bench, dc: u32) -> u32 {
    b.gdi("GetCurrentObject", &[dc, 7])
}

/// The same calls on a section and on a plain bitmap that starts with its
/// picture and is brought to the section's colours after each.
fn compare(bpp: u16, height: i32, seed: u32) {
    let mut b = Bench::new();
    let mut r = Random(seed);
    let things = Things::new(&mut b);
    let section = b.section((SIZE.0, height), bpp, seed);
    let (reference, bitmap) = b.copy_of(&section, SIZE);
    let handle = bitmap_of(&mut b, section.dc);
    let info = {
        // (The bitmap's surface as the section's own, its format and its
        // fourth byte with it.)
        let mut shared = b.ctx.shared.borrow_mut();
        let Some(GdiObject::Bitmap(from)) = shared.gdi.objects.get(&handle) else { panic!("no section") };
        let (surface, info) = (from.surface.clone(), dib_section_info(from.dib.as_ref().unwrap()));
        let Some(GdiObject::Bitmap(to)) = shared.gdi.objects.get_mut(&bitmap) else { panic!("no bitmap") };
        to.surface = surface;
        info
    };
    let mut made: Vec<String> = Vec::new();
    let (mut before, mut drew) = (Vec::new(), 0);
    for _ in 0..CALLS {
        if r.within(0, 3) == 0 {
            settle(&mut b, &mut r, &things, [section.dc, reference]);
        }
        let (dll, name, args) = pick(&mut b, &mut r, &things, bpp >= 24);
        made.push(format!("{name} {args:x?}"));
        let on = |dc: u32| -> Vec<u32> { [dc].into_iter().chain(args.iter().map(|a| if *a == ITSELF { dc } else { *a as u32 })).collect() };
        // (DrawText may write its rectangle back.)
        let rect = b.memory.read_bytes(RECT, 16).unwrap();
        let first = b.call(dll, name, &on(section.dc));
        b.memory.write_bytes(RECT, &rect);
        let second = b.call(dll, name, &on(reference));
        assert_eq!(first, second, "{bpp} bits, height {height}, call {}: {}", made.len(), made[made.len() - 1]);
        let like = b.ctx.shared.borrow().gdi.bitmap_surface(bitmap).unwrap().clone();
        let mut expected = Surface { drawn: None, ..like.clone() };
        if bpp < 24 {
            let bits = encode_dib(&info, &like, 0, SIZE.1 as usize);
            decode_dib(&info, &bits, &mut expected, 0, SIZE.1 as usize);
        }
        let got = shown(&mut b, &section, &info, &like);
        if got != expected.pixels {
            let at = got.iter().zip(&expected.pixels).position(|(a, b)| a != b).unwrap();
            let (x, y) = (at as i32 % SIZE.0, at as i32 / SIZE.0);
            panic!("{bpp} bits, height {height}, call {}: {}: ({x}, {y}) is {:x}, not {:x}", made.len(), made[made.len() - 1], got[at], expected.pixels[at]);
        }
        if let Some(GdiObject::Bitmap(to)) = b.ctx.shared.borrow_mut().gdi.objects.get_mut(&bitmap) {
            to.surface.pixels = expected.pixels;
        }
        drew += usize::from(got != before);
        before = got;
    }
    // (Not calls that all miss the clip.)
    assert!(drew > CALLS / 4, "{bpp} bits, height {height}: only {drew} calls drew");
}

#[test]
fn a_section_of_a_palette_is_drawn_on_as_a_bitmap_is() {
    for bpp in [1, 4, 8] {
        for (height, seed) in [(SIZE.1, 0x1234_5678), (-SIZE.1, 0x0BAD_CAFE)] {
            compare(bpp, height, seed + u32::from(bpp));
        }
    }
}

#[test]
fn a_section_of_colours_is_drawn_on_as_a_bitmap_is() {
    for bpp in [16, 24, 32] {
        for (height, seed) in [(SIZE.1, 0x2468_ACE1), (-SIZE.1, 0x1357_9BDF)] {
            compare(bpp, height, seed + u32::from(bpp));
        }
    }
}
