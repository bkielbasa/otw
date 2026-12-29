//! Direct2D's rectangles, lines, axis-aligned clips and Clear (#2909), as
//! Scintilla draws backgrounds, margins, the caret and indicators.
//!
//! What Windows does, measured by `d2d2909.cpp`
//! (`testdata/d2d2909-windows.txt`): per-primitive antialiasing gives a
//! pixel the part of it the shape covers; aliased, a pixel is all or
//! nothing by its centre, a left or top edge through it counting and a
//! right or bottom one not. A stroke is centred on its line, its ends
//! flat. Clips cut drawing and Clear alike.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// D2D1_ANTIALIAS_MODE_ALIASED.
const ALIASED: u32 = 1;

type Point = (f32, f32);
/// Left, top, right, bottom.
type Rect = [f32; 4];

/// An axis-aligned clip in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::win32::dwrite) struct Clip {
    pub rect: Rect,
    pub aliased: bool,
}

/// What is drawn, in pixels.
enum Shape {
    /// A rectangle, less the one inside it (a stroke's).
    Rect(Rect, Option<Rect>),
    /// A polygon (a slanted line, or anything under a rotation).
    Polygon(Vec<Point>, Vec<Point>),
}

fn overlap(a: Rect, b: Rect) -> f32 {
    (a[2].min(b[2]) - a[0].max(b[0])).max(0.0) * (a[3].min(b[3]) - a[1].max(b[1])).max(0.0)
}

fn contains(r: Rect, p: Point) -> bool {
    p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3]
}

fn inside(polygon: &[Point], p: Point) -> bool {
    let mut within = false;
    for (i, &a) in polygon.iter().enumerate() {
        let b = polygon[(i + 1) % polygon.len()];
        if (a.1 <= p.1) != (b.1 <= p.1) && p.0 < a.0 + (p.1 - a.1) * (b.0 - a.0) / (b.1 - a.1) {
            within = !within;
        }
    }
    within
}

/// The area of the part of a convex polygon inside pixel `pixel`.
fn area_in(polygon: &[Point], pixel: Rect) -> f32 {
    let mut points = polygon.to_vec();
    for (axis, limit, below) in [(0, pixel[0], false), (1, pixel[1], false), (0, pixel[2], true), (1, pixel[3], true)] {
        let value = |p: Point| if axis == 0 { p.0 } else { p.1 };
        let keep = |p: Point| if below { value(p) <= limit } else { value(p) >= limit };
        let mut cut = Vec::with_capacity(points.len() + 1);
        for (i, &a) in points.iter().enumerate() {
            let b = points[(i + 1) % points.len()];
            if keep(a) {
                cut.push(a);
            }
            if keep(a) != keep(b) {
                let t = (limit - value(a)) / (value(b) - value(a));
                cut.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            }
        }
        points = cut;
    }
    let twice: f32 = (0..points.len()).map(|i| points[i].0 * points[(i + 1) % points.len()].1 - points[(i + 1) % points.len()].0 * points[i].1).sum();
    twice.abs() / 2.0
}

impl Shape {
    fn bounds(&self) -> Rect {
        match self {
            Shape::Rect(outer, _) => *outer,
            Shape::Polygon(outer, _) => outer.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]),
        }
    }

    /// How much of the pixel at `x`, `y` the shape covers.
    fn covers(&self, x: i32, y: i32, aliased: bool) -> f32 {
        if aliased {
            let centre = (x as f32 + 0.5, y as f32 + 0.5);
            let within = match self {
                Shape::Rect(outer, inner) => contains(*outer, centre) && !inner.is_some_and(|r| contains(r, centre)),
                Shape::Polygon(outer, inner) => inside(outer, centre) && !(!inner.is_empty() && inside(inner, centre)),
            };
            return if within { 1.0 } else { 0.0 };
        }
        let pixel = [x as f32, y as f32, x as f32 + 1.0, y as f32 + 1.0];
        match self {
            Shape::Rect(outer, inner) => overlap(*outer, pixel) - inner.map_or(0.0, |r| overlap(r, pixel)),
            Shape::Polygon(outer, inner) => area_in(outer, pixel) - if inner.is_empty() { 0.0 } else { area_in(inner, pixel) },
        }
    }
}

/// How much of the pixel the clips leave.
pub(super) fn left_by(clips: &[Clip], x: i32, y: i32) -> f32 {
    clips.iter().fold(1.0, |left, clip| left * Shape::Rect(clip.rect, None).covers(x, y, clip.aliased))
}

/// `rect` (DIPs) in pixels through the target's transform: its corners.
fn corners(target: &Target, rect: Rect) -> [Point; 4] {
    let [l, t, r, b] = rect;
    [(l, t), (r, t), (r, b), (l, b)].map(|p| place(target, p))
}

/// A point in DIPs through the transform and the DPI, in pixels.
pub(super) fn place(target: &Target, p: Point) -> Point {
    let (m, sx, sy) = (target.transform, target.dpi.0 / 96.0, target.dpi.1 / 96.0);
    ((m[0] * p.0 + m[2] * p.1 + m[4]) * sx, (m[1] * p.0 + m[3] * p.1 + m[5]) * sy)
}

fn bounds_of(points: &[Point]) -> Rect {
    Shape::Polygon(points.to_vec(), Vec::new()).bounds()
}

fn sorted(r: Rect) -> Rect {
    [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])]
}

/// The shape of `outer` less `inner`, both in DIPs.
fn shape_of(target: &Target, outer: Rect, inner: Option<Rect>) -> Shape {
    if target.transform[1] == 0.0 && target.transform[2] == 0.0 {
        let map = |r: Rect| bounds_of(&corners(target, r));
        return Shape::Rect(map(outer), inner.map(map));
    }
    Shape::Polygon(corners(target, outer).to_vec(), inner.map_or_else(Vec::new, |r| corners(target, r).to_vec()))
}

/// The stroke of a line from `a` to `b`, `width` wide (DIPs).
fn line_shape(target: &Target, a: Point, b: Point, width: f32) -> Option<Shape> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = (dx * dx + dy * dy).sqrt();
    if !(length > 0.0 && width > 0.0) {
        return None;
    }
    let (nx, ny) = (-dy / length * width / 2.0, dx / length * width / 2.0);
    let points = [(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)];
    if (dx == 0.0 || dy == 0.0) && target.transform[1] == 0.0 && target.transform[2] == 0.0 {
        return Some(Shape::Rect(bounds_of(&points.map(|p| place(target, p))), None));
    }
    Some(Shape::Polygon(points.map(|p| place(target, p)).to_vec(), Vec::new()))
}

/// The pixels of `bounds` inside the target: left, top, right, bottom.
fn pixels_of(target: &Target, bounds: Rect) -> [i32; 4] {
    let within = |v: f32, most: u32| v.clamp(0.0, most as f32) as i32;
    [within(bounds[0].floor(), target.width), within(bounds[1].floor(), target.height), within(bounds[2].ceil(), target.width), within(bounds[3].ceil(), target.height)]
}

/// The shape painted in the brush.
fn fill(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, target: &Target, shape: &Shape, brush: u64) {
    let brush_object = object(ctx, brush);
    if !matches!(brush_object, Some(Object::Brush { .. } | Object::BitmapBrush(_))) {
        if traced() {
            eprintln!("[d2d] a brush OTW does not draw with: {brush:#x}");
        }
        return;
    }
    let [x0, y0, x1, y1] = pixels_of(target, shape.bounds());
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let width = (x1 - x0) as usize;
    let aliased = target.antialias == ALIASED;
    let coverage: Vec<u8> = (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| (shape.covers(x, y, aliased) * left_by(&target.clips, x, y) * 255.0 + 0.5) as u8)
        .collect();
    match brush_object {
        Some(Object::Brush { color, opacity, .. }) => {
            let paint = Paint { color, opacity, cleartype: false };
            with_pixels(ctx, memory, this, target, |bytes, stride| blend(target, bytes, stride, &coverage, width, (x0, y0), &paint));
        }
        Some(Object::BitmapBrush(brush)) => bitmap::paint_brush(ctx, memory, this, target, &brush, &coverage, width, (x0, y0)),
        _ => {}
    }
}

/// Clear: every pixel the clips leave becomes `color`.
fn clear(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, target: &Target, color: [f32; 4]) {
    let pixel = clear_pixel(target, color);
    let (width, height, bpp) = (target.width as usize, target.height as usize, pixel.len());
    with_pixels(ctx, memory, this, target, |bytes, stride| {
        for y in 0..height {
            for x in 0..width {
                let at = y * stride + x * bpp;
                let Some(px) = bytes.get_mut(at..at + bpp) else { continue };
                let k = left_by(&target.clips, x as i32, y as i32);
                if k >= 1.0 {
                    px.copy_from_slice(&pixel);
                } else if k > 0.0 {
                    for (d, &s) in px.iter_mut().zip(&pixel) {
                        *d = (f32::from(s) * k + f32::from(*d) * (1.0 - k) + 0.5) as u8;
                    }
                }
            }
        }
    });
}

/// A D2D1_RECT_F of the program's.
pub(super) fn rect_at(memory: &mut dyn GuestMemory, at: u64) -> Option<Rect> {
    if at == 0 {
        return None;
    }
    floats::<4>(memory, at).map(sorted)
}

/// `rect` (DIPs) clipping what is drawn from now on, in pixels as the
/// transform is now.
pub(super) fn push_clip(target: &mut Target, rect: Rect, mode: u32) {
    let rect = bounds_of(&corners(target, rect));
    target.clips.push(Clip { rect, aliased: mode == ALIASED });
}

/// ID2D1RenderTarget's methods here: false when `method` is none of them.
pub(super) fn method(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, target: &mut Target, method: &str, a: &[u64]) -> bool {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    match method {
        "PushAxisAlignedClip" => {
            // (&rectangle, antialias mode): in pixels as the transform
            // is now.
            if let Some(rect) = rect_at(memory, arg(1)) {
                push_clip(target, rect, arg(2) as u32);
                set_object(ctx, this, Object::Target(target.clone()));
            }
            return true;
        }
        "PopAxisAlignedClip" => {
            target.clips.pop();
            set_object(ctx, this, Object::Target(target.clone()));
            return true;
        }
        "Clear" | "FillRectangle" | "DrawRectangle" | "DrawLine" => {}
        _ => return false,
    }
    if !target.drawing {
        target.error = D2DERR_WRONG_STATE;
        set_object(ctx, this, Object::Target(target.clone()));
        return true;
    }
    match method {
        "Clear" => {
            // NULL: transparent black.
            let color = if arg(1) == 0 { [0.0; 4] } else { floats::<4>(memory, arg(1)).unwrap_or([0.0; 4]) };
            clear(ctx, memory, this, target, color);
        }
        // (&rectangle, brush)
        "FillRectangle" => {
            if let Some(rect) = rect_at(memory, arg(1)) {
                fill(ctx, memory, this, target, &shape_of(target, rect, None), arg(2));
            }
        }
        // (&rectangle, brush, FLOAT width, style)
        "DrawRectangle" => {
            let half = float_arg(memory, a, 3, 0) / 2.0;
            if let Some([l, t, r, b]) = rect_at(memory, arg(1)).filter(|_| half > 0.0) {
                let inner = (r - l > 2.0 * half && b - t > 2.0 * half).then_some([l + half, t + half, r - half, b - half]);
                fill(ctx, memory, this, target, &shape_of(target, [l - half, t - half, r + half, b + half], inner), arg(2));
            }
        }
        _ => {
            // (two points by value, brush, FLOAT width, style): each point
            // in one register for x64 code, two S registers for ARM64's.
            let (from, to, brush, width) = if memory.is_arm64() {
                let s = |memory: &mut dyn GuestMemory, i| f32::from_bits(memory.xmm(i) as u32);
                ((s(memory, 0), s(memory, 1)), (s(memory, 2), s(memory, 3)), arg(1), s(memory, 4))
            } else {
                let point = |v: u64| (f32::from_bits(v as u32), f32::from_bits((v >> 32) as u32));
                (point(arg(1)), point(arg(2)), arg(3), f32::from_bits(arg(4) as u32))
            };
            if let Some(shape) = line_shape(target, from, to, width) {
                fill(ctx, memory, this, target, &shape, brush);
            }
        }
    }
    true
}
