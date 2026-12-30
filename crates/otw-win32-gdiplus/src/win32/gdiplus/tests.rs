//! The flat API through both ABIs, drawing on bitmaps and device contexts
//! and checking pixels.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::api::design_units;
use super::*;
use crate::win32::nt6::testing::{read_wide, wide, x64, x86, Sparse};

fn f(v: f32) -> u32 {
    v.to_bits()
}

/// A 32-bit program calling GDI+ (floats on the stack, as their bits).
struct T {
    ctx: ApiContext,
    m: Sparse,
    scratch: u32,
}

impl T {
    fn new() -> T {
        let (ctx, m) = x86();
        T { ctx, m, scratch: 0x10_0000 }
    }

    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        dispatch(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name} is not offered")).value
    }

    fn ok(&mut self, name: &str, args: &[u32]) {
        assert_eq!(self.call(name, args), OK, "{name}{args:x?}");
    }

    /// Room for a result.
    fn out(&mut self) -> u32 {
        self.scratch += 0x100;
        self.scratch
    }

    fn u32_at(&mut self, va: u32) -> u32 {
        self.m.read_u32(va).unwrap()
    }

    fn f32_at(&mut self, va: u32) -> f32 {
        f32::from_bits(self.u32_at(va))
    }

    /// Make an object through a call whose last argument is its out
    /// pointer.
    fn make(&mut self, name: &str, args: &[u32]) -> u32 {
        let out = self.out();
        let mut all = args.to_vec();
        all.push(out);
        self.ok(name, &all);
        self.u32_at(out)
    }

    /// A `w`×`h` ARGB bitmap and a graphics on it.
    fn canvas(&mut self, w: u32, h: u32) -> (u32, u32) {
        let bitmap = self.make("GdipCreateBitmapFromScan0", &[w, h, 0, image::FORMAT_32BPP_ARGB, 0]);
        let g = self.make("GdipGetImageGraphicsContext", &[bitmap]);
        (bitmap, g)
    }

    fn pixel(&mut self, bitmap: u32, x: u32, y: u32) -> u32 {
        let out = self.out();
        self.ok("GdipBitmapGetPixel", &[bitmap, x, y, out]);
        self.u32_at(out)
    }

    fn solid(&mut self, argb: u32) -> u32 {
        self.make("GdipCreateSolidFill", &[argb])
    }

    fn pen(&mut self, argb: u32, width: f32) -> u32 {
        self.make("GdipCreatePen1", &[argb, f(width), UNIT_PIXEL])
    }

    fn points(&mut self, points: &[(f32, f32)]) -> u32 {
        let va = self.out();
        write_points(&mut self.m, u64::from(va), points, false);
        va
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32) -> u32 {
        let va = self.out();
        write_rect(&mut self.m, u64::from(va), RectF::new(x, y, w, h), false);
        va
    }

    fn text(&mut self, s: &str) -> u32 {
        let va = self.out();
        self.scratch += 0x400;
        let _ = self.m.write_bytes(va, &wide(s));
        va
    }
}

const RED: u32 = 0xFFFF_0000;
const BLUE: u32 = 0xFF00_00FF;
const WHITE: u32 = 0xFFFF_FFFF;

#[test]
fn startup_gives_a_token_and_the_hooks_a_quiet_program_calls() {
    let mut t = T::new();
    let (token, input, output) = (t.out(), t.out(), t.out());
    let _ = t.m.write_u32(input, 1);
    t.ok("GdiplusStartup", &[token, input, output]);
    assert_eq!(t.u32_at(token), 1);
    assert_eq!(t.call("GdiplusStartup", &[0, input, output]), INVALID_PARAMETER);
    t.ok("GdiplusShutdown", &[1]);
    let block = t.call("GdipAlloc", &[64]);
    assert_ne!(block, 0);
    t.ok("GdipFree", &[block]);
    assert_eq!(arg_count("GdipDrawImageRectRect"), Some(14));
    // One argument, its out pointer: a 32-bit program pops 4 bytes.
    assert_eq!(arg_count("GdipCreateImageAttributes"), Some(1));
}

#[test]
fn a_filled_rectangle_covers_its_pixels_and_no_more() {
    let mut t = T::new();
    let (bmp, g) = t.canvas(40, 40);
    let red = t.solid(RED);
    t.ok("GdipFillRectangle", &[g, red, f(10.0), f(10.0), f(20.0), f(20.0)]);
    assert_eq!(t.pixel(bmp, 10, 10), RED);
    assert_eq!(t.pixel(bmp, 29, 29), RED);
    assert_eq!(t.pixel(bmp, 30, 29), 0, "transparent outside");
    assert_eq!(t.pixel(bmp, 9, 10), 0);
    // The integer form, the same.
    t.ok("GdipFillRectangleI", &[g, red, 0, 0, 2, 2]);
    assert_eq!(t.pixel(bmp, 1, 1), RED);
    assert_eq!(t.pixel(bmp, 2, 2), 0);
    // Smoothed, at the default pixel offset: pixel centres are half a
    // pixel off whole coordinates, so the edges are half covered.
    let blue = t.solid(BLUE);
    t.ok("GdipSetSmoothingMode", &[g, 4]);
    t.ok("GdipFillRectangle", &[g, blue, f(32.0), f(0.0), f(4.0), f(4.0)]);
    assert_eq!(t.pixel(bmp, 33, 1), BLUE);
    assert_eq!(t.pixel(bmp, 32, 1) >> 24, 0x80, "half covered");
    assert_eq!(t.pixel(bmp, 36, 1) >> 24, 0x80);
    // Pixel offset Half: crisp again.
    t.ok("GdipSetPixelOffsetMode", &[g, 4]);
    t.ok("GdipFillRectangle", &[g, blue, f(32.0), f(10.0), f(4.0), f(4.0)]);
    assert_eq!(t.pixel(bmp, 32, 11), BLUE);
    assert_eq!(t.pixel(bmp, 36, 11), 0);
}

#[test]
fn clearing_replaces_every_pixel_alpha_too() {
    let mut t = T::new();
    let (bmp, g) = t.canvas(4, 4);
    t.ok("GdipGraphicsClear", &[g, 0x8011_2233]);
    assert_eq!(t.pixel(bmp, 3, 3), 0x8011_2233);
    // Over a translucent clear, an opaque fill wins.
    let red = t.solid(RED);
    t.ok("GdipFillRectangleI", &[g, red, 0, 0, 1, 1]);
    assert_eq!(t.pixel(bmp, 0, 0), RED);
    // Half-transparent red over opaque white: pink.
    t.ok("GdipGraphicsClear", &[g, WHITE]);
    let pink = t.solid(0x80FF_0000);
    t.ok("GdipFillRectangleI", &[g, pink, 0, 0, 4, 4]);
    assert_eq!(t.pixel(bmp, 2, 2), 0xFFFF_7F7F);
    // Source copy: the brush's alpha replaces the pixel's.
    t.ok("GdipSetCompositingMode", &[g, 1]);
    t.ok("GdipFillRectangleI", &[g, pink, 0, 0, 4, 4]);
    assert_eq!(t.pixel(bmp, 2, 2), 0x80FF_0000);
}

#[test]
fn lines_and_outlines_are_a_pixel_wide_and_include_their_ends() {
    let mut t = T::new();
    let (bmp, g) = t.canvas(60, 60);
    let pen = t.pen(BLUE, 1.0);
    t.ok("GdipDrawLine", &[g, pen, f(10.0), f(5.0), f(40.0), f(5.0)]);
    for x in [10, 25, 39] {
        assert_eq!(t.pixel(bmp, x, 5), BLUE, "x {x}");
    }
    assert_eq!(t.pixel(bmp, 25, 4), 0);
    assert_eq!(t.pixel(bmp, 25, 6), 0);
    // DrawRectangle(10, 20, 20, 20): columns 10 and 30 both drawn.
    t.ok("GdipDrawRectangleI", &[g, pen, 10, 20, 20, 20]);
    assert_eq!(t.pixel(bmp, 10, 30), BLUE);
    assert_eq!(t.pixel(bmp, 30, 30), BLUE);
    assert_eq!(t.pixel(bmp, 20, 40), BLUE);
    assert_eq!(t.pixel(bmp, 20, 30), 0, "hollow");
    // A thick pen: width 5 about the line.
    let thick = t.pen(RED, 5.0);
    t.ok("GdipDrawLineI", &[g, thick, 45, 10, 45, 50]);
    assert_eq!(t.pixel(bmp, 43, 30), RED);
    assert_eq!(t.pixel(bmp, 47, 30), RED);
    assert_eq!(t.pixel(bmp, 48, 30), 0);
    assert_eq!(t.pixel(bmp, 42, 30), 0);
}

#[test]
fn pens_dash_join_and_cap() {
    let mut t = T::new();
    let (bmp, g) = t.canvas(80, 40);
    let pen = t.pen(BLUE, 2.0);
    t.ok("GdipSetPenDashStyle", &[pen, geom::DASH_DASH]);
    let count = t.out();
    t.ok("GdipGetPenDashCount", &[pen, count]);
    assert_eq!(t.u32_at(count), 2);
    // Dash 6, gap 2 along y = 10.
    t.ok("GdipDrawLineI", &[g, pen, 0, 10, 80, 10]);
    assert_eq!(t.pixel(bmp, 2, 10), BLUE);
    assert_eq!(t.pixel(bmp, 7, 10), 0, "a gap");
    assert_eq!(t.pixel(bmp, 9, 10), BLUE);
    // A custom pattern.
    let dashes = t.out();
    for (i, v) in [1.0f32, 3.0].iter().enumerate() {
        write_f32(&mut t.m, u64::from(dashes + 4 * i as u32), *v);
    }
    t.ok("GdipSetPenDashArray", &[pen, dashes, 2]);
    let style = t.out();
    t.ok("GdipGetPenDashStyle", &[pen, style]);
    assert_eq!(t.u32_at(style), geom::DASH_CUSTOM);
    // Square caps reach half the width past the ends.
    let capped = t.pen(RED, 6.0);
    t.ok("GdipSetPenLineCap197819", &[capped, geom::CAP_SQUARE, geom::CAP_SQUARE, 0]);
    t.ok("GdipDrawLineI", &[g, capped, 20, 30, 40, 30]);
    assert_eq!(t.pixel(bmp, 18, 30), RED);
    assert_eq!(t.pixel(bmp, 16, 30), 0);
    let join = t.out();
    t.ok("GdipSetPenLineJoin", &[capped, geom::JOIN_ROUND]);
    t.ok("GdipGetPenLineJoin", &[capped, join]);
    assert_eq!(t.u32_at(join), geom::JOIN_ROUND);
}

#[test]
fn ellipses_pies_and_arcs_are_curves() {
    let mut t = T::new();
    let (bmp, g) = t.canvas(100, 100);
    let red = t.solid(RED);
    t.ok("GdipFillEllipseI", &[g, red, 0, 0, 100, 100]);
    assert_eq!(t.pixel(bmp, 50, 50), RED);
    assert_eq!(t.pixel(bmp, 50, 2), RED);
    assert_eq!(t.pixel(bmp, 5, 5), 0, "the corner is outside");
    assert_eq!(t.pixel(bmp, 14, 14), 0);
    assert_eq!(t.pixel(bmp, 16, 16), RED);
    // A pie: the quarter from 0° to 90° (right, then down).
    t.ok("GdipGraphicsClear", &[g, 0]);
    t.ok("GdipFillPieI", &[g, red, 0, 0, 100, 100, f(0.0), f(90.0)]);
    assert_eq!(t.pixel(bmp, 70, 70), RED);
    assert_eq!(t.pixel(bmp, 30, 70), 0);
    assert_eq!(t.pixel(bmp, 70, 30), 0);
    // An arc: only its outline.
    t.ok("GdipGraphicsClear", &[g, 0]);
    let pen = t.pen(BLUE, 1.0);
    t.ok("GdipDrawArcI", &[g, pen, 0, 0, 100, 100, f(180.0), f(90.0)]);
    assert_eq!(t.pixel(bmp, 0, 45), BLUE);
    assert_eq!(t.pixel(bmp, 45, 0), BLUE);
    assert_eq!(t.pixel(bmp, 99, 50), 0, "not the other side");
}

#[test]
fn world_transforms_move_scale_and_turn_drawing() {
    let mut t = T::new();
    let (bmp, g) = t.canvas(100, 100);
    let red = t.solid(RED);
    t.ok("GdipTranslateWorldTransform", &[g, f(50.0), f(10.0), 0]);
    t.ok("GdipScaleWorldTransform", &[g, f(2.0), f(2.0), 0]);
    // (0,0,10,10) scaled then moved: (50,10)-(70,30).
    t.ok("GdipFillRectangleI", &[g, red, 0, 0, 10, 10]);
    assert_eq!(t.pixel(bmp, 50, 10), RED);
    assert_eq!(t.pixel(bmp, 69, 29), RED);
    assert_eq!(t.pixel(bmp, 70, 30), 0);
    // The transform reads back.
    let m = t.make("GdipCreateMatrix", &[]);
    t.ok("GdipGetWorldTransform", &[g, m]);
    let elements = t.out();
    t.ok("GdipGetMatrixElements", &[m, elements]);
    assert_eq!(t.f32_at(elements), 2.0);
    assert_eq!(t.f32_at(elements + 16), 50.0);
    // Rotated a quarter turn about (20, 60): x becomes y.
    t.ok("GdipResetWorldTransform", &[g]);
    t.ok("GdipTranslateWorldTransform", &[g, f(20.0), f(60.0), 0]);
    t.ok("GdipRotateWorldTransform", &[g, f(90.0), 0]);
    let blue = t.solid(BLUE);
    t.ok("GdipFillRectangleI", &[g, blue, 0, 0, 30, 4]);
    assert_eq!(t.pixel(bmp, 18, 80), BLUE, "down the y axis");
    assert_eq!(t.pixel(bmp, 40, 61), 0, "not along x");
    // Device points of world points.
    let pts = t.points(&[(0.0, 0.0), (10.0, 0.0)]);
    t.ok("GdipTransformPoints", &[g, 2, 0, pts, 2]);
    let p = read_points(&mut t.m, u64::from(pts), 2, false);
    assert!((p[1].0 - 20.0).abs() < 1e-4 && (p[1].1 - 70.0).abs() < 1e-4, "{p:?}");
}

#[test]
fn page_units_measure_in_points_inches_and_millimetres() {
    let mut t = T::new();
    let (bmp, g) = t.canvas(120, 120);
    let red = t.solid(RED);
    t.ok("GdipSetPageUnit", &[g, UNIT_POINT]);
    // 72 points: an inch, 96 pixels.
    t.ok("GdipFillRectangle", &[g, red, f(0.0), f(0.0), f(72.0), f(36.0)]);
    assert_eq!(t.pixel(bmp, 95, 47), RED);
    assert_eq!(t.pixel(bmp, 96, 47), 0);
    assert_eq!(t.pixel(bmp, 95, 48), 0);
    t.ok("GdipSetPageUnit", &[g, UNIT_INCH]);
    t.ok("GdipSetPageScale", &[g, f(0.5)]);
    let unit = t.out();
    t.ok("GdipGetPageUnit", &[g, unit]);
    assert_eq!(t.u32_at(unit), UNIT_INCH);
    let blue = t.solid(BLUE);
    // An inch at half scale: 48 pixels.
    t.ok("GdipFillRectangle", &[g, blue, f(0.0), f(1.0), f(1.0), f(0.25)]);
    assert_eq!(t.pixel(bmp, 47, 50), BLUE);
    assert_eq!(t.pixel(bmp, 48, 50), 0);
    assert_eq!(t.call("GdipSetPageUnit", &[g, UNIT_WORLD]), INVALID_PARAMETER);
}

#[test]
fn clipping_keeps_drawing_inside_the_clip() {
    let mut t = T::new();
    let (bmp, g) = t.canvas(50, 50);
    let red = t.solid(RED);
    t.ok("GdipSetClipRectI", &[g, 10, 10, 20, 20, region::REPLACE]);
    t.ok("GdipSetClipRectI", &[g, 15, 15, 5, 5, region::EXCLUDE]);
    t.ok("GdipFillRectangleI", &[g, red, 0, 0, 50, 50]);
    assert_eq!(t.pixel(bmp, 10, 10), RED);
    assert_eq!(t.pixel(bmp, 29, 29), RED);
    assert_eq!(t.pixel(bmp, 9, 10), 0);
    assert_eq!(t.pixel(bmp, 17, 17), 0, "the hole");
    let bounds = t.out();
    t.ok("GdipGetClipBounds", &[g, bounds]);
    assert_eq!(read_rect(&mut t.m, u64::from(bounds), false), RectF::new(10.0, 10.0, 20.0, 20.0));
    let empty = t.out();
    t.ok("GdipIsClipEmpty", &[g, empty]);
    assert_eq!(t.u32_at(empty), 0);
    // A clip set under a transform is in device space: it stays put when
    // the transform changes.
    t.ok("GdipResetClip", &[g]);
    t.ok("GdipGraphicsClear", &[g, 0]);
    t.ok("GdipTranslateWorldTransform", &[g, f(20.0), f(0.0), 0]);
    t.ok("GdipSetClipRectI", &[g, 0, 0, 10, 10, region::REPLACE]);
    t.ok("GdipResetWorldTransform", &[g]);
    t.ok("GdipFillRectangleI", &[g, red, 0, 0, 50, 50]);
    assert_eq!(t.pixel(bmp, 25, 5), RED);
    assert_eq!(t.pixel(bmp, 5, 5), 0);
    // A path as the clip: a circle.
    t.ok("GdipGraphicsClear", &[g, 0]);
    let path = t.make("GdipCreatePath", &[0]);
    t.ok("GdipAddPathEllipseI", &[path, 0, 0, 50, 50]);
    t.ok("GdipSetClipPath", &[g, path, region::REPLACE]);
    t.ok("GdipFillRectangleI", &[g, red, 0, 0, 50, 50]);
    assert_eq!(t.pixel(bmp, 25, 25), RED);
    assert_eq!(t.pixel(bmp, 2, 2), 0);
    // Saved and restored with the graphics state.
    let state = t.out();
    t.ok("GdipSaveGraphics", &[g, state]);
    let id = t.u32_at(state);
    t.ok("GdipResetClip", &[g]);
    t.ok("GdipRestoreGraphics", &[g, id]);
    let infinite = t.make("GdipCreateRegion", &[]);
    t.ok("GdipGetClip", &[g, infinite]);
    let result = t.out();
    t.ok("GdipIsInfiniteRegion", &[infinite, g, result]);
    assert_eq!(t.u32_at(result), 0, "the circle came back");
}

#[test]
fn gradient_hatch_and_texture_brushes_paint_patterns() {
    let mut t = T::new();
    let (bmp, g) = t.canvas(100, 40);
    // Black to white across 100 pixels.
    let rect = t.rect(0.0, 0.0, 100.0, 40.0);
    let gradient = t.make("GdipCreateLineBrushFromRect", &[rect, 0xFF00_0000, WHITE, 0, paint::WRAP_TILE]);
    t.ok("GdipFillRectangleI", &[g, gradient, 0, 0, 100, 10]);
    let mid = t.pixel(bmp, 49, 5) & 0xFF;
    assert!((124..=130).contains(&mid), "{mid}");
    assert!(t.pixel(bmp, 0, 5) & 0xFF < 4);
    assert!(t.pixel(bmp, 99, 5) & 0xFF > 250);
    let kind = t.out();
    t.ok("GdipGetBrushType", &[gradient, kind]);
    assert_eq!(t.u32_at(kind), 4);
    // Preset colours: red, green, blue.
    let colors = t.out();
    let _ = t.m.write_bytes(colors, &[RED.to_le_bytes(), 0xFF00_FF00u32.to_le_bytes(), BLUE.to_le_bytes()].concat());
    let positions = t.out();
    for (i, p) in [0.0f32, 0.5, 1.0].iter().enumerate() {
        write_f32(&mut t.m, u64::from(positions + 4 * i as u32), *p);
    }
    t.ok("GdipSetLinePresetBlend", &[gradient, colors, positions, 3]);
    t.ok("GdipFillRectangleI", &[g, gradient, 0, 10, 100, 10]);
    assert_eq!(t.pixel(bmp, 0, 15), RED);
    assert!(t.pixel(bmp, 50, 15) >> 8 & 0xFF > 250, "green in the middle");
    // A cross hatch.
    let hatch = t.make("GdipCreateHatchBrush", &[4, 0xFF00_0000, WHITE]);
    t.ok("GdipFillRectangleI", &[g, hatch, 0, 20, 16, 8]);
    assert_eq!(t.pixel(bmp, 0, 21), 0xFF00_0000);
    assert_eq!(t.pixel(bmp, 3, 23), 0xFF00_0000);
    assert_eq!(t.pixel(bmp, 3, 21), WHITE);
    // A texture: a 2x1 red-blue image, tiled.
    let tile = t.make("GdipCreateBitmapFromScan0", &[2, 1, 0, image::FORMAT_32BPP_ARGB, 0]);
    t.ok("GdipBitmapSetPixel", &[tile, 0, 0, RED]);
    t.ok("GdipBitmapSetPixel", &[tile, 1, 0, BLUE]);
    let texture = t.make("GdipCreateTexture", &[tile, paint::WRAP_TILE]);
    t.ok("GdipFillRectangleI", &[g, texture, 40, 30, 10, 10]);
    assert_eq!(t.pixel(bmp, 40, 35), RED);
    assert_eq!(t.pixel(bmp, 41, 35), BLUE);
    assert_eq!(t.pixel(bmp, 42, 35), RED);
}

#[test]
fn paths_keep_gdiplus_points_and_fill_by_their_rule() {
    let mut t = T::new();
    let path = t.make("GdipCreatePath", &[0]);
    t.ok("GdipAddPathLineI", &[path, 0, 0, 10, 0]);
    t.ok("GdipAddPathBezier", &[path, f(10.0), f(0.0), f(20.0), f(0.0), f(20.0), f(10.0), f(10.0), f(10.0)]);
    t.ok("GdipClosePathFigure", &[path]);
    let count = t.out();
    t.ok("GdipGetPointCount", &[path, count]);
    assert_eq!(t.u32_at(count), 5, "the bezier joins on: its start is the line's end");
    let types = t.out();
    t.ok("GdipGetPathTypes", &[path, types, 5]);
    assert_eq!(t.m.read_bytes(types, 5).unwrap(), [0, 1, 3, 3, 3 | 0x80]);
    let bounds = t.out();
    t.ok("GdipGetPathWorldBounds", &[path, bounds, 0, 0]);
    let b = read_rect(&mut t.m, u64::from(bounds), false);
    assert_eq!(b, RectF::new(0.0, 0.0, 20.0, 10.0), "the control points count");
    // Two nested squares: alternate leaves the middle, winding fills it.
    let (bmp, g) = t.canvas(30, 30);
    let squares = t.make("GdipCreatePath", &[0]);
    t.ok("GdipAddPathRectangleI", &[squares, 0, 0, 30, 30]);
    t.ok("GdipAddPathRectangleI", &[squares, 10, 10, 10, 10]);
    let red = t.solid(RED);
    t.ok("GdipFillPath", &[g, red, squares]);
    assert_eq!(t.pixel(bmp, 15, 15), 0);
    assert_eq!(t.pixel(bmp, 5, 5), RED);
    t.ok("GdipSetPathFillMode", &[squares, 1]);
    t.ok("GdipFillPath", &[g, red, squares]);
    assert_eq!(t.pixel(bmp, 15, 15), RED);
    let inside = t.out();
    t.ok("GdipIsVisiblePathPointI", &[squares, 15, 15, 0, inside]);
    assert_eq!(t.u32_at(inside), 1);
    // Widening by a pen gives the outline's area.
    let line = t.make("GdipCreatePath", &[0]);
    t.ok("GdipAddPathLineI", &[line, 0, 0, 100, 0]);
    let pen = t.pen(RED, 10.0);
    t.ok("GdipWidenPath", &[line, pen, 0, f(0.25)]);
    t.ok("GdipIsVisiblePathPointI", &[line, 50, 4, 0, inside]);
    assert_eq!(t.u32_at(inside), 1);
    t.ok("GdipIsVisiblePathPointI", &[line, 50, 6, 0, inside]);
    assert_eq!(t.u32_at(inside), 0);
    // Flattening turns the curves into lines.
    let ellipse = t.make("GdipCreatePath", &[0]);
    t.ok("GdipAddPathEllipseI", &[ellipse, 0, 0, 100, 100]);
    t.ok("GdipFlattenPath", &[ellipse, 0, f(0.25)]);
    t.ok("GdipGetPointCount", &[ellipse, count]);
    let n = t.u32_at(count);
    t.ok("GdipGetPathTypes", &[ellipse, types, n]);
    let kinds = t.m.read_bytes(types, n as usize).unwrap();
    assert!(n > 13 && kinds[1..].iter().all(|k| k & 7 == 1), "{n}");
}

#[test]
fn regions_combine_and_answer_questions() {
    let mut t = T::new();
    let r1 = t.rect(0.0, 0.0, 10.0, 10.0);
    let region = t.make("GdipCreateRegionRect", &[r1]);
    let r2 = t.rect(20.0, 0.0, 10.0, 10.0);
    t.ok("GdipCombineRegionRect", &[region, r2, region::UNION]);
    let result = t.out();
    t.ok("GdipIsVisibleRegionPointI", &[region, 25, 5, 0, result]);
    assert_eq!(t.u32_at(result), 1);
    t.ok("GdipIsVisibleRegionPointI", &[region, 15, 5, 0, result]);
    assert_eq!(t.u32_at(result), 0);
    let bounds = t.out();
    t.ok("GdipGetRegionBounds", &[region, 0, bounds]);
    assert_eq!(read_rect(&mut t.m, u64::from(bounds), false), RectF::new(0.0, 0.0, 30.0, 10.0));
    let count = t.out();
    t.ok("GdipGetRegionScansCount", &[region, count, 0]);
    assert_eq!(t.u32_at(count), 2);
    let scans = t.out();
    t.ok("GdipGetRegionScansI", &[region, scans, count, 0]);
    assert_eq!(read_rect(&mut t.m, u64::from(scans + 16), true), RectF::new(20.0, 0.0, 10.0, 10.0));
    t.ok("GdipTranslateRegionI", &[region, 5, 0]);
    t.ok("GdipIsVisibleRegionPointI", &[region, 2, 5, 0, result]);
    assert_eq!(t.u32_at(result), 0);
    // An HRGN of it.
    let hrgn = t.out();
    t.ok("GdipGetRegionHRgn", &[region, 0, hrgn]);
    let handle = t.u32_at(hrgn);
    assert!(matches!(t.ctx.shared.borrow().gdi.objects.get(&handle), Some(crate::win32::gdi::GdiObject::Region(r)) if r.rects.len() == 2));
    // Equal regions.
    let other = t.make("GdipCloneRegion", &[region]);
    t.ok("GdipIsEqualRegion", &[region, other, 0, result]);
    assert_eq!(t.u32_at(result), 1);
    t.ok("GdipSetEmpty", &[other]);
    t.ok("GdipIsEmptyRegion", &[other, 0, result]);
    assert_eq!(t.u32_at(result), 1);
    // Filling a region.
    let (bmp, g) = t.canvas(40, 10);
    let red = t.solid(RED);
    t.ok("GdipFillRegion", &[g, red, region]);
    assert_eq!(t.pixel(bmp, 7, 5), RED);
    assert_eq!(t.pixel(bmp, 17, 5), 0);
    assert_eq!(t.pixel(bmp, 27, 5), RED);
}

#[test]
fn matrices_compose_invert_and_transform_points() {
    let mut t = T::new();
    let m = t.make("GdipCreateMatrix2", &[f(2.0), f(0.0), f(0.0), f(4.0), f(10.0), f(20.0)]);
    let pts = t.points(&[(1.0, 1.0)]);
    t.ok("GdipTransformMatrixPoints", &[m, pts, 1]);
    assert_eq!(read_points(&mut t.m, u64::from(pts), 1, false), [(12.0, 24.0)]);
    t.ok("GdipVectorTransformMatrixPoints", &[m, pts, 1]);
    assert_eq!(read_points(&mut t.m, u64::from(pts), 1, false), [(24.0, 96.0)]);
    let copy = t.make("GdipCloneMatrix", &[m]);
    t.ok("GdipInvertMatrix", &[copy]);
    t.ok("GdipMultiplyMatrix", &[copy, m, 1]);
    let result = t.out();
    t.ok("GdipIsMatrixIdentity", &[copy, result]);
    assert_eq!(t.u32_at(result), 1);
    let singular = t.make("GdipCreateMatrix2", &[0, 0, 0, 0, 0, 0]);
    assert_eq!(t.call("GdipInvertMatrix", &[singular]), INVALID_PARAMETER);
    // A rectangle onto a parallelogram.
    let rect = t.rect(0.0, 0.0, 10.0, 10.0);
    let corners = t.points(&[(100.0, 100.0), (120.0, 100.0), (100.0, 110.0)]);
    let mapped = t.make("GdipCreateMatrix3", &[rect, corners]);
    let p = t.points(&[(10.0, 10.0)]);
    t.ok("GdipTransformMatrixPoints", &[mapped, p, 1]);
    assert_eq!(read_points(&mut t.m, u64::from(p), 1, false), [(120.0, 110.0)]);
}

#[test]
fn bitmaps_lock_unlock_and_keep_their_format() {
    let mut t = T::new();
    let bmp = t.make("GdipCreateBitmapFromScan0", &[4, 2, 0, image::FORMAT_24BPP_RGB, 0]);
    let format = t.out();
    t.ok("GdipGetImagePixelFormat", &[bmp, format]);
    assert_eq!(t.u32_at(format), image::FORMAT_24BPP_RGB);
    assert_eq!(t.pixel(bmp, 0, 0), 0xFF00_0000, "opaque black");
    // Lock for writing as 32bpp ARGB, write, unlock.
    let data = t.out();
    t.ok("GdipBitmapLockBits", &[bmp, 0, 3, image::FORMAT_32BPP_ARGB, data]);
    assert_eq!(t.u32_at(data), 4);
    assert_eq!(t.u32_at(data + 8), 16, "stride");
    let scan0 = t.u32_at(data + 16);
    assert_eq!(t.call("GdipBitmapLockBits", &[bmp, 0, 1, image::FORMAT_32BPP_ARGB, data]), WRONG_STATE);
    let _ = t.m.write_u32(scan0 + 16 + 4, 0x8012_3456);
    t.ok("GdipBitmapUnlockBits", &[bmp, data]);
    assert_eq!(t.pixel(bmp, 1, 1), 0xFF12_3456, "no alpha in 24bpp");
    // A rectangle of it, read as 24-bit rows.
    let rect = t.out();
    write_points(&mut t.m, u64::from(rect), &[(1.0, 1.0), (2.0, 1.0)], true);
    t.ok("GdipBitmapLockBits", &[bmp, rect, 1, image::FORMAT_24BPP_RGB, data]);
    let scan0 = t.u32_at(data + 16);
    assert_eq!(t.m.read_bytes(scan0, 3).unwrap(), [0x56, 0x34, 0x12]);
    t.ok("GdipBitmapUnlockBits", &[bmp, data]);
    // A bitmap over the program's own memory follows it.
    let memory = t.out();
    let _ = t.m.write_u32(memory, 0xFF00_FF00);
    let shared = t.make("GdipCreateBitmapFromScan0", &[1, 1, 4, image::FORMAT_32BPP_ARGB, memory]);
    assert_eq!(t.pixel(shared, 0, 0), 0xFF00_FF00);
    let _ = t.m.write_u32(memory, 0xFF00_00FF);
    assert_eq!(t.pixel(shared, 0, 0), 0xFF00_00FF);
    let g = t.make("GdipGetImageGraphicsContext", &[shared]);
    let red = t.solid(RED);
    t.ok("GdipFillRectangleI", &[g, red, 0, 0, 1, 1]);
    assert_eq!(t.u32_at(memory), RED, "drawing lands in its memory");
}

#[test]
fn images_draw_scaled_cropped_and_through_attributes() {
    let mut t = T::new();
    // A 2x2 image: red, blue / white, black.
    let src = t.make("GdipCreateBitmapFromScan0", &[2, 2, 0, image::FORMAT_32BPP_ARGB, 0]);
    for (x, y, c) in [(0, 0, RED), (1, 0, BLUE), (0, 1, WHITE), (1, 1, 0xFF00_0000)] {
        t.ok("GdipBitmapSetPixel", &[src, x, y, c]);
    }
    let (bmp, g) = t.canvas(40, 40);
    // At its own size.
    t.ok("GdipDrawImageI", &[g, src, 30, 30]);
    assert_eq!(t.pixel(bmp, 30, 30), RED);
    assert_eq!(t.pixel(bmp, 31, 31), 0xFF00_0000);
    assert_eq!(t.pixel(bmp, 32, 30), 0);
    // Ten times, nearest neighbour: blocks.
    t.ok("GdipSetInterpolationMode", &[g, 5]);
    t.ok("GdipDrawImageRectI", &[g, src, 0, 0, 20, 20]);
    assert_eq!(t.pixel(bmp, 9, 9), RED);
    assert_eq!(t.pixel(bmp, 10, 9), BLUE);
    assert_eq!(t.pixel(bmp, 5, 15), WHITE);
    // Bilinear: the middle mixes.
    t.ok("GdipSetInterpolationMode", &[g, 3]);
    t.ok("GdipDrawImageRectI", &[g, src, 0, 0, 20, 20]);
    let mid = t.pixel(bmp, 10, 4);
    assert!(mid >> 16 & 0xFF > 0x40 && mid & 0xFF > 0x40, "{mid:08x}");
    assert_eq!(t.pixel(bmp, 0, 0), RED, "corners stay");
    // One source pixel (blue) onto a rectangle.
    t.ok("GdipDrawImageRectRectI", &[g, src, 20, 0, 4, 4, 1, 0, 1, 1, UNIT_PIXEL, 0, 0, 0]);
    assert_eq!(t.pixel(bmp, 22, 2), BLUE);
    // A colour matrix that swaps red and blue.
    let attrs = t.make("GdipCreateImageAttributes", &[]);
    let matrix = t.out();
    let mut m = [0f32; 25];
    m[2] = 1.0; // red into blue
    m[5 + 1] = 1.0;
    m[10] = 1.0; // blue into red
    m[15 + 3] = 1.0;
    m[24] = 1.0;
    for (i, v) in m.iter().enumerate() {
        write_f32(&mut t.m, u64::from(matrix + 4 * i as u32), *v);
    }
    t.ok("GdipSetImageAttributesColorMatrix", &[attrs, 0, 1, matrix, 0, 0]);
    t.ok("GdipDrawImageRectRectI", &[g, src, 20, 10, 2, 2, 0, 0, 2, 2, UNIT_PIXEL, attrs, 0, 0]);
    assert_eq!(t.pixel(bmp, 20, 10), BLUE);
    assert_eq!(t.pixel(bmp, 21, 10), RED);
    // A colour key: white goes.
    t.ok("GdipSetImageAttributesColorKeys", &[attrs, 0, 1, WHITE, WHITE]);
    t.ok("GdipGraphicsClear", &[g, 0]);
    t.ok("GdipDrawImageRectRectI", &[g, src, 0, 0, 2, 2, 0, 0, 2, 2, UNIT_PIXEL, attrs, 0, 0]);
    assert_eq!(t.pixel(bmp, 0, 1), 0);
    // Turned and flipped.
    t.ok("GdipImageRotateFlip", &[src, 1]);
    assert_eq!(t.pixel(src, 1, 0), RED, "a quarter turn clockwise: top-left to top-right");
    assert_eq!(t.pixel(src, 0, 0), WHITE);
    let part = t.make("GdipCloneBitmapAreaI", &[1, 0, 1, 2, image::FORMAT_32BPP_ARGB, src]);
    let width = t.out();
    t.ok("GdipGetImageWidth", &[part, width]);
    assert_eq!(t.u32_at(width), 1);
    assert_eq!(t.pixel(part, 0, 0), RED);
}

#[test]
fn images_save_as_png_and_bmp_and_list_their_codecs() {
    let mut t = T::new();
    let (count, size) = (t.out(), t.out());
    t.ok("GdipGetImageEncodersSize", &[count, size]);
    assert_eq!(t.u32_at(count), 5);
    let (n, bytes) = (t.u32_at(count), t.u32_at(size));
    let buffer = 0x20_0000;
    assert_eq!(t.call("GdipGetImageEncoders", &[n, bytes - 1, buffer]), GENERIC_ERROR);
    t.ok("GdipGetImageEncoders", &[n, bytes, buffer]);
    assert_eq!(t.m.read_bytes(buffer + 4 * 76, 16).unwrap(), image::CLSID_PNG);
    let mime = t.u32_at(buffer + 4 * 76 + 48);
    assert_eq!(read_wide(&mut t.m, mime), "image/png");
    t.ok("GdipGetImageDecodersSize", &[count, size]);
    assert_eq!(t.u32_at(count), 7);
    // An image's raw format and flags.
    let bmp = t.make("GdipCreateBitmapFromScan0", &[1, 1, 0, image::FORMAT_32BPP_ARGB, 0]);
    let raw = t.out();
    t.ok("GdipGetImageRawFormat", &[bmp, raw]);
    assert_eq!(t.m.read_bytes(raw, 16).unwrap(), image::RAW_MEMORY_BMP);
    let flags = t.out();
    t.ok("GdipGetImageFlags", &[bmp, flags]);
    assert_eq!(t.u32_at(flags) & 2, 2, "has alpha");
    let png = image::encode_png(&Bitmap::new(1, 1, image::FORMAT_24BPP_RGB, vec![RED]));
    let decoded = image::decode(&png).unwrap();
    assert_eq!(decoded.raw_format, image::RAW_PNG);
}

#[test]
fn hbitmaps_and_icons_go_both_ways() {
    let mut t = T::new();
    let bmp = t.make("GdipCreateBitmapFromScan0", &[2, 1, 0, image::FORMAT_32BPP_ARGB, 0]);
    t.ok("GdipBitmapSetPixel", &[bmp, 0, 0, RED]);
    t.ok("GdipBitmapSetPixel", &[bmp, 1, 0, 0x8000_00FF]);
    // Over a white background, blended.
    let hbm = t.out();
    t.ok("GdipCreateHBITMAPFromBitmap", &[bmp, hbm, WHITE]);
    let handle = t.u32_at(hbm);
    let surface = crate::win32::gdi::bitmap_pixels(&t.ctx, &mut t.m, handle).unwrap();
    assert_eq!(surface.pixels, [0xFF_0000, 0x7F_7FFF]);
    let back = t.make("GdipCreateBitmapFromHBITMAP", &[handle, 0]);
    assert_eq!(t.pixel(back, 0, 0), RED);
    let icon = t.make("GdipCreateHICONFromBitmap", &[bmp]);
    let from_icon = t.make("GdipCreateBitmapFromHICON", &[icon]);
    assert_eq!(t.pixel(from_icon, 0, 0), RED);
    assert_eq!(t.pixel(from_icon, 1, 0), 0xFF00_00FF, "half alpha: shown");
    assert_eq!(t.call("GdipDisposeImage", &[bmp]), OK);
    assert_eq!(t.call("GdipDisposeImage", &[bmp]), INVALID_PARAMETER);
}

/// Drawing on a DC with a DIB section, of which each call reads and writes
/// back the box it told (#2997; the tests' GDI checks that it kept to it),
/// leaves the picture a bitmap gets.
#[test]
fn graphics_on_a_section_draw_what_they_do_on_a_bitmap() {
    let mut t = T::new();
    let (header, out) = (t.out(), t.out());
    let bytes: Vec<u8> = [40u32, 60, 50, 0x18_0001, 0, 0, 0, 0, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = t.m.write_bytes(header, &bytes);
    let dcs = [0, 1].map(|_| gdi(&t.ctx, &mut t.m, "GDI32.dll", "CreateCompatibleDC", &[0]));
    let section = gdi(&t.ctx, &mut t.m, "GDI32.dll", "CreateDIBSection", &[dcs[0], header, 0, out, 0, 0]);
    let bitmap = crate::win32::gdi::insert_bitmap(&t.ctx, gfx::Surface::new(60, 50, 24));
    let (image, ig) = t.canvas(8, 8);
    t.ok("GdipGraphicsClear", &[ig, RED]);
    let (blue, points) = (t.solid(BLUE), t.points(&[(10.0, 40.0), (14.0, 12.0), (18.0, 40.0)]));
    for (dc, picture) in dcs.into_iter().zip([section, bitmap]) {
        gdi(&t.ctx, &mut t.m, "GDI32.dll", "SelectObject", &[dc, picture]);
        let g = t.make("GdipCreateFromHDC", &[dc]);
        t.ok("GdipGraphicsClear", &[g, WHITE]);
        t.ok("GdipSetSmoothingMode", &[g, 4]);
        // A sharp corner's mitre, far past the points.
        let pen = t.pen(RED, 4.0);
        t.ok("GdipDrawLines", &[g, pen, points, 3]);
        t.ok("GdipFillEllipse", &[g, blue, f(30.0), f(5.0), f(14.0), f(9.0)]);
        // A turned image, in part outside.
        t.ok("GdipRotateWorldTransform", &[g, f(30.0), 0]);
        t.ok("GdipDrawImageRect", &[g, image, f(45.0), f(-20.0), f(21.0), f(13.0)]);
        t.ok("GdipDeleteGraphics", &[g]);
    }
    let [got, expected] = [section, bitmap].map(|picture| crate::win32::gdi::bitmap_pixels(&t.ctx, &mut t.m, picture).unwrap().pixels);
    assert!(got == expected);
    assert!([0xFF_0000, 0x00_00FF, 0xFF_FFFF].iter().all(|colour| got.contains(colour)));
}

#[test]
fn graphics_on_a_memory_dc_draw_into_its_bitmap() {
    let mut t = T::new();
    let dc = gdi(&t.ctx, &mut t.m, "GDI32.dll", "CreateCompatibleDC", &[0]);
    let bitmap = crate::win32::gdi::insert_bitmap(&t.ctx, gfx::Surface::new(20, 20, 32));
    gdi(&t.ctx, &mut t.m, "GDI32.dll", "SelectObject", &[dc, bitmap]);
    let g = t.make("GdipCreateFromHDC", &[dc]);
    t.ok("GdipGraphicsClear", &[g, WHITE]);
    let red = t.solid(RED);
    t.ok("GdipFillRectangleI", &[g, red, 5, 5, 10, 10]);
    let surface = crate::win32::gdi::bitmap_pixels(&t.ctx, &mut t.m, bitmap).unwrap();
    assert_eq!(surface.pixels[7 * 20 + 7], 0xFF_0000);
    assert_eq!(surface.pixels[2 * 20 + 2], 0xFF_FFFF);
    let bounds = t.out();
    t.ok("GdipGetVisibleClipBoundsI", &[g, bounds]);
    assert_eq!(read_rect(&mut t.m, u64::from(bounds), true), RectF::new(0.0, 0.0, 20.0, 20.0));
    let hdc = t.out();
    t.ok("GdipGetDC", &[g, hdc]);
    assert_eq!(t.u32_at(hdc), dc);
    t.ok("GdipDeleteGraphics", &[g]);
    // An image's graphics hands out a DC whose drawing comes back.
    let (img, ig) = t.canvas(4, 4);
    t.ok("GdipGetDC", &[ig, hdc]);
    let idc = t.u32_at(hdc);
    let brush = gdi(&t.ctx, &mut t.m, "GDI32.dll", "CreateSolidBrush", &[0x00FF_0000]);
    let rect = t.out();
    let _ = t.m.write_bytes(rect, &[0u32, 0, 2, 2].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    gdi(&t.ctx, &mut t.m, "USER32.dll", "FillRect", &[idc, rect, brush]);
    t.ok("GdipReleaseDC", &[ig, idc]);
    assert_eq!(t.pixel(img, 1, 1), BLUE);
    assert_eq!(t.pixel(img, 3, 3), 0);
}

#[test]
fn text_draws_inside_its_measured_box() {
    let mut t = T::new();
    let name = t.text("Arial");
    let family = t.make("GdipCreateFontFamilyFromName", &[name, 0]);
    let font = t.make("GdipCreateFont", &[family, f(20.0), 0, UNIT_PIXEL]);
    let (bmp, g) = t.canvas(200, 60);
    let s = t.text("Hello");
    let layout = t.rect(10.0, 10.0, 0.0, 0.0);
    let (box_, fitted, lines) = (t.out(), t.out(), t.out());
    t.ok("GdipMeasureString", &[g, s, 5, font, layout, 0, box_, fitted, lines]);
    let b = read_rect(&mut t.m, u64::from(box_), false);
    assert_eq!((t.u32_at(fitted), t.u32_at(lines)), (5, 1));
    assert!(b.x == 10.0 && b.w > 40.0 && b.w < 80.0 && b.h > 20.0 && b.h < 26.0, "{b:?}");
    let black = t.solid(0xFF00_0000);
    t.ok("GdipSetTextRenderingHint", &[g, 4]);
    t.ok("GdipDrawString", &[g, s, u32::MAX, font, layout, 0, black]);
    let mut inside = 0;
    for y in 0..60 {
        for x in 0..200 {
            let p = t.pixel(bmp, x, y);
            if p >> 24 > 0x80 {
                let (x, y) = (x as f32, y as f32);
                assert!(x >= b.x && x < b.right() && y >= b.y && y < b.bottom(), "ink at {x},{y} outside {b:?}");
                inside += 1;
            }
        }
    }
    assert!(inside > 60, "{inside} pixels of ink");
    // Centred in a rectangle, the box is in the middle.
    let format = t.make("GdipCreateStringFormat", &[0, 0]);
    t.ok("GdipSetStringFormatAlign", &[format, text::CENTER]);
    t.ok("GdipSetStringFormatLineAlign", &[format, text::CENTER]);
    let wide_rect = t.rect(0.0, 0.0, 200.0, 60.0);
    t.ok("GdipMeasureString", &[g, s, 5, font, wide_rect, format, box_, fitted, lines]);
    let c = read_rect(&mut t.m, u64::from(box_), false);
    assert!((c.x + c.w / 2.0 - 100.0).abs() < 0.01 && (c.y + c.h / 2.0 - 30.0).abs() < 0.01, "{c:?}");
    // Character ranges: the second letter's box.
    let ranges = t.out();
    let _ = t.m.write_bytes(ranges, &[1u32.to_le_bytes(), 1u32.to_le_bytes()].concat());
    t.ok("GdipSetStringFormatMeasurableCharacterRanges", &[format, 1, ranges]);
    let region = t.make("GdipCreateRegion", &[]);
    let regions = t.out();
    let _ = t.m.write_u32(regions, region);
    t.ok("GdipMeasureCharacterRanges", &[g, s, 5, font, wide_rect, format, 1, regions]);
    let rb = t.out();
    t.ok("GdipGetRegionBounds", &[region, g, rb]);
    let e = read_rect(&mut t.m, u64::from(rb), false);
    assert!(e.x > c.x && e.right() < c.right() && e.w > 5.0, "{e:?} in {c:?}");
}

#[test]
fn string_formats_have_generic_ones_that_stay() {
    let mut t = T::new();
    let default = t.make("GdipStringFormatGetGenericDefault", &[]);
    let typographic = t.make("GdipStringFormatGetGenericTypographic", &[]);
    assert_ne!(default, typographic);
    assert_eq!(t.make("GdipStringFormatGetGenericDefault", &[]), default);
    let flags = t.out();
    t.ok("GdipGetStringFormatFlags", &[typographic, flags]);
    assert_eq!(t.u32_at(flags), text::NO_CLIP | text::LINE_LIMIT | text::NO_FIT_BLACK_BOX);
    t.ok("GdipDeleteStringFormat", &[default]);
    t.ok("GdipGetStringFormatFlags", &[default, flags]);
    let trimming = t.out();
    t.ok("GdipGetStringFormatTrimming", &[default, trimming]);
    assert_eq!(t.u32_at(trimming), text::TRIM_CHARACTER);
    assert_eq!(t.call("GdipSetStringFormatAlign", &[default, 7]), INVALID_PARAMETER);
}

#[test]
fn path_strings_are_glyph_outlines() {
    let mut t = T::new();
    let name = t.text("Arial");
    let family = t.make("GdipCreateFontFamilyFromName", &[name, 0]);
    let path = t.make("GdipCreatePath", &[0]);
    let s = t.text("I");
    let layout = t.rect(0.0, 0.0, 0.0, 0.0);
    t.ok("GdipAddPathString", &[path, s, 1, family, 0, f(40.0), layout, 0]);
    let count = t.out();
    t.ok("GdipGetPointCount", &[path, count]);
    assert!(t.u32_at(count) >= 4);
    let bounds = t.out();
    t.ok("GdipGetPathWorldBounds", &[path, bounds, 0, 0]);
    let b = read_rect(&mut t.m, u64::from(bounds), false);
    // A capital I: tall and thin, about the cap height.
    assert!(b.h > 25.0 && b.h < 32.0 && b.w < 8.0, "{b:?}");
}

#[test]
fn winforms_gets_gdis_halftone_palette() {
    // Graphics.GetHalftonePalette, as Windows Forms paints a form (#443):
    // an HPALETTE, not a status; no parameters.
    let (ctx, mut m) = x64();
    assert_eq!(arg_count("GdipCreateHalftonePalette"), Some(0));
    let palette = call(&ctx, &mut m, "GdipCreateHalftonePalette", &[]).unwrap().wide.unwrap() as u32;
    assert_ne!(palette, 0);
    let entries = match ctx.shared.borrow().gdi.objects.get(&palette) {
        Some(crate::win32::gdi::GdiObject::Palette(entries)) => entries.len(),
        _ => panic!("not a palette"),
    };
    assert_eq!(entries, 256);
}

#[test]
fn winforms_makes_its_default_font_from_a_logfont() {
    // SystemFonts.MessageBoxFont: Font.FromLogFont, then its name, size,
    // unit and height; ToHfont reads the LOGFONT back. A 64-bit program.
    let (ctx, mut m) = x64();
    let status = |ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]| call(ctx, m, name, args).unwrap().wide.unwrap() as u32;
    let _ = m.write_u32(0x110, 1);
    assert_eq!(status(&ctx, &mut m, "GdiplusStartup", &[0x100, 0x110, 0x120]), OK);
    assert_ne!(m.read_u64(0x100), Some(0), "a token");
    let mut lf = vec![0u8; 92];
    lf[0..4].copy_from_slice(&(-12i32).to_le_bytes());
    lf[16..20].copy_from_slice(&700u32.to_le_bytes());
    for (i, u) in "Segoe UI".encode_utf16().enumerate() {
        lf[28 + i * 2..30 + i * 2].copy_from_slice(&u.to_le_bytes());
    }
    let _ = m.write_bytes(0x200, &lf);
    assert_eq!(status(&ctx, &mut m, "GdipCreateFontFromLogfontW", &[0, 0x200, 0x300]), OK);
    let font = m.read_u64(0x300).unwrap();
    assert_eq!(status(&ctx, &mut m, "GdipGetFontSize", &[font, 0x310]), OK);
    assert_eq!(f32::from_bits(m.read_u32(0x310).unwrap()), 12.0);
    assert_eq!(status(&ctx, &mut m, "GdipGetFontUnit", &[font, 0x314]), OK);
    assert_eq!(m.read_u32(0x314), Some(UNIT_WORLD));
    assert_eq!(status(&ctx, &mut m, "GdipGetFontStyle", &[font, 0x318]), OK);
    assert_eq!(m.read_u32(0x318), Some(1), "bold");
    assert_eq!(status(&ctx, &mut m, "GdipGetFamily", &[font, 0x320]), OK);
    let family = m.read_u64(0x320).unwrap();
    assert_eq!(status(&ctx, &mut m, "GdipGetFamilyName", &[family, 0x400, 0]), OK);
    assert_eq!(read_wide(&mut m, 0x400), "Segoe UI");
    assert_eq!(status(&ctx, &mut m, "GdipGetFontHeight", &[font, 0, 0x330]), OK);
    let height = f32::from_bits(m.read_u32(0x330).unwrap());
    let (em, _, _, spacing) = design_units("Segoe UI");
    assert!((height - 12.0 * spacing as f32 / em as f32).abs() < 0.01, "{height}");
    assert!((11.0..19.0).contains(&height), "{height}");
    assert_eq!(status(&ctx, &mut m, "GdipGetLogFontW", &[font, 0, 0x500]), OK);
    assert_eq!(m.read_u32(0x500), Some((-12i32) as u32));
    assert_eq!(m.read_bytes(0x500 + 28, 16).unwrap(), wide("Segoe UI")[..16]);
    assert_eq!(status(&ctx, &mut m, "GdipDeleteFont", &[font]), OK);
    assert_eq!(status(&ctx, &mut m, "GdipDeleteFont", &[font]), INVALID_PARAMETER, "gone");
}

#[test]
fn a_logfont_of_a_substituted_name_is_the_font_it_stands_for() {
    // The .NET Framework's SystemFonts.DefaultFont: Font.FromHfont of
    // DEFAULT_GUI_FONT, whose LOGFONT names "MS Shell Dlg" 8; GDI+ makes it
    // Microsoft Sans Serif (FontSubstitutes), as on Windows.
    let (ctx, mut m) = x64();
    let status = |ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]| call(ctx, m, name, args).unwrap().wide.unwrap() as u32;
    let _ = m.write_u32(0x110, 1);
    assert_eq!(status(&ctx, &mut m, "GdiplusStartup", &[0x100, 0x110, 0x120]), OK);
    for (name, family) in [("MS Shell Dlg", "Microsoft Sans Serif"), ("MS Shell Dlg 2", "Tahoma"), ("Segoe UI", "Segoe UI")] {
        let mut lf = vec![0u8; 92];
        lf[0..4].copy_from_slice(&(-11i32).to_le_bytes());
        lf[16..20].copy_from_slice(&400u32.to_le_bytes());
        for (i, u) in name.encode_utf16().enumerate() {
            lf[28 + i * 2..30 + i * 2].copy_from_slice(&u.to_le_bytes());
        }
        let _ = m.write_bytes(0x200, &lf);
        assert_eq!(status(&ctx, &mut m, "GdipCreateFontFromLogfontW", &[0, 0x200, 0x300]), OK);
        let font = m.read_u64(0x300).unwrap();
        assert_eq!(status(&ctx, &mut m, "GdipGetFamily", &[font, 0x320]), OK);
        let handle = m.read_u64(0x320).unwrap();
        assert_eq!(status(&ctx, &mut m, "GdipGetFamilyName", &[handle, 0x400, 0]), OK);
        assert_eq!(read_wide(&mut m, 0x400), family, "{name}");
        assert_eq!(status(&ctx, &mut m, "GdipGetFontSize", &[font, 0x310]), OK);
        assert_eq!(f32::from_bits(m.read_u32(0x310).unwrap()), 11.0, "{name}");
    }
}

#[test]
fn a_family_has_the_metrics_of_the_font_standing_for_it() {
    let (em, ascent, descent, spacing) = design_units("No Such Family");
    assert_eq!((em, ascent, descent), (api::EM, api::ASCENT, api::DESCENT));
    assert_eq!(spacing, api::ASCENT + api::DESCENT);
    let db = crate::win32::fonts::db();
    if db.family_index("Carlito").is_some() {
        let (em, ascent, descent, _) = design_units("Calibri");
        assert_eq!((em, ascent, descent), (2048, 1950, 550));
    }
}

/// A 64-bit program's memory with XMM (or S) registers.
struct Regs {
    inner: Sparse,
    xmm: [f32; 8],
    arm64: bool,
}

impl GuestMemory for Regs {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.inner.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.inner.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn is_arm64(&self) -> bool {
        self.arm64
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.xmm.get(index).copied().unwrap_or(0.0).to_bits() as u64
    }
}

#[test]
fn x64_floats_come_from_xmm_by_position_and_from_the_stack_after() {
    let (ctx, inner) = x64();
    let mut m = Regs { inner, xmm: [0.0; 8], arm64: false };
    let c = |ctx: &ApiContext, m: &mut Regs, name: &str, args: &[u64]| call(ctx, m, name, args).unwrap().wide.unwrap() as u32;
    assert_eq!(c(&ctx, &mut m, "GdipCreateBitmapFromScan0", &[20, 20, 0, image::FORMAT_32BPP_ARGB as u64, 0, 0x100]), OK);
    let bmp = m.read_u64(0x100).unwrap();
    assert_eq!(c(&ctx, &mut m, "GdipGetImageGraphicsContext", &[bmp, 0x108]), OK);
    let g = m.read_u64(0x108).unwrap();
    assert_eq!(c(&ctx, &mut m, "GdipCreateSolidFill", &[RED as u64, 0x110]), OK);
    let brush = m.read_u64(0x110).unwrap();
    // GdipFillRectangle(g, brush, x, y, width, height): x in XMM2, y in
    // XMM3, width and height on the stack.
    m.xmm[2] = 5.0;
    m.xmm[3] = 6.0;
    assert_eq!(c(&ctx, &mut m, "GdipFillRectangle", &[g, brush, 0, 0, 4.0f32.to_bits() as u64, 3.0f32.to_bits() as u64]), OK);
    let px = |ctx: &ApiContext, m: &mut Regs, x: u64, y: u64| {
        assert_eq!(c(ctx, m, "GdipBitmapGetPixel", &[bmp, x, y, 0x120]), OK);
        m.read_u32(0x120).unwrap()
    };
    assert_eq!(px(&ctx, &mut m, 5, 6), RED);
    assert_eq!(px(&ctx, &mut m, 8, 8), RED);
    assert_eq!(px(&ctx, &mut m, 9, 8), 0);
    assert_eq!(px(&ctx, &mut m, 8, 9), 0);
    // ARM64: GdipCreatePen1(colour X0, width S0, unit X1, &pen X2).
    m.arm64 = true;
    m.xmm[0] = 7.0;
    assert_eq!(c(&ctx, &mut m, "GdipCreatePen1", &[BLUE as u64, UNIT_PIXEL as u64, 0x130]), OK);
    let pen = m.read_u64(0x130).unwrap();
    assert_eq!(c(&ctx, &mut m, "GdipGetPenWidth", &[pen, 0x138]), OK);
    assert_eq!(f32::from_bits(m.read_u32(0x138).unwrap()), 7.0);
    // GdipCreateFont(family X0, em S0, style X1, unit X2, &font X3).
    let _ = m.write_bytes(0x200, &wide("Arial"));
    assert_eq!(c(&ctx, &mut m, "GdipCreateFontFamilyFromName", &[0x200, 0, 0x210]), OK);
    let family = m.read_u64(0x210).unwrap();
    m.xmm[0] = 14.0;
    assert_eq!(c(&ctx, &mut m, "GdipCreateFont", &[family, 1, UNIT_POINT as u64, 0x220]), OK);
    let font = m.read_u64(0x220).unwrap();
    assert_eq!(c(&ctx, &mut m, "GdipGetFontSize", &[font, 0x228]), OK);
    assert_eq!(f32::from_bits(m.read_u32(0x228).unwrap()), 14.0);
    assert_eq!(c(&ctx, &mut m, "GdipGetFontStyle", &[font, 0x22C]), OK);
    assert_eq!(m.read_u32(0x22C), Some(1));
}

// ── Frames, properties, encoder parameters, metafiles (#169) ──

const GREEN: u32 = 0xFF00_FF00;

/// A 4x4 picture of one colour.
fn plain(argb: u32) -> Bitmap {
    Bitmap::new(4, 4, image::FORMAT_32BPP_ARGB, vec![argb; 16])
}

#[test]
fn pages_and_properties_through_the_flat_api() {
    let mut t = T::new();
    // A two-page TIFF: page 1 red, page 2 blue.
    let (red, blue) = (plain(RED), plain(BLUE));
    let tif = image::decode(&tiff::encode(&[&red, &blue], true)).unwrap();
    let h = add(&t.ctx, Object::Image(tif));
    let dim = t.out();
    t.ok("GdipImageGetFrameDimensionsList", &[h, dim, 1]);
    assert_eq!(t.m.read_bytes(dim, 16).unwrap(), image::FRAME_PAGE);
    let count = t.out();
    t.ok("GdipImageGetFrameCount", &[h, dim, count]);
    assert_eq!(t.u32_at(count), 2);
    let other = t.out();
    let _ = t.m.write_bytes(other, &gif::FRAME_TIME);
    assert_eq!(t.call("GdipImageGetFrameCount", &[h, other, count]), INVALID_PARAMETER, "not its dimension");
    assert_eq!(t.pixel(h, 1, 1), RED);
    t.ok("GdipImageSelectActiveFrame", &[h, dim, 1]);
    assert_eq!(t.pixel(h, 1, 1), BLUE);
    assert_eq!(t.call("GdipImageSelectActiveFrame", &[h, dim, 2]), INVALID_PARAMETER);
    t.ok("GdipImageSelectActiveFrame", &[h, dim, 0]);
    assert_eq!(t.pixel(h, 1, 1), RED);

    // A JPEG's EXIF block: Orientation 6 and Make.
    let exif = exif::to_tiff(&[
        image::Property { id: exif::TAG_ORIENTATION, kind: tiff::SHORT, value: vec![6, 0] },
        image::Property { id: 0x010F, kind: tiff::ASCII, value: b"OTW\0".to_vec() },
    ])
    .unwrap();
    let jpeg = image::decode(&jpegenc::encode(&plain(RED), 90, Some(&exif))).unwrap();
    let h = add(&t.ctx, Object::Image(jpeg));
    t.ok("GdipGetPropertyCount", &[h, count]);
    assert_eq!(t.u32_at(count), 2);
    let ids = t.out();
    t.ok("GdipGetPropertyIdList", &[h, 2, ids]);
    let mut got = [t.u32_at(ids), t.u32_at(ids + 4)];
    got.sort();
    assert_eq!(got, [0x010F, 0x0112]);
    let size = t.out();
    t.ok("GdipGetPropertyItemSize", &[h, 0x112, size]);
    assert_eq!(t.u32_at(size), 16 + 2, "the item, then its value");
    let item = t.out();
    assert_eq!(t.call("GdipGetPropertyItem", &[h, 0x112, 17, item]), INVALID_PARAMETER);
    t.ok("GdipGetPropertyItem", &[h, 0x112, 18, item]);
    assert_eq!((t.u32_at(item), t.u32_at(item + 4), t.u32_at(item + 8) & 0xFFFF, t.u32_at(item + 12)), (0x112, 2, 3, item + 16));
    assert_eq!(t.u32_at(item + 16) & 0xFFFF, 6);
    assert_eq!(t.call("GdipGetPropertyItemSize", &[h, 0x9003, size]), PROPERTY_NOT_FOUND);
    // All of them: the items, then their values.
    let (total, n) = (t.out(), t.out());
    t.ok("GdipGetPropertySize", &[h, total, n]);
    assert_eq!((t.u32_at(total), t.u32_at(n)), (2 * 16 + 2 + 4, 2));
    let all = t.out();
    t.ok("GdipGetAllPropertyItems", &[h, 38, 2, all]);
    assert_eq!(t.u32_at(all + 12), all + 32);
    let first_len = t.u32_at(all + 4);
    assert_eq!(t.u32_at(all + 16 + 12), all + 32 + first_len);
    // Set, then saved as JPEG and read back: kept.
    let value = t.out();
    let _ = t.m.write_bytes(value, &[3, 0]);
    let set = t.out();
    for (i, v) in [0x112, 2, 3, value].into_iter().enumerate() {
        t.m.write_u32(set + 4 * i as u32, v);
    }
    t.ok("GdipSetPropertyItem", &[h, set]);
    t.ok("GdipRemovePropertyItem", &[h, 0x010F]);
    assert_eq!(t.call("GdipRemovePropertyItem", &[h, 0x010F]), PROPERTY_NOT_FOUND);
    let Some(Object::Image(b)) = get(&t.ctx, h) else { panic!("an image") };
    let saved = image::encode(&b, &image::CLSID_JPEG, &image::Params::default()).unwrap();
    let back = image::decode(&saved).unwrap();
    assert_eq!(back.properties, [image::Property { id: 0x112, kind: tiff::SHORT, value: vec![3, 0] }]);
}

#[test]
fn encoders_list_their_parameters() {
    let mut t = T::new();
    let clsid = t.out();
    let _ = t.m.write_bytes(clsid, &image::CLSID_JPEG);
    let size = t.out();
    t.ok("GdipGetEncoderParameterListSize", &[0, clsid, size]);
    let bytes = t.u32_at(size);
    // Count, four 28-byte parameters, then their values.
    assert!(bytes > 4 + 4 * 28 + 2 * 64 * 2, "{bytes}");
    let list = 0x30_0000;
    assert_eq!(t.call("GdipGetEncoderParameterList", &[0, clsid, bytes - 1, list]), INVALID_PARAMETER);
    t.ok("GdipGetEncoderParameterList", &[0, clsid, bytes, list]);
    assert_eq!(t.u32_at(list), 4);
    let quality = list + 4 + 28;
    assert_eq!(t.u32_at(quality), 0x1D5B_E4B5);
    assert_eq!((t.u32_at(quality + 16), t.u32_at(quality + 20)), (1, 6), "one LongRange");
    let range = t.u32_at(quality + 24);
    assert_eq!((t.u32_at(range), t.u32_at(range + 4)), (0, 100));
    let _ = t.m.write_bytes(clsid, &image::CLSID_PNG);
    assert_eq!(t.call("GdipGetEncoderParameterListSize", &[0, clsid, size]), NOT_IMPLEMENTED);
}

#[test]
fn a_recorded_metafile_plays_at_any_size() {
    let mut t = T::new();
    let frame = t.rect(0.0, 0.0, 20.0, 10.0);
    let mf = t.make("GdipRecordMetafile", &[0, metafile::TYPE_EMF_PLUS_ONLY, frame, UNIT_PIXEL, 0]);
    let g = t.make("GdipGetImageGraphicsContext", &[mf]);
    let (red, thick) = (t.solid(RED), t.pen(BLUE, 2.0));
    t.ok("GdipFillRectangleI", &[g, red, 0, 0, 10, 10]);
    t.ok("GdipTranslateWorldTransform", &[g, f(10.0), f(0.0), 0]);
    t.ok("GdipDrawLineI", &[g, thick, 0, 5, 10, 5]);
    t.ok("GdipDeleteGraphics", &[g]);
    let kind = t.out();
    t.ok("GdipGetImageType", &[mf, kind]);
    assert_eq!(t.u32_at(kind), 2);
    let header = t.out();
    t.ok("GdipGetMetafileHeaderFromMetafile", &[mf, header]);
    assert_eq!((t.u32_at(header), t.f32_at(header + 16), t.u32_at(header + 32), t.u32_at(header + 36)), (4, 96.0, 20, 10));
    // Twice as big: the edges stay sharp.
    let (canvas, cg) = t.canvas(40, 20);
    t.ok("GdipDrawImageRectI", &[cg, mf, 0, 0, 40, 20]);
    assert_eq!(t.pixel(canvas, 1, 1), RED);
    assert_eq!(t.pixel(canvas, 19, 19), RED);
    assert_eq!(t.pixel(canvas, 21, 1), 0);
    assert_eq!(t.pixel(canvas, 30, 10), BLUE);
    assert_eq!(t.pixel(canvas, 30, 14), 0, "2 px scaled to 4");
    // As an image it is its picture, at its own size.
    let Some(Object::Image(b)) = get(&t.ctx, mf) else { panic!("an image") };
    assert_eq!((b.width, b.height, b.get(5, 5), b.get(15, 5)), (20, 10, Some(RED), Some(BLUE)));
}

#[test]
fn x64_properties_and_encoder_parameters_have_wide_pointers() {
    let (ctx, inner) = x64();
    let mut m = Regs { inner, xmm: [0.0; 8], arm64: false };
    let c = |ctx: &ApiContext, m: &mut Regs, name: &str, args: &[u64]| call(ctx, m, name, args).unwrap().wide.unwrap() as u32;
    let exif = exif::to_tiff(&[image::Property { id: exif::TAG_ORIENTATION, kind: tiff::SHORT, value: vec![8, 0] }]).unwrap();
    let h = add(&ctx, Object::Image(image::decode(&jpegenc::encode(&plain(RED), 90, Some(&exif))).unwrap())) as u64;
    assert_eq!(c(&ctx, &mut m, "GdipGetPropertyItemSize", &[h, 0x112, 0x100]), OK);
    assert_eq!(m.read_u32(0x100), Some(24 + 2));
    assert_eq!(c(&ctx, &mut m, "GdipGetPropertyItem", &[h, 0x112, 26, 0x200]), OK);
    assert_eq!(m.read_u64(0x210), Some(0x218), "the value pointer at 16");
    assert_eq!(m.read_u32(0x218).map(|v| v & 0xFFFF), Some(8));
    // SetPropertyItem reads the 24-byte layout.
    let _ = m.write_bytes(0x300, &[1, 0]);
    let _ = m.write_bytes(0x280, &[0x12, 1, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0]);
    m.write_u64(0x290, 0x300);
    assert_eq!(c(&ctx, &mut m, "GdipSetPropertyItem", &[h, 0x280]), OK);
    assert_eq!(c(&ctx, &mut m, "GdipGetPropertyItem", &[h, 0x112, 26, 0x200]), OK);
    assert_eq!(m.read_u32(0x218).map(|v| v & 0xFFFF), Some(1));
    // Encoder parameters: 32 bytes each, after a padded count.
    let _ = m.write_bytes(0x400, &image::CLSID_TIFF);
    assert_eq!(c(&ctx, &mut m, "GdipGetEncoderParameterListSize", &[0, 0x400, 0x410]), OK);
    let size = m.read_u32(0x410).unwrap();
    assert_eq!(c(&ctx, &mut m, "GdipGetEncoderParameterList", &[0, 0x400, size as u64, 0x1000]), OK);
    assert_eq!(m.read_u32(0x1000), Some(3));
    let flag = 0x1000 + 8 + 2 * 32;
    assert_eq!(m.read_u32(flag), Some(0x2922_66FC));
    let value = m.read_u64(flag + 24).unwrap() as u32;
    assert_eq!(m.read_u32(value), Some(image::SAVE_MULTI_FRAME));
    // Recording: (hdc, type, frame, unit, description, &metafile).
    let _ = m.write_bytes(0x500, &[0f32, 0.0, 8.0, 8.0].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    assert_eq!(c(&ctx, &mut m, "GdipRecordMetafile", &[0, 5, 0x500, UNIT_PIXEL as u64, 0, 0x510]), OK);
    let mf = m.read_u64(0x510).unwrap();
    assert_eq!(c(&ctx, &mut m, "GdipGetImageGraphicsContext", &[mf, 0x518]), OK);
    let g = m.read_u64(0x518).unwrap();
    assert_eq!(c(&ctx, &mut m, "GdipGraphicsClear", &[g, GREEN as u64]), OK);
    assert_eq!(c(&ctx, &mut m, "GdipDeleteGraphics", &[g]), OK);
    assert_eq!(c(&ctx, &mut m, "GdipGetMetafileHeaderFromMetafile", &[mf, 0x600]), OK);
    assert_eq!(m.read_u32(0x600), Some(5));
    assert_eq!(c(&ctx, &mut m, "GdipBitmapGetPixel", &[mf, 4, 4, 0x700]), OK);
    assert_eq!(m.read_u32(0x700), Some(GREEN));
}

#[test]
fn adjustable_arrow_caps_end_a_line_as_windows_draws_them() {
    let mut t = T::new();
    let arrow = t.make("GdipCreateAdjustableArrowCap", &[f(4.0), f(4.0), 1]);
    let out = t.out();
    t.ok("GdipGetAdjustableArrowCapHeight", &[arrow, out]);
    assert_eq!(t.f32_at(out), 4.0);
    t.ok("GdipGetCustomLineCapType", &[arrow, out]);
    assert_eq!(t.u32_at(out), geom::CUSTOM_CAP_ARROW);
    // Its base inset is height / width; its base cap a triangle.
    t.ok("GdipGetCustomLineCapBaseInset", &[arrow, out]);
    assert_eq!(t.f32_at(out), 1.0);
    t.ok("GdipGetCustomLineCapBaseCap", &[arrow, out]);
    assert_eq!(t.u32_at(out), geom::CAP_TRIANGLE);
    t.ok("GdipSetAdjustableArrowCapMiddleInset", &[arrow, f(1.0)]);
    assert_eq!(t.call("GdipSetCustomLineCapStrokeCaps", &[arrow, geom::CAP_SQUARE_ANCHOR, 0]), INVALID_PARAMETER);
    // Both ends of a 1-wide line from (5, 10) to (25, 10): arrows drawn
    // two units a width (tip (5, 10), corners (13, 6) and (13, 14), notch
    // (11, 10)), the line between them a width shorter each end.
    let (bmp, g) = t.canvas(40, 20);
    let pen = t.pen(RED, 1.0);
    t.ok("GdipSetPenCustomStartCap", &[pen, arrow]);
    t.ok("GdipSetPenCustomEndCap", &[pen, arrow]);
    t.ok("GdipGetPenStartCap", &[pen, out]);
    assert_eq!(t.u32_at(out), geom::CAP_CUSTOM);
    let copy = t.make("GdipGetPenCustomEndCap", &[pen]);
    assert_ne!(copy, arrow, "a copy");
    t.ok("GdipGetAdjustableArrowCapMiddleInset", &[copy, out]);
    assert_eq!(t.f32_at(out), 1.0);
    t.ok("GdipDrawLineI", &[g, pen, 5, 10, 25, 10]);
    assert_eq!(t.pixel(bmp, 6, 10), RED);
    assert_eq!(t.pixel(bmp, 12, 7), RED, "the arrow's wing");
    assert_eq!(t.pixel(bmp, 12, 13), RED);
    assert_eq!(t.pixel(bmp, 14, 7), 0, "past its back");
    assert_eq!(t.pixel(bmp, 15, 10), RED, "the line");
    assert_eq!(t.pixel(bmp, 24, 10), RED);
    assert_eq!(t.pixel(bmp, 18, 7), RED, "the end's wing");
    assert_eq!(t.pixel(bmp, 4, 10), 0);
    t.ok("GdipDeleteCustomLineCap", &[copy]);
    t.ok("GdipDeleteCustomLineCap", &[arrow]);
    assert_eq!(t.call("GdipDeleteCustomLineCap", &[arrow]), INVALID_PARAMETER);
}

#[test]
fn custom_caps_come_from_fill_and_stroke_paths() {
    let mut t = T::new();
    let nowhere = t.out();
    assert_eq!(t.call("GdipCreateCustomLineCap", &[0, 0, 0, f(0.0), nowhere]), INVALID_PARAMETER);
    // A box one width out of the line's end and two across.
    let path = t.make("GdipCreatePath", &[0]);
    t.ok("GdipAddPathRectangle", &[path, f(-1.0), f(0.0), f(2.0), f(1.0)]);
    let cap = t.make("GdipCreateCustomLineCap", &[path, 0, geom::CAP_FLAT, f(0.0)]);
    let out = t.out();
    t.ok("GdipGetCustomLineCapType", &[cap, out]);
    assert_eq!(t.u32_at(out), geom::CUSTOM_CAP_DEFAULT);
    t.ok("GdipSetCustomLineCapWidthScale", &[cap, f(2.0)]);
    t.ok("GdipGetCustomLineCapWidthScale", &[cap, out]);
    assert_eq!(t.f32_at(out), 2.0);
    let clone = t.make("GdipCloneCustomLineCap", &[cap]);
    t.ok("GdipSetCustomLineCapStrokeJoin", &[clone, geom::JOIN_ROUND]);
    t.ok("GdipGetCustomLineCapStrokeJoin", &[cap, out]);
    assert_eq!(t.u32_at(out), geom::JOIN_MITER, "a clone is its own");
    // On a 2-wide line ending at (20, 10): a box 4 units a width, x from
    // 20 to 24, y from 6 to 14.
    let (bmp, g) = t.canvas(40, 20);
    let pen = t.pen(BLUE, 2.0);
    t.ok("GdipSetPenCustomEndCap", &[pen, cap]);
    t.ok("GdipDrawLineI", &[g, pen, 2, 10, 20, 10]);
    assert_eq!(t.pixel(bmp, 23, 7), BLUE);
    assert_eq!(t.pixel(bmp, 23, 13), BLUE);
    assert_eq!(t.pixel(bmp, 25, 10), 0);
    assert_eq!(t.pixel(bmp, 19, 7), 0);
    // Not an arrow: its arrow settings are not there.
    assert_eq!(t.call("GdipGetAdjustableArrowCapHeight", &[cap, out]), INVALID_PARAMETER);
}

/// Is (x, y) inside the line from (5, 10) to (50, 10) widened with a
/// 10-wide pen with `cap` at both ends?
fn widened_covers(t: &mut T, pen: u32, cap: u32, x: f32, y: f32) -> bool {
    t.ok("GdipSetPenStartCap", &[pen, cap]);
    t.ok("GdipSetPenEndCap", &[pen, cap]);
    let path = t.make("GdipCreatePath", &[0]);
    t.ok("GdipAddPathLine", &[path, f(5.0), f(10.0), f(50.0), f(10.0)]);
    t.ok("GdipWidenPath", &[path, pen, 0, f(0.25)]);
    let out = t.out();
    t.ok("GdipIsVisiblePathPoint", &[path, f(x), f(y), 0, out]);
    t.ok("GdipDeletePath", &[path]);
    t.u32_at(out) != 0
}

#[test]
fn anchor_caps_widen_to_windows_sizes() {
    let mut t = T::new();
    let pen = t.pen(RED, 10.0);
    assert!(widened_covers(&mut t, pen, geom::CAP_SQUARE_ANCHOR, 12.0, 3.0));
    assert!(!widened_covers(&mut t, pen, geom::CAP_SQUARE_ANCHOR, 12.2, 17.0));
    assert!(!widened_covers(&mut t, pen, geom::CAP_SQUARE_ANCHOR, -2.2, 10.0));
    assert!(widened_covers(&mut t, pen, geom::CAP_ROUND_ANCHOR, -4.8, 10.0));
    assert!(!widened_covers(&mut t, pen, geom::CAP_ROUND_ANCHOR, -5.2, 10.0));
    assert!(widened_covers(&mut t, pen, geom::CAP_DIAMOND_ANCHOR, 5.0, 0.2));
    assert!(!widened_covers(&mut t, pen, geom::CAP_DIAMOND_ANCHOR, 0.0, 4.0));
    assert!(widened_covers(&mut t, pen, geom::CAP_ARROW_ANCHOR, 22.0, 0.3));
    assert!(!widened_covers(&mut t, pen, geom::CAP_ARROW_ANCHOR, 10.0, 6.0));
}

#[test]
fn compound_pens_draw_their_bands() {
    let mut t = T::new();
    let (bmp, g) = t.canvas(40, 40);
    let pen = t.pen(BLUE, 10.0);
    let values = t.out();
    let put = |t: &mut T, vals: &[f32]| {
        for (i, v) in vals.iter().enumerate() {
            write_f32(&mut t.m, u64::from(values + 4 * i as u32), *v);
        }
    };
    put(&mut t, &[0.5, 0.2]);
    assert_eq!(t.call("GdipSetPenCompoundArray", &[pen, values, 2]), INVALID_PARAMETER, "falling");
    put(&mut t, &[0.0, 0.5, 1.0]);
    assert_eq!(t.call("GdipSetPenCompoundArray", &[pen, values, 3]), INVALID_PARAMETER, "odd");
    put(&mut t, &[0.0, 0.3, 0.7, 1.0]);
    t.ok("GdipSetPenCompoundArray", &[pen, values, 4]);
    let count = t.out();
    t.ok("GdipGetPenCompoundCount", &[pen, count]);
    assert_eq!(t.u32_at(count), 4);
    // y 15 to 18 and 22 to 25, nothing between.
    t.ok("GdipDrawLineI", &[g, pen, 5, 20, 35, 20]);
    for y in [16, 17, 23, 24] {
        assert_eq!(t.pixel(bmp, 20, y), BLUE, "y {y}");
    }
    for y in [13, 19, 20, 21, 27] {
        assert_eq!(t.pixel(bmp, 20, y), 0, "y {y}");
    }
}

#[test]
fn inset_pens_draw_inside_the_shape() {
    let mut t = T::new();
    let (bmp, g) = t.canvas(40, 40);
    let pen = t.pen(RED, 6.0);
    t.ok("GdipSetPenMode", &[pen, geom::ALIGN_INSET]);
    let out = t.out();
    t.ok("GdipGetPenMode", &[pen, out]);
    assert_eq!(t.u32_at(out), geom::ALIGN_INSET);
    // A 30-wide square's outline from its edge 6 in: y 5 to 11.
    t.ok("GdipDrawRectangleI", &[g, pen, 5, 5, 30, 30]);
    for (y, want) in [(3, 0), (4, 0), (6, RED), (10, RED), (12, 0), (20, 0)] {
        assert_eq!(t.pixel(bmp, 20, y), want, "y {y}");
    }
    assert_eq!(t.pixel(bmp, 34, 20), RED);
    assert_eq!(t.pixel(bmp, 37, 20), 0);
    // Centred, the same pen reaches 3 outside.
    t.ok("GdipGraphicsClear", &[g, 0]);
    t.ok("GdipSetPenMode", &[pen, geom::ALIGN_CENTER]);
    t.ok("GdipDrawRectangleI", &[g, pen, 5, 5, 30, 30]);
    assert_eq!(t.pixel(bmp, 20, 3), RED);
}

#[test]
fn a_scaled_pen_is_thick_one_way_and_thin_the_other() {
    let mut t = T::new();
    let (bmp, g) = t.canvas(80, 60);
    let pen = t.pen(BLUE, 2.0);
    t.ok("GdipScalePenTransform", &[pen, f(1.0), f(4.0), 0]);
    // Across a horizontal line: 2 × 4 = 8 (y 16 to 24).
    t.ok("GdipDrawLineI", &[g, pen, 10, 20, 50, 20]);
    for (y, want) in [(14, 0), (17, BLUE), (23, BLUE), (26, 0)] {
        assert_eq!(t.pixel(bmp, 30, y), want, "y {y}");
    }
    // Across a vertical one: still 2.
    t.ok("GdipDrawLineI", &[g, pen, 70, 5, 70, 50]);
    for (x, want) in [(67, 0), (70, BLUE), (72, 0)] {
        assert_eq!(t.pixel(bmp, x, 30), want, "x {x}");
    }
}

#[test]
fn path_gradients_from_paths_take_windows_defaults() {
    let mut t = T::new();
    let path = t.make("GdipCreatePath", &[1]);
    t.ok("GdipAddPathEllipse", &[path, f(0.0), f(0.0), f(100.0), f(50.0)]);
    let brush = t.make("GdipCreatePathGradientFromPath", &[path]);
    // The mean of the ellipse's 13 points: 700/13 across (Windows' own
    // number), 25 down; white in the middle; clamped.
    let point = t.out();
    t.ok("GdipGetPathGradientCenterPoint", &[brush, point]);
    assert!((t.f32_at(point) - 700.0 / 13.0).abs() < 1e-3, "{}", t.f32_at(point));
    assert!((t.f32_at(point + 4) - 25.0).abs() < 1e-3);
    let out = t.out();
    t.ok("GdipGetPathGradientCenterColor", &[brush, out]);
    assert_eq!(t.u32_at(out), WHITE);
    t.ok("GdipGetPathGradientWrapMode", &[brush, out]);
    assert_eq!(t.u32_at(out), paint::WRAP_CLAMP);
    t.ok("GdipGetPathGradientPointCount", &[brush, out]);
    assert_eq!(t.u32_at(out), 13);
    // White in the middle to black at the curve.
    let count = t.out();
    let _ = t.m.write_u32(count, 1);
    let black = t.out();
    let _ = t.m.write_u32(black, 0xFF00_0000);
    t.ok("GdipSetPathGradientSurroundColorsWithCount", &[brush, black, count]);
    let (bmp, g) = t.canvas(100, 50);
    t.ok("GdipFillPath", &[g, brush, path]);
    assert!(t.pixel(bmp, 54, 25) & 0xFF > 240);
    assert!(t.pixel(bmp, 97, 25) & 0xFF < 40, "{:x}", t.pixel(bmp, 97, 25));
    let mid = t.pixel(bmp, 76, 25) & 0xFF;
    assert!((80..180).contains(&mid), "{mid}");
    assert_eq!(t.pixel(bmp, 2, 2), 0, "outside the curve");
    // Two figures apart: each is filled, its own part of the boundary.
    let two = t.make("GdipCreatePath", &[0]);
    t.ok("GdipAddPathRectangle", &[two, f(0.0), f(0.0), f(20.0), f(20.0)]);
    t.ok("GdipAddPathRectangle", &[two, f(60.0), f(0.0), f(20.0), f(20.0)]);
    let brush = t.make("GdipCreatePathGradientFromPath", &[two]);
    t.ok("GdipSetPathGradientSurroundColorsWithCount", &[brush, black, count]);
    t.ok("GdipGraphicsClear", &[g, 0]);
    t.ok("GdipFillRectangleI", &[g, brush, 0, 0, 100, 50]);
    assert_ne!(t.pixel(bmp, 10, 10), 0);
    assert_ne!(t.pixel(bmp, 70, 10), 0);
    assert_eq!(t.pixel(bmp, 40, 10), 0, "between the figures");
    assert_eq!(t.pixel(bmp, 10, 30), 0);
}

#[test]
fn custom_cap_floats_arrive_through_xmm_and_s_registers() {
    let (ctx, inner) = x64();
    let mut m = Regs { inner, xmm: [0.0; 8], arm64: false };
    let c = |ctx: &ApiContext, m: &mut Regs, name: &str, args: &[u64]| call(ctx, m, name, args).unwrap().wide.unwrap() as u32;
    // x64 GdipCreateAdjustableArrowCap(height XMM0, width XMM1, filled R8,
    // &cap R9).
    m.xmm[0] = 6.0;
    m.xmm[1] = 3.0;
    assert_eq!(c(&ctx, &mut m, "GdipCreateAdjustableArrowCap", &[0, 0, 1, 0x100]), OK);
    let cap = m.read_u64(0x100).unwrap();
    assert_eq!(c(&ctx, &mut m, "GdipGetAdjustableArrowCapWidth", &[cap, 0x108]), OK);
    assert_eq!(f32::from_bits(m.read_u32(0x108).unwrap()), 3.0);
    assert_eq!(c(&ctx, &mut m, "GdipGetCustomLineCapBaseInset", &[cap, 0x108]), OK);
    assert_eq!(f32::from_bits(m.read_u32(0x108).unwrap()), 2.0);
    // GdipSetCustomLineCapBaseInset(cap RCX, inset XMM1).
    m.xmm[1] = 0.5;
    assert_eq!(c(&ctx, &mut m, "GdipSetCustomLineCapBaseInset", &[cap, 0]), OK);
    assert_eq!(c(&ctx, &mut m, "GdipGetCustomLineCapBaseInset", &[cap, 0x108]), OK);
    assert_eq!(f32::from_bits(m.read_u32(0x108).unwrap()), 0.5);
    // ARM64: (height S0, width S1, filled X0, &cap X1); then (cap X0,
    // inset S0).
    m.arm64 = true;
    m.xmm[0] = 8.0;
    m.xmm[1] = 2.0;
    assert_eq!(c(&ctx, &mut m, "GdipCreateAdjustableArrowCap", &[0, 0x110]), OK);
    let cap = m.read_u64(0x110).unwrap();
    assert_eq!(c(&ctx, &mut m, "GdipGetAdjustableArrowCapHeight", &[cap, 0x118]), OK);
    assert_eq!(f32::from_bits(m.read_u32(0x118).unwrap()), 8.0);
    assert_eq!(c(&ctx, &mut m, "GdipGetAdjustableArrowCapFillState", &[cap, 0x118]), OK);
    assert_eq!(m.read_u32(0x118), Some(0));
    m.xmm[0] = 1.5;
    assert_eq!(c(&ctx, &mut m, "GdipSetCustomLineCapBaseInset", &[cap]), OK);
    assert_eq!(c(&ctx, &mut m, "GdipGetCustomLineCapBaseInset", &[cap, 0x118]), OK);
    assert_eq!(f32::from_bits(m.read_u32(0x118).unwrap()), 1.5);
    // The 32-bit argument counts (stdcall bytes / 4).
    assert_eq!(arg_count("GdipCreateCustomLineCap"), Some(5));
    assert_eq!(arg_count("GdipCreateAdjustableArrowCap"), Some(4));
    assert_eq!(arg_count("GdipGetCustomLineCapStrokeCaps"), Some(3));
}

// ── Multi-frame GIF saves, saves to streams, JPEG layouts (#179) ──

/// A 32-bit program's memory with an IStream in it: Write and Seek are
/// played on `data`, and logged as (position, bytes written).
struct StreamMem {
    inner: crate::win32::nt6::testing::Sparse,
    data: Vec<u8>,
    position: usize,
    writes: Vec<(usize, usize)>,
}

const STREAM: u32 = 0x8000;
const STREAM_WRITE: u32 = 0xF004;
const STREAM_SEEK: u32 = 0xF005;

impl StreamMem {
    fn new() -> StreamMem {
        let mut m = StreamMem { inner: crate::win32::nt6::testing::Sparse::new(4), data: Vec::new(), position: 0, writes: Vec::new() };
        m.inner.write_u32(STREAM, 0x8100);
        for i in 0..14 {
            m.inner.write_u32(0x8100 + 4 * i, 0xF000 + i);
        }
        m
    }
}

impl GuestMemory for StreamMem {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.inner.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.inner.write_u32(va, value)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        match func {
            // (this, buffer, count, &written)
            STREAM_WRITE => {
                let bytes = self.inner.read_bytes(args[1], args[2] as usize)?;
                if self.data.len() < self.position + bytes.len() {
                    self.data.resize(self.position + bytes.len(), 0);
                }
                self.data[self.position..self.position + bytes.len()].copy_from_slice(&bytes);
                self.writes.push((self.position, bytes.len()));
                self.position += bytes.len();
                Some(0)
            }
            // (this, move low, move high, origin, &position)
            STREAM_SEEK => {
                let offset = (args[1] as u64 | (args[2] as u64) << 32) as i64;
                let base = match args[3] {
                    0 => 0,
                    1 => self.position as i64,
                    _ => self.data.len() as i64,
                };
                self.position = (base + offset) as usize;
                if args[4] != 0 {
                    self.inner.write_bytes(args[4], &(self.position as u64).to_le_bytes());
                }
                Some(0)
            }
            _ => Some(0x8000_4001),
        }
    }
}

/// EncoderParameters of one LONG at `va`: (GUID, value).
fn one_param(m: &mut dyn GuestMemory, va: u32, guid: [u8; 16], value: u32) -> u32 {
    m.write_u32(va, 1);
    let _ = m.write_bytes(va + 4, &guid);
    for (i, v) in [1, 4, va + 0x40].into_iter().enumerate() {
        m.write_u32(va + 20 + 4 * i as u32, v);
    }
    m.write_u32(va + 0x40, value);
    va
}

const SAVE_FLAG: [u8; 16] = image::guid(0x2922_66FC, 0xAC40, 0x47BF, [0x8C, 0xFC, 0xA8, 0x5B, 0x89, 0xA6, 0x55, 0xDE]);

#[test]
fn multi_frame_saves_write_each_page_to_a_stream_as_it_comes() {
    for (clsid, frame_flag) in [(image::CLSID_GIF, image::SAVE_FRAME_TIME), (image::CLSID_TIFF, image::SAVE_FRAME_PAGE)] {
        let ctx = ApiContext::default();
        let mut m = StreamMem::new();
        // Something before: the file starts where the stream was.
        m.data = b"head".to_vec();
        m.position = 4;
        let (first, second) = (add(&ctx, Object::Image(plain(RED))), add(&ctx, Object::Image(plain(BLUE))));
        let _ = m.write_bytes(0x9000, &clsid);
        let multi = one_param(&mut m, 0x9100, SAVE_FLAG, image::SAVE_MULTI_FRAME);
        let call = |m: &mut StreamMem, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
        assert_eq!(call(&mut m, "GdipSaveImageToStream", &[first, STREAM, 0x9000, multi]), OK);
        // A whole file of one page already.
        let one = image::decode(&m.data[4..]).expect("a file after the first page");
        assert_eq!((image::frame_count(&one), one.get(0, 0)), (1, Some(RED)));
        let writes = m.writes.len();
        let next = one_param(&mut m, 0x9200, SAVE_FLAG, frame_flag);
        assert_eq!(call(&mut m, "GdipSaveAddImage", &[first, second, next]), OK);
        let mut two = image::decode(&m.data[4..]).expect("a file after the second page");
        assert_eq!(image::frame_count(&two), 2);
        assert!(image::select_frame(&mut two, 1));
        assert_eq!(two.get(0, 0), Some(BLUE));
        // Only what changed was written again.
        let (at, _) = m.writes[writes];
        assert!(at > 4 + 8, "rewritten from {at}");
        // SaveAdd: the image's own frame shown, as a page; then Flush.
        assert_eq!(call(&mut m, "GdipSaveAdd", &[first, next]), OK);
        assert_eq!(image::frame_count(&image::decode(&m.data[4..]).unwrap()), 3);
        let flush = one_param(&mut m, 0x9300, SAVE_FLAG, image::SAVE_FLUSH);
        let before = m.data.clone();
        assert_eq!(call(&mut m, "GdipSaveAdd", &[first, flush]), OK);
        assert_eq!(m.data, before, "nothing left to write");
        assert_eq!(&m.data[..4], b"head");
        assert_eq!(call(&mut m, "GdipSaveAdd", &[first, flush]), WRONG_STATE);
    }
}

#[test]
fn jpeg_saves_follow_their_encoder_parameters() {
    let picture = |w: u32, h: u32| Bitmap::new(w, h, image::FORMAT_24BPP_RGB, (0..w * h).map(|i| if i % w < w / 2 { RED } else { BLUE }).collect());
    let layout = |file: &[u8]| jpegenc::layout_of(file).unwrap();
    // By default: baseline 4:2:0 at quality 75, as GDI+ writes.
    let plain_save = image::encode(&picture(32, 16), &image::CLSID_JPEG, &image::Params::default()).unwrap();
    assert_eq!(layout(&plain_save), jpegenc::Options { tables: Some([jpegenc::scaled(&jpegenc::LUMINANCE, 75), jpegenc::scaled(&jpegenc::CHROMINANCE, 75)]), ..Default::default() });
    // A progressive render method; the program's own tables.
    let mut params = image::Params { progressive: true, ..Default::default() };
    params.tables[1] = Some([3; 64]);
    let file = image::encode(&picture(32, 16), &image::CLSID_JPEG, &params).unwrap();
    let got = layout(&file);
    assert!(got.progressive && got.subsample);
    assert_eq!(got.tables.unwrap()[1], [3; 64]);
    // A file read in and turned: its own layout and tables, the picture
    // turned.
    let source = jpegenc::encode_with(&picture(32, 16), &jpegenc::Options { quality: 90, subsample: false, progressive: true, tables: None }, None);
    let read = image::decode(&source).unwrap();
    let turned = image::encode(&read, &image::CLSID_JPEG, &image::Params { transform: Some(13), ..Default::default() }).unwrap();
    assert_eq!(layout(&turned), layout(&source));
    let back = image::decode(&turned).unwrap();
    assert_eq!((back.width, back.height), (16, 32));
    let red = |p: u32| p >> 16 & 0xFF > 0xC0 && p & 0xFF < 0x40;
    assert!(red(back.get(8, 4).unwrap()), "the left half turned to the top: {:08x}", back.get(8, 4).unwrap());
    // Without a transformation it is written anew.
    assert!(layout(&image::encode(&read, &image::CLSID_JPEG, &image::Params::default()).unwrap()).subsample);
}

#[test]
fn a_64_bit_streams_methods_above_4_gib_are_called_at_their_whole_address() {
    // #271: Read, Seek and Write of a program's IStream were called at
    // the low 32 bits of their addresses.
    use crate::win32::nt6::testing::{Calls, HIGH};
    let (ctx, sparse) = x64();
    let mut memory = Calls::new(sparse);
    let (stream, vtable) = (0x100, 0x200);
    memory.write_u64(stream, vtable as u64).unwrap();
    for (slot, method) in [(3, HIGH), (4, HIGH + 0x10), (5, HIGH + 0x20)] {
        memory.write_u64(vtable + slot * 8, method).unwrap();
    }
    assert_eq!(read_stream(&ctx, &mut memory, stream.into()), Some(Vec::new()));
    assert!(seek_stream(&ctx, &mut memory, stream.into(), 0, 0).is_some());
    assert!(write_stream(&ctx, &mut memory, stream.into(), b"abc"));
    let called: Vec<u64> = memory.calls.iter().map(|(function, _)| *function).collect();
    assert_eq!(called, vec![HIGH, HIGH + 0x20, HIGH + 0x10]);
    assert!(memory.calls.iter().all(|(_, args)| args[0] == stream as u64), "the stream first");
}

/// A 64-bit program's IStream itself and its vtable above 4 GiB
/// (#1666): Read, Seek and Write called through the whole object, and
/// GdipCreateBitmapFromStream and GdipSaveImageToStream take it whole.
#[test]
fn a_64_bit_programs_stream_above_4_gib_is_called_through_its_whole_address() {
    use crate::win32::nt6::testing::High;
    const STREAM: u64 = 0x2_0000_1000;
    const READ: u64 = 0x3_0000_0030;
    const WRITE: u64 = 0x3_0000_0040;
    const SEEK: u64 = 0x3_0000_0050;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    m.object(STREAM, 0x2_0000_1100, &[0x3_0000_0000, 0x3_0000_0010, 0x3_0000_0020, READ, WRITE, SEEK]);
    assert_eq!(read_stream(&ctx, &mut m, STREAM), Some(Vec::new()));
    assert!(seek_stream(&ctx, &mut m, STREAM, 5, 1).is_some());
    assert!(write_stream(&ctx, &mut m, STREAM, b"abc"));
    let calls = m.take_calls();
    assert_eq!(calls.iter().map(|c| (c.0, c.1[0])).collect::<Vec<_>>(), [(READ, STREAM), (SEEK, STREAM), (WRITE, STREAM)]);
    assert_eq!((calls[1].1[1], calls[1].1[2]), (5, 1), "the offset in one register");
    assert_eq!(calls[2].1[2], 3);
    // The flat API: a stream with nothing in it is no image, but it was
    // read through its whole address.
    let a = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, name, args).map(|o| o.value);
    assert_eq!(a(&mut m, "GdipCreateBitmapFromStream", &[STREAM, 0x900]), Some(UNKNOWN_IMAGE_FORMAT));
    assert_eq!(m.take_calls().iter().map(|c| (c.0, c.1[0])).collect::<Vec<_>>(), [(READ, STREAM)]);
}

#[test]
fn gdiplus_calls_reach_it_through_the_dll_registry() {
    // GDI+ registers with the core (#401): a 32-bit program's call by
    // name and a 64-bit one's go through the core's chains to it, and its
    // objects live in the process's leaf state.
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    use crate::win32::nt6::testing::call32;
    let by_name = |name: &str| ImportName::ByName(name.into());
    assert_eq!(crate::win32::arg_count("gdiplus.dll", &by_name("GdipCreateBitmapFromScan0")), Some(6));
    // An ordinal of GDI+ is not one of its functions by name.
    assert_eq!(crate::win32::arg_count("gdiplus.dll", &ImportName::Ordinal(1)), None);

    let (ctx, mut memory) = x86();
    let out = 0x10_0000;
    assert_eq!(call32(&ctx, &mut memory, "gdiplus.dll", "GdipCreateBitmapFromScan0", &[3, 2, 0, image::FORMAT_32BPP_ARGB, 0, out]), u64::from(OK));
    let bitmap = memory.read_u32(out).unwrap();
    assert_eq!(call32(&ctx, &mut memory, "GDIPLUS.DLL", "GdipGetImageWidth", &[bitmap, out + 4]), u64::from(OK));
    assert_eq!(memory.read_u32(out + 4), Some(3));
    assert_eq!(ctx.shared.borrow().ext.get::<State>().objects.len(), 1);

    let (ctx, mut memory) = x64();
    assert_eq!(crate::win32::x64::arg_count(&ctx, "gdiplus.dll", &by_name("GdipGetImageWidth")), Some(2));
    let call = |memory: &mut Sparse, name: &str, args: &[u64]| {
        SystemCalls::call(&ctx, memory, "gdiplus.dll", &by_name(name), &Args::from_wide(args, true), 0).map(|outcome| outcome.value)
    };
    assert_eq!(call(&mut memory, "GdipCreateBitmapFromScan0", &[5, 2, 0, u64::from(image::FORMAT_32BPP_ARGB), 0, u64::from(out)]), Some(OK));
    let bitmap = memory.read_u32(out).unwrap();
    assert_eq!(call(&mut memory, "GdipGetImageWidth", &[u64::from(bitmap), u64::from(out + 8)]), Some(OK));
    assert_eq!(memory.read_u32(out + 8), Some(5));
}

mod api_set;
mod driver_string;
mod guest;
