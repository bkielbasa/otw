//! Driver strings (#2885: SWT measures with GdipMeasureDriverString as
//! DBeaver's main window is made).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::*;
use super::{f, T};
use crate::win32::nt6::testing::{wide, High};

const BLACK: u32 = 0xFF00_0000;
const CMAP: u32 = 1;
const REALIZED: u32 = 4;

struct W {
    t: T,
    g: u32,
    bitmap: u32,
    font: u32,
}

fn world() -> W {
    let mut t = T::new();
    let name = t.text("Arial");
    let family = t.make("GdipCreateFontFamilyFromName", &[name, 0]);
    let font = t.make("GdipCreateFont", &[family, f(20.0), 0, UNIT_PIXEL]);
    let (bitmap, g) = t.canvas(100, 50);
    W { t, g, bitmap, font }
}

impl W {
    fn measure(&mut self, text: u32, length: u32, positions: u32, flags: u32, matrix: u32) -> RectF {
        let out = self.t.out();
        self.t.ok("GdipMeasureDriverString", &[self.g, text, length, self.font, positions, flags, matrix, out]);
        read_rect(&mut self.t.m, u64::from(out), false)
    }

    /// The box round the black pixels: left, top, right, bottom.
    fn ink(&mut self) -> (u32, u32, u32, u32) {
        let mut b = (100, 50, 0, 0);
        for y in 0..50 {
            for x in 0..100 {
                if self.t.pixel(self.bitmap, x, y) >> 24 > 0x80 {
                    b = (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1));
                }
            }
        }
        b
    }
}

#[test]
fn a_driver_string_is_measured_from_its_baseline_and_advances() {
    let mut w = world();
    let text = w.t.text("II");
    let one = w.t.points(&[(10.0, 30.0)]);
    let both = w.t.points(&[(10.0, 30.0), (50.0, 30.0)]);
    let realized = w.measure(text, 2, one, CMAP | REALIZED, 0);
    assert!(realized.x == 10.0 && realized.y < 30.0 && realized.bottom() > 30.0, "{realized:?}");
    assert!(realized.w > 8.0 && realized.w < 14.0 && realized.h > 20.0 && realized.h < 26.0, "{realized:?}");
    // A length of -1 takes the string up to its NUL.
    assert_eq!(w.measure(text, u32::MAX, one, CMAP | REALIZED, 0), realized);
    // Placed by the program: from the first origin past the last glyph.
    let apart = w.measure(text, 2, both, CMAP, 0);
    assert!((apart.w - (40.0 + realized.w / 2.0)).abs() < 0.01 && apart.y == realized.y, "{apart:?}");
    let matrix = w.t.make("GdipCreateMatrix2", &[f(2.0), 0, 0, f(1.0), f(3.0), 0]);
    let moved = w.measure(text, 2, one, CMAP | REALIZED, matrix);
    assert!((moved.x - 23.0).abs() < 0.01 && (moved.w - 2.0 * realized.w).abs() < 0.01 && moved.h == realized.h, "{moved:?}");
    assert_eq!(w.measure(text, 0, one, CMAP, 0), RectF::default());
}

#[test]
fn a_driver_string_draws_inside_its_box_with_glyphs_or_characters() {
    let mut w = world();
    let text = w.t.text("II");
    let at = w.t.points(&[(10.0, 30.0), (40.0, 30.0)]);
    let black = w.t.solid(BLACK);
    let b = w.measure(text, 2, at, CMAP, 0);
    w.t.ok("GdipDrawDriverString", &[w.g, text, 2, w.font, black, at, CMAP, 0]);
    let by_characters = w.ink();
    let (l, t, r, bottom) = by_characters;
    assert!(l as f32 >= b.x && t as f32 >= b.y && r as f32 <= b.right() && bottom <= 30, "{by_characters:?} in {b:?}");
    assert!(l < 20 && r > 40, "{by_characters:?}");
    // Without CmapLookup the units are glyph indices (Arial's "I" is one).
    let glyph = text::realize(&w.t.ctx.shared.borrow().ttfont, "Arial", 0, 20.0).unwrap().base.glyph('I' as u32);
    assert!(glyph != 0);
    let glyphs = w.t.out();
    let _ = w.t.m.write_bytes(glyphs, &[glyph.to_le_bytes(), glyph.to_le_bytes()].concat());
    w.t.ok("GdipGraphicsClear", &[w.g, 0]);
    w.t.ok("GdipDrawDriverString", &[w.g, glyphs, 2, w.font, black, at, 0, 0]);
    assert_eq!(w.ink(), by_characters);
}

#[test]
fn a_driver_string_missing_an_argument_is_refused() {
    let mut w = world();
    let text = w.t.text("I");
    let at = w.t.points(&[(10.0, 30.0)]);
    let black = w.t.solid(BLACK);
    let out = w.t.out();
    let (g, font) = (w.g, w.font);
    for args in [
        [0, text, 1, font, at, CMAP, 0, out],
        [g, 0, 1, font, at, CMAP, 0, out],
        [g, text, 1, 0, at, CMAP, 0, out],
        [g, text, 1, font, 0, CMAP, 0, out],
        [g, text, 1, font, at, CMAP, black, out],
        [g, text, 1, font, at, CMAP, 0, 0],
    ] {
        assert_eq!(w.t.call("GdipMeasureDriverString", &args), INVALID_PARAMETER, "{args:x?}");
    }
    assert_eq!(w.t.call("GdipDrawDriverString", &[g, text, 1, font, 0, at, CMAP, 0]), INVALID_PARAMETER);
}

#[test]
fn a_64_bit_program_measures_a_driver_string_above_4_gib() {
    const HEAP: u64 = 0x8_0000_0000;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let gdip = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, name, args).unwrap_or_else(|| panic!("{name} is not offered")).value;
    let _ = m.write_bytes_at(HEAP + 0x100, &1u32.to_le_bytes());
    assert_eq!(gdip(&mut m, "GdiplusStartup", &[HEAP, HEAP + 0x100, 0]), OK);
    let make = |m: &mut High, name: &str, args: &[u64]| {
        let mut all = args.to_vec();
        all.push(HEAP + 0xF00);
        assert_eq!(gdip(m, name, &all), OK, "{name}");
        read_pointer(m, HEAP + 0xF00)
    };
    // (The size is a REAL, which x64 passes in a float register.)
    let font = u64::from(add(&ctx, Object::Font(FontObj { family: "Arial".into(), size: 20.0, style: 0, unit: UNIT_PIXEL })));
    let bitmap = make(&mut m, "GdipCreateBitmapFromScan0", &[10, 10, 0, u64::from(image::FORMAT_32BPP_ARGB), 0]);
    let g = make(&mut m, "GdipGetImageGraphicsContext", &[bitmap]);
    let _ = m.write_bytes_at(HEAP + 0x300, &wide("I"));
    write_points(&mut m, HEAP + 0x400, &[(10.0, 30.0)], false);
    assert_eq!(gdip(&mut m, "GdipMeasureDriverString", &[g, HEAP + 0x300, 1, font, HEAP + 0x400, u64::from(CMAP), 0, HEAP + 0x500]), OK);
    let b = read_rect(&mut m, HEAP + 0x500, false);
    assert!(b.x == 10.0 && b.w > 4.0 && b.h > 20.0, "{b:?}");
    // A matrix above 4 GiB is none of OTW's.
    let high = [g, HEAP + 0x300, 1, font, HEAP + 0x400, u64::from(CMAP), 0x1_0000_0000, HEAP + 0x500];
    assert_eq!(gdip(&mut m, "GdipMeasureDriverString", &high), INVALID_PARAMETER);
}
