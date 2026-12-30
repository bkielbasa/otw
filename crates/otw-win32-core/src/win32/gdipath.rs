//! GDI paths and world transforms.
//!
//! Between BeginPath and EndPath a DC's drawing calls (lines, Béziers,
//! polygons, rectangles, ellipses and text) add figures to its path
//! instead of drawing; FillPath, StrokePath and StrokeAndFillPath then
//! draw the path with the DC's brush and pen, PathToRegion and
//! SelectClipPath make a region of it, GetPath reads it. Text in a path is
//! its glyphs' TrueType outlines (`ttfont`), which is how programs draw
//! outlined or filled text.
//!
//! Points are kept in device units (as floats, so glyph outlines keep
//! their shape), transformed when they are added: the world transform
//! (SetWorldTransform, ModifyWorldTransform; in GM_ADVANCED), then the
//! mapping mode.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::{
    kernel::pe::ImportName,
    win32::{
        gdi::{self, DcAttrs, GdiObject, IDENTITY},
        gdipen::{
            self,
            fixed::{self, P16},
        },
        gfx::{self, Rect, Region},
        ttfont::{outline_figures, Segment},
        ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt,
    },
};

pub const PT_CLOSEFIGURE: u8 = 1;
pub const PT_LINETO: u8 = 2;
pub const PT_BEZIERTO: u8 = 4;
pub const PT_MOVETO: u8 = 6;
/// GetLastError after a path call with no finished path.
pub const ERROR_CAN_NOT_COMPLETE: u32 = 1003;

/// Every DC's path.
#[derive(Debug, Default)]
pub struct State {
    pub paths: HashMap<u32, Path>,
}

/// A DC's path: its points (device units) with their PT_* types.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    /// Between BeginPath and EndPath.
    pub open: bool,
    pub points: Vec<(f32, f32, u8)>,
    /// The next line or curve from the current position starts a figure
    /// (Wine's `newStroke`: after BeginPath, MoveToEx and PolyDraw's moves).
    new_stroke: bool,
    /// The path's own current position (device units, Wine's `path->pos`):
    /// where a figure started by a line or curve begins. Lines and curves
    /// from the current position move it; Polyline, Arc and the closed
    /// shapes do not.
    pos: (f32, f32),
}

impl Path {
    /// An open path whose current position is `pos`.
    fn opened(pos: (f32, f32)) -> Path {
        Path { open: true, points: Vec::new(), new_stroke: true, pos }
    }

    fn begin(&mut self, at: (f32, f32)) {
        self.points.push((at.0, at.1, PT_MOVETO));
    }

    /// Before a line or curve from the current position: a figure starts
    /// there unless the last point is that position in an open figure
    /// (Wine's `start_new_stroke`).
    fn start_stroke(&mut self) {
        let continues = self.points.last().is_some_and(|p| p.2 & PT_CLOSEFIGURE == 0 && (p.0, p.1) == self.pos);
        if self.new_stroke || !continues {
            self.new_stroke = false;
            self.begin(self.pos);
        }
    }

    /// The current position is the last point (Wine's `update_current_pos`).
    fn update_pos(&mut self) {
        if let Some(p) = self.points.last() {
            self.pos = (p.0, p.1);
        }
    }

    fn line(&mut self, to: (f32, f32)) {
        self.points.push((to.0, to.1, PT_LINETO));
    }

    fn bezier(&mut self, c1: (f32, f32), c2: (f32, f32), to: (f32, f32)) {
        for p in [c1, c2, to] {
            self.points.push((p.0, p.1, PT_BEZIERTO));
        }
    }

    #[cfg(test)]
    fn push(&mut self, at: (i32, i32), kind: u8) {
        self.points.push((at.0 as f32, at.1 as f32, kind));
    }

    fn close(&mut self) {
        if let Some(last) = self.points.last_mut() {
            if last.2 != PT_MOVETO {
                last.2 |= PT_CLOSEFIGURE;
            }
        }
    }

    /// The figures as polygons (Béziers flattened), each with whether it
    /// was closed.
    pub fn polygons(&self) -> Vec<(Vec<(f32, f32)>, bool)> {
        let mut out: Vec<(Vec<(f32, f32)>, bool)> = Vec::new();
        let mut i = 0;
        while i < self.points.len() {
            let (x, y, kind) = self.points[i];
            match kind & !PT_CLOSEFIGURE {
                PT_MOVETO => out.push((vec![(x, y)], false)),
                PT_LINETO => {
                    if out.is_empty() {
                        out.push((Vec::new(), false));
                    }
                    out.last_mut().unwrap().0.push((x, y));
                }
                PT_BEZIERTO if i + 2 < self.points.len() => {
                    if out.is_empty() {
                        out.push((vec![(x, y)], false));
                    }
                    let figure = &mut out.last_mut().unwrap().0;
                    let from = *figure.last().unwrap();
                    let (c1, c2, to) = ((x, y), (self.points[i + 1].0, self.points[i + 1].1), (self.points[i + 2].0, self.points[i + 2].1));
                    flatten(from, c1, c2, to, figure);
                    i += 2;
                }
                _ => {}
            }
            if self.points[i].2 & PT_CLOSEFIGURE != 0 {
                if let Some(figure) = out.last_mut() {
                    figure.1 = true;
                }
            }
            i += 1;
        }
        out
    }

    /// The figures in sixteenths of a pixel, as Windows keeps a path
    /// (#1102): each point to the nearest sixteenth, the Béziers made
    /// lines as FlattenPath makes them there ([`fixed::flatten_bezier`]),
    /// each with whether it was closed.
    pub fn polygons16(&self) -> Vec<(Vec<P16>, bool)> {
        self.traces16().into_iter().map(|t| (t.points, t.closed)).collect()
    }

    /// [`polygons16`](Self::polygons16) with the direction a pen takes
    /// each line in ([`fixed::Trace`]): a curve's first line goes the way
    /// the curve starts and its last the way it ends.
    pub fn traces16(&self) -> Vec<fixed::Trace> {
        let mut out: Vec<fixed::Trace> = Vec::new();
        let at = |i: usize| point16((self.points[i].0, self.points[i].1));
        let start = |p: P16| fixed::Trace { points: vec![p], smooth: vec![false], ..fixed::Trace::default() };
        let mut i = 0;
        while i < self.points.len() {
            match self.points[i].2 & !PT_CLOSEFIGURE {
                PT_MOVETO => out.push(start(at(i))),
                PT_LINETO => {
                    match out.last_mut() {
                        Some(t) => {
                            t.points.push(at(i));
                            t.dirs.push(None);
                            t.smooth.push(false);
                        }
                        None => out.push(start(at(i))),
                    }
                }
                PT_BEZIERTO if i + 2 < self.points.len() => {
                    if out.is_empty() {
                        out.push(start(at(i)));
                    }
                    let t = out.last_mut().unwrap();
                    let f = |p: P16| (p.0 as f64, p.1 as f64);
                    let p = [*t.points.last().unwrap(), at(i), at(i + 1), at(i + 2)];
                    let before = t.points.len();
                    fixed::flatten_bezier(p.map(f), &mut t.points);
                    let lines = t.points.len() - before;
                    let (from, to) = fixed::bezier_tangents(p);
                    for k in 0..lines {
                        t.dirs.push(if lines == 1 { None } else if k + 1 == lines { to } else if k == 0 { from } else { None });
                        t.smooth.push(k + 1 < lines);
                    }
                    i += 2;
                }
                _ => {}
            }
            if self.points[i].2 & PT_CLOSEFIGURE != 0 {
                if let Some(t) = out.last_mut() {
                    t.closed = true;
                }
            }
            i += 1;
        }
        out
    }

    /// Béziers replaced by lines, in sixteenths as Windows' FlattenPath
    /// makes them (measured, caps1102: the `flat16` of 300 paths).
    fn flattened(&self) -> Path {
        let mut path = Path { open: self.open, points: Vec::new(), new_stroke: self.new_stroke, pos: self.pos };
        for (polygon, closed) in self.polygons16() {
            for (k, p) in polygon.iter().enumerate() {
                path.points.push((p.0 as f32 / 16.0, p.1 as f32 / 16.0, if k == 0 { PT_MOVETO } else { PT_LINETO }));
            }
            if closed {
                path.close();
            }
        }
        path
    }
}

// ── WidenPath (#315, #325): see `widen` ─────────────────────────────────

mod arc;
mod widen;
pub use widen::WidenPen;

/// A device point as the nearest sixteenth of a pixel.
fn point16(p: (f32, f32)) -> P16 {
    ((p.0 as f64 * 16.0 + 0.5).floor() as i32, (p.1 as f64 * 16.0 + 0.5).floor() as i32)
}

/// How a curve's points become whole device points.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Snap {
    /// A quarter of an ellipse (#339, #353, #1350), in GDI's 28.4 fixed
    /// point (sixteenths of a pixel): its ends go to the nearest
    /// sixteenth; each control point is its end (the first's the start,
    /// the second's the end) and the end's tangent, k times the ellipse's
    /// half axis along it ([`Oval`]'s U or V), less or more: that vector
    /// goes up to whole sixteenths (each coordinate to the next one
    /// above) before it is added or taken off. So on the screen's axes x
    /// goes away from the end and y towards it for an ellipse drawn
    /// counterclockwise (V, its logical up, points up), away from it for
    /// one drawn clockwise; a transform that mirrors turns U round and
    /// with it the rounding (measured, fill1349 `xf`, #1350: mirrored,
    /// Ellipse(6,7,26,22) has 662 sixteenths where the unmirrored one's
    /// mirrored would be 661). The path keeps those sixteenths (#1102:
    /// WidenPath and FlattenPath work on them, and a mapping of 16 to 1
    /// reads them back); GetPath gives every point to the nearest pixel,
    /// halves up. All 951 points of Wine's path tables taken on Windows
    /// come out right this way (Ellipse(20,20,40,40) of GM_ADVANCED: y =
    /// 24.477 is 30 − 5.5 = 24.5, 25, counterclockwise, and 30 − 5.5625,
    /// 24, clockwise).
    Fixed,
    /// Every point to the nearest sixteenth: a part of a quarter turn
    /// (measured, caps1102).
    Nearest,
}

/// An ellipse on the device as Windows lays out Ellipse, RoundRect's
/// corners and the arcs (#1350): its centre C and the half axes U, the
/// logical box's right, and V, its up for a figure drawn counterclockwise
/// (down for one drawn clockwise), device units; the point at angle `a`
/// of its frame (counterclockwise from U towards V) is C + cos a U +
/// sin a V. So a figure starts at the logical box's right and goes round
/// the logical way whatever the transform: mirrored, Ellipse(6,7,26,22)
/// starts at its left on the device (measured, fill1349 `xf`).
///
/// Under a transform that turns or shears it has its box's corners too
/// (`quad`, see [`Corners`]): Windows builds each whole quarter of it
/// from its own corner ([`quad_bezier`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Oval {
    c: (f64, f64),
    u: (f64, f64),
    v: (f64, f64),
    quad: Option<Corners>,
}

/// A device point in sixteenths of a pixel, as GDI's 28.4 fixed point
/// keeps it.
type Q16 = (i64, i64);

/// The corners of a shape's box on the device under a transform that
/// turns or shears, in sixteenths: K0 = C + U + V, K1 = C - U + V, K2 =
/// C - U - V and K3 = C + U - V ([`Oval`]'s centre and half axes).
type Quad = [Q16; 4];

/// How Windows builds the whole quarters of a turned [`Oval`]: each
/// from its corner `k` of the box, with the half axes `u` and `v` as whole
/// sixteenths (an Ellipse's U and V made whole upwards, a RoundRect's
/// corners' radii, [`Corners::round_rect`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Corners {
    k: Quad,
    u: Q16,
    v: Q16,
}

/// ceil(n / 2).
fn half_up(n: i64) -> i64 {
    (n + 1).div_euclid(2)
}

impl Corners {
    /// An Ellipse's: U and V half the box's sides, made whole sixteenths
    /// upwards.
    fn of(k: Quad) -> Corners {
        let half = |a: Q16, b: Q16| (half_up(a.0 - b.0), half_up(a.1 - b.1));
        Corners { k, u: half(k[0], k[1]), v: half(k[0], k[3]) }
    }

    /// The centre the parts of an arc that are not whole quarters are
    /// laid out round, and a Pie's: K2 + U + V, the whole half axes from
    /// the third corner (measured, fill1349 `xf`, #1355: turned 45
    /// degrees, Arc(5,5,18,18,…) is round (641,261) sixteenths where the
    /// box's middle is (640,260); all 558 Pies' centres).
    fn centre(&self) -> Q16 {
        (self.k[2].0 + self.u.0 + self.v.0, self.k[2].1 + self.u.1 + self.v.1)
    }

    /// The point at `p` of the frame for a part of an arc that is not a
    /// whole quarter: the centre plus p's x times U and its y times V, to
    /// the nearest sixteenth (halves up) (measured, fill1349 `xf`, #1355:
    /// all 4464 such points of the turned Arcs and Chords).
    fn nearest(&self, p: (f64, f64)) -> Q16 {
        let c = self.centre();
        let at = |c: i64, u: i64, v: i64| c + (p.0 * u as f64 + p.1 * v as f64 + 0.5).floor() as i64;
        (at(c.0, self.u.0, self.v.0), at(c.1, self.u.1, self.v.1))
    }

    /// A RoundRect's, its corners `ew` by `eh` in a box `w` by `h`
    /// (logical units, the corners at most the box): the radii are the
    /// whole U and V scaled by ew / w and eh / h, to the nearest
    /// sixteenth, halves away from 0 (measured, fill1349 `xf`, #1355: all
    /// 700 RoundRect paths of the probe; turned 45 degrees,
    /// RoundRect(5,5,18,18,8,6) has a U of (73.5,73.5) sixteenths, whole
    /// (74,74), and corners (46,46) wide, 74 · 8/13 = 45.54; and with
    /// corners 4 high, V (74,-73) gives (23,-22)).
    fn round_rect(self, ew: i64, w: i64, eh: i64, h: i64) -> Corners {
        let scale = |n: i64, e: i64, d: i64| {
            if d == 0 {
                return 0;
            }
            let m = (2 * (n * e).abs() + d) / (2 * d);
            if n < 0 { -m } else { m }
        };
        Corners { k: self.k, u: (scale(self.u.0, ew, w), scale(self.u.1, ew, w)), v: (scale(self.v.0, eh, h), scale(self.v.1, eh, h)) }
    }
}

impl Oval {
    fn at(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (self.c.0 + x * self.u.0 + y * self.v.0, self.c.1 + x * self.u.1 + y * self.v.1)
    }

    /// The frame's coordinates of the device point `p` (U and V the unit
    /// vectors); `p` itself for an oval of no area.
    fn frame_of(&self, p: (f64, f64)) -> (f64, f64) {
        let (d, (u, v)) = ((p.0 - self.c.0, p.1 - self.c.1), (self.u, self.v));
        let det = u.0 * v.1 - v.0 * u.1;
        if det == 0.0 {
            return p;
        }
        ((d.0 * v.1 - v.0 * d.1) / det, (u.0 * d.1 - d.0 * u.1) / det)
    }

    /// The oval whose box is the part `x0..x1` by `y0..y1` of this one's
    /// (its frame's coordinates, -1 to 1).
    fn part(&self, x: (f64, f64), y: (f64, f64)) -> Oval {
        let (hx, hy) = ((x.1 - x.0) / 2.0, (y.1 - y.0) / 2.0);
        let mid = self.at(((x.0 + x.1) / 2.0, (y.0 + y.1) / 2.0));
        Oval { c: mid, u: (self.u.0 * hx, self.u.1 * hx), v: (self.v.0 * hy, self.v.1 * hy), quad: None }
    }
}

/// A frame coordinate within rounding of a whole number as that number,
/// so cos and sin of a quarter turn put a point exactly on an axis.
fn clean(t: f64) -> f64 {
    if (t - t.round()).abs() < 1e-12 { t.round() } else { t }
}

/// A Bézier's four points, `f` in `oval`'s frame, as the path keeps them
/// the way `snap` says: device units that are whole sixteenths.
fn snap_bezier(f: [(f64, f64); 4], oval: &Oval, snap: Snap) -> [(f32, f32); 4] {
    let f = f.map(|(x, y)| (clean(x), clean(y)));
    let nearest = |p: (f64, f64)| ((p.0 * 16.0 + 0.5).floor() as i64, (p.1 * 16.0 + 0.5).floor() as i64);
    let to_f32 = |(x, y): (i64, i64)| (x as f32 / 16.0, y as f32 / 16.0);
    if snap == Snap::Nearest {
        if let Some(q) = oval.quad {
            return f.map(|p| to_f32(q.nearest(p)));
        }
        return f.map(|p| to_f32(nearest(oval.at(p))));
    }
    if let Some(points) = oval.quad.and_then(|q| quad_bezier(f, q)) {
        return points.map(to_f32);
    }
    // A margin for the error of cos and sin, so a value on a sixteenth
    // stays there.
    const MARGIN: f64 = 1e-6;
    let up = |w: (f64, f64)| ((w.0 * 16.0 - MARGIN).ceil() as i64, (w.1 * 16.0 - MARGIN).ceil() as i64);
    let ends = [nearest(oval.at(f[0])), nearest(oval.at(f[3]))];
    let control = |p: (f64, f64), end: (f64, f64), at: (i64, i64)| {
        let d = (p.0 - end.0, p.1 - end.1);
        let (m, axis) = if d.1.abs() < 1e-9 {
            (d.0, oval.u)
        } else if d.0.abs() < 1e-9 {
            (d.1, oval.v)
        } else {
            return nearest(oval.at(p));
        };
        let w = up((m.abs() * axis.0, m.abs() * axis.1));
        let s = if m < 0.0 { -1 } else { 1 };
        (at.0 + s * w.0, at.1 + s * w.1)
    };
    let fixed = [ends[0], control(f[1], f[0], ends[0]), control(f[2], f[3], ends[1]), ends[1]];
    fixed.map(to_f32)
}

/// A whole quarter of a turned [`Oval`] (`f` in its frame, from one axis
/// to the next), as Windows builds it from the quarter's own corner K of
/// the box ([`Corners`]; measured, fill1349 `xf`, #1355: all 1512
/// Ellipses and 700 RoundRects of the probe, every transform, both
/// directions, both pens): an end that is U (or V) from the corner is K
/// less or more the whole U, made whole sixteenths upward before the
/// sign, and each control point is its end less or more ceil(k U)
/// towards the corner. So the two quarters of an Ellipse that meet at the
/// middle of a side whose half is not whole sixteenths each have their
/// own end there: the path keeps the later one's start out and the
/// earlier one's end. None for a part that is not a quarter.
fn quad_bezier(f: [(f64, f64); 4], q: Corners) -> Option<[Q16; 4]> {
    let (a, b) = (f[0], f[3]);
    let corner = (a.0 + b.0, a.1 + b.1);
    let on_axes = |p: (f64, f64)| (p.0 == 0.0) != (p.1 == 0.0) && p.0.abs() + p.1.abs() == 1.0;
    if !on_axes(a) || !on_axes(b) || corner.0.abs() != 1.0 || corner.1.abs() != 1.0 {
        return None;
    }
    let k = q.k[match (corner.0 > 0.0, corner.1 > 0.0) {
        (true, true) => 0,
        (false, true) => 1,
        (false, false) => 2,
        (true, false) => 3,
    }];
    // The end at `p`: off the corner along U where p's x is 0, else
    // along V; and that axis.
    let end = |p: (f64, f64)| {
        if p.0 == 0.0 {
            let s = corner.0 as i64;
            ((k.0 - s * q.u.0, k.1 - s * q.u.1), q.u, s)
        } else {
            let s = corner.1 as i64;
            ((k.0 - s * q.v.0, k.1 - s * q.v.1), q.v, s)
        }
    };
    let control = |p: (f64, f64), c: (f64, f64)| {
        let (e, w, s) = end(p);
        // The control point's distance along the axis, k for a quarter.
        let m = (c.0 - p.0).abs().max((c.1 - p.1).abs());
        let w = ((m * w.0 as f64).ceil() as i64, (m * w.1 as f64).ceil() as i64);
        (e.0 + s * w.0, e.1 + s * w.1)
    };
    Some([end(a).0, control(a, f[1]), control(b, f[2]), end(b).0])
}

/// A Bézier's points for part of `oval` from angle `from` to `to` of its
/// frame (a quarter turn at most), with its start if `with_start` (Wine's
/// `PATH_DoArcPart`), made whole sixteenths by `snap`.
fn arc_part(out: &mut Vec<(f32, f32)>, oval: &Oval, from: f64, to: f64, with_start: bool, snap: Snap) {
    let half = (to - from) / 2.0;
    let (mut xs, mut ys) = ([from.cos(); 4], [from.sin(); 4]);
    if half.abs() > 1e-8 {
        let a = 4.0 / 3.0 * (1.0 - half.cos()) / half.sin();
        xs[1] = xs[0] - a * ys[0];
        ys[1] = ys[0] + a * xs[0];
        xs[3] = to.cos();
        ys[3] = to.sin();
        xs[2] = xs[3] + a * ys[3];
        ys[2] = ys[3] - a * xs[3];
    }
    let points = snap_bezier([(xs[0], ys[0]), (xs[1], ys[1]), (xs[2], ys[2]), (xs[3], ys[3])], oval, snap);
    out.extend_from_slice(&points[usize::from(!with_start)..]);
}

/// A cubic Bézier as lines (the points after `from`): its four points
/// rounded to whole device points, as a path keeps them, then
/// `bezier_lines`.
fn flatten(from: (f32, f32), c1: (f32, f32), c2: (f32, f32), to: (f32, f32), out: &mut Vec<(f32, f32)>) {
    let r = |p: (f32, f32)| (gdi_round(p.0 as f64), gdi_round(p.1 as f64));
    let points = bezier_lines([r(from), r(c1), r(c2), r(to)]);
    out.extend(points.iter().skip(1).map(|&(x, y)| (x as f32, y as f32)));
}

/// One cubic Bézier as the points of lines, its start first, the way GDI
/// flattens a path (Wine's `GDI_Bezier`, dlls/win32u/painting.c): in
/// sixteenths of a pixel, split in two at its middle (each midpoint
/// rounded half up) until each half is flat within a pixel, eight levels
/// at most; each piece adds its end point, rounded back to a whole pixel
/// (#341).
pub fn bezier_lines(points: [(i32, i32); 4]) -> Vec<(i32, i32)> {
    const SHIFT: i32 = 4;
    const PIXEL: i32 = 1 << SHIFT;
    let down = |v: i32| (v + (1 << (SHIFT - 1))) >> SHIFT;
    let mid = |a: (i32, i32), b: (i32, i32)| ((a.0 + b.0 + 1) / 2, (a.1 + b.1 + 1) / 2);
    // Wine's BezierCheck: the control points lie between the ends along
    // the curve's main direction, and within a pixel of the line from
    // the start at the slope of whole pixels.
    let flat = |p: &[(i32, i32); 4]| {
        let (dx, dy) = (p[3].0 - p[0].0, p[3].1 - p[0].1);
        // `a` along the main axis (x for a shallow line, y for a steep
        // one), `c` across it.
        let shallow = dy.abs() <= dx.abs();
        let (d_along, d_across) = if shallow { (dx, dy) } else { (dy, dx) };
        let a = |q: (i32, i32)| if shallow { q.0 } else { q.1 };
        let c = |q: (i32, i32)| if shallow { q.1 } else { q.0 };
        for k in [1, 2] {
            let between = if a(p[k]) < a(p[0]) { a(p[k]) >= a(p[3]) } else { a(p[k]) <= a(p[3]) };
            if !between {
                return false;
            }
        }
        let steps = down(d_along);
        if steps == 0 {
            return true;
        }
        let slope = d_across / steps;
        [1, 2].iter().all(|&k| (c(p[k]) - c(p[0]) - slope * down(a(p[k]) - a(p[0]))).abs() <= PIXEL)
    };
    fn split(p: [(i32, i32); 4], level: u32, out: &mut Vec<(i32, i32)>, flat: &dyn Fn(&[(i32, i32); 4]) -> bool, mid: &dyn Fn((i32, i32), (i32, i32)) -> (i32, i32), down: &dyn Fn(i32) -> i32) {
        if level == 0 || flat(&p) {
            if out.is_empty() {
                out.push((down(p[0].0), down(p[0].1)));
            }
            out.push((down(p[3].0), down(p[3].1)));
            return;
        }
        let mut a = p;
        let mut b = [(0, 0); 4];
        b[3] = p[3];
        b[2] = mid(p[2], p[3]);
        b[0] = mid(p[1], p[2]);
        b[1] = mid(b[0], b[2]);
        a[1] = mid(p[0], p[1]);
        a[2] = mid(a[1], b[0]);
        a[3] = mid(a[2], b[1]);
        b[0] = a[3];
        split(a, level - 1, out, flat, mid, down);
        split(b, level - 1, out, flat, mid, down);
    }
    let mut out = Vec::new();
    split(points.map(|(x, y)| (x << SHIFT, y << SHIFT)), 8, &mut out, &flat, &mid, &down);
    out
}

/// The spans `(y, x0, x1)` (half-open) a path fills, moved by `shift`:
/// its figures in sixteenths of a pixel (Béziers flattened, each
/// closed), filled as one, even-odd or (`winding`) nonzero, a pixel in
/// when its top left corner is ([`fixed::fill_rule`]). For whole points
/// that is the rule of the region CreatePolyPolygonRgn makes of them
/// (#326).
///
/// Measured (#1102, caps1102 "fill1102": 48 paths of curves, shapes and
/// crossing polygons in both modes, under transforms and a mapping;
/// "shape1102": every wide pen's pixels are FillPath of WidenPath).
pub fn fill_spans(path: &Path, shift: (i32, i32), winding: bool) -> Vec<(i32, i32, i32)> {
    let figures: Vec<Vec<P16>> =
        path.polygons16().into_iter().map(|(points, _)| points.into_iter().map(|(x, y)| (x + 16 * shift.0, y + 16 * shift.1)).collect::<Vec<_>>()).filter(|p| p.len() >= 2).collect();
    fixed::fill_rule(&figures, winding)
}

// ── Shapes in a path (#324) ──────────────────────────────────────────────
//
// As Windows records them, after Wine's path driver (dlls/win32u/path.c),
// whose output Wine's gdi32 path tests check against points taken on
// Windows: the corners in device units, the curves as Bézier quarter arcs.

/// A rectangle's corners in device units, top-left and bottom-right, less
/// the right and bottom edges in GM_COMPATIBLE; None for an empty one in
/// GM_COMPATIBLE (Wine's `PATH_CheckCorners`).
///
/// Measured (caps1102): GM_ADVANCED keeps the corners where the
/// transform puts them, to the sixteenth; GM_COMPATIBLE rounds them to
/// pixels first, in a mapping too. And a DC whose world transform was
/// once not the identity keeps the right and bottom edges for good,
/// back in GM_COMPATIBLE as well (`mode1102`: Ellipse(6,7,26,22) is 6
/// to 26 there and 6 to 25 on a fresh DC).
fn corners(attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32) -> Option<[(f64, f64); 2]> {
    let (a, b) = (path_point64(attrs, x1, y1), path_point64(attrs, x2, y2));
    let (c0, mut c1) = ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)));
    if !attrs.advanced {
        if c0.0 == c1.0 || c0.1 == c1.1 {
            return None;
        }
        if loses_edges(attrs) {
            c1 = (c1.0 - 1.0, c1.1 - 1.0);
        }
    }
    Some([c0, c1])
}

/// Whether a shape's box loses its right and bottom edges on this DC:
/// in GM_COMPATIBLE, unless its world transform was ever set to
/// something else than the identity (see [`corners`]).
fn loses_edges(attrs: &DcAttrs) -> bool {
    !attrs.advanced && !attrs.world_was_set
}

/// How the DC's pen places the box of an Ellipse, RoundRect, Arc, ArcTo,
/// Chord or Pie.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Frame {
    /// Any other pen: the box as [`corners`] gives it.
    Pen,
    /// A PS_INSIDEFRAME pen, half its width in logical units: the box
    /// moved in ([`inset_box`]).
    Inside(f64),
    /// The null pen: [`null_box`].
    Null,
}

impl Frame {
    fn of_inset(inset: Option<f64>) -> Frame {
        inset.map_or(Frame::Pen, Frame::Inside)
    }

    /// Half a PS_INSIDEFRAME pen's width, else 0: all a Rectangle takes
    /// from its pen (its path is the same with the null pen).
    fn inset(self) -> f64 {
        match self {
            Frame::Inside(inset) => inset,
            _ => 0.0,
        }
    }
}

/// The box of an Ellipse, RoundRect, Arc, ArcTo, Chord or Pie made with
/// the null pen, from the box `c` another pen has ([`corners`]): a
/// quarter of a pixel larger on every side, and where the box loses its
/// right and bottom edges, one more pixel smaller there first; None when
/// that leaves nothing. Under a transform that turns or shears the box is
/// [`turned_quad`]'s, which says where the null pen's is larger. It is
/// the other pens' box where the box's corners are not whole device
/// pixels (measured, fill1349 `xf`, #1350: mirrored and scaled by
/// 1.5 and 1.25, only Ellipse(8,8,50,40) of nine boxes, the one whose
/// corners land on whole pixels, has the null pen's larger box).
///
/// Measured (fill1349, #1349): Ellipse(5,5,25,20) is 5 to 24 by 5 to 19
/// with a pen and 4.75 to 23.25 by 4.75 to 18.25 with NULL_PEN in
/// GM_COMPATIBLE, 5 to 25 by 5 to 20 and 4.75 to 25.25 by 4.75 to 20.25
/// in GM_ADVANCED (and back in GM_COMPATIBLE after a transform); scaled
/// by 2 the quarter is still a quarter of a pixel, as in a mapping;
/// turned 30 degrees the two paths are the same; Ellipse(5,5,6,6) has no
/// path in GM_COMPATIBLE. So the null pen's fill, which is FillPath of
/// this path in every one of the 4312 pictures of the probe, is the
/// region CreateEllipticRgn makes in GM_COMPATIBLE, and in GM_ADVANCED
/// covers the pixels the pen would have drawn.
fn null_box(attrs: &DcAttrs, c: [(f64, f64); 2]) -> Option<[(f64, f64); 2]> {
    if turns(attrs) || c.iter().any(|p| p.0.fract() != 0.0 || p.1.fract() != 0.0) {
        return Some(c);
    }
    let less = if loses_edges(attrs) { 1.0 } else { 0.0 };
    let (c0, c1) = ((c[0].0 - 0.25, c[0].1 - 0.25), (c[1].0 - less + 0.25, c[1].1 - less + 0.25));
    (c1.0 >= c0.0 && c1.1 >= c0.1).then_some([c0, c1])
}

/// A shape's box as `corners`, for a PS_INSIDEFRAME pen moved in as
/// `inset_box` says, for the null pen as `null_box` says.
fn frame_corners(attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32, frame: Frame) -> Option<[(f64, f64); 2]> {
    let inset = match frame {
        Frame::Pen => return corners(attrs, x1, y1, x2, y2),
        Frame::Null => return null_box(attrs, corners(attrs, x1, y1, x2, y2)?),
        Frame::Inside(inset) => inset,
    };
    let (a, b) = (path_point64(attrs, x1, y1), path_point64(attrs, x2, y2));
    let (c0, c1) = ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)));
    if !attrs.advanced && (c0.0 == c1.0 || c0.1 == c1.1) {
        return None;
    }
    Some(inset_box(attrs, [c0, c1], inset))
}

/// Whether GM_ADVANCED's transform turns or shears the logical axes.
fn turns(attrs: &DcAttrs) -> bool {
    let l = linear(attrs);
    attrs.advanced && (l[1] != 0.0 || l[2] != 0.0)
}

/// Which way the logical box's right and down point on the device's
/// axes: in GM_ADVANCED as the transforms take them (-1 where one
/// mirrors), in GM_COMPATIBLE, whose figures go round the device's way,
/// right and down.
fn box_axes(attrs: &DcAttrs) -> (f64, f64) {
    if !attrs.advanced {
        return (1.0, 1.0);
    }
    let l = linear(attrs);
    (if l[0] < 0.0 { -1.0 } else { 1.0 }, if l[3] < 0.0 { -1.0 } else { 1.0 })
}

/// The [`Oval`] of the device box `c` (top left, bottom right) on a DC
/// whose transform keeps the axes, for a figure drawn `clockwise` or not.
fn box_oval(attrs: &DcAttrs, c: [(f64, f64); 2], clockwise: bool) -> Oval {
    let (sx, sy) = box_axes(attrs);
    let (hw, hh) = ((c[1].0 - c[0].0) / 2.0, (c[1].1 - c[0].1) / 2.0);
    let up = if clockwise { sy } else { -sy };
    Oval { c: ((c[0].0 + c[1].0) / 2.0, (c[0].1 + c[1].1) / 2.0), u: (sx * hw, 0.0), v: (0.0, up * hh), quad: None }
}

/// The logical box (for a PS_INSIDEFRAME pen, half its width `inset`,
/// moved in afterwards as [`inside_offsets`] says) on the device under a
/// transform that turns
/// or shears, as Windows lays it out (measured, fill1349 `xf`, #1355): the
/// logical top right, top left and bottom left corners (bottom right,
/// bottom left and top left for a figure drawn `clockwise`) where the
/// transform puts them, each to the nearest sixteenth, and the fourth the
/// parallelogram's, K0 - K1 + K2, not its own rounded point. So turned 45
/// degrees Rectangle(7,9,20,12) has (730,362) for its bottom right corner
/// at 730.51 sixteenths, and drawn clockwise (765,328) for its top right
/// at 764.45; all 252 Rectangles of the probe are Windows' this way.
///
/// The null pen's box is a quarter of a pixel larger where all four
/// corners are whole pixels (turned 90 degrees, and sheared where they
/// land on whole pixels): K0 and K2 apart by 4 sixteenths along the
/// device's x and y each, K1 and K3 with them, so U gains 4 along x and
/// V along y (turned 90, Ellipse(6,7,26,22): U (4,160) for (0,160), V
/// (120,4) for (120,0)).
fn turned_quad(attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32, inset: f64, clockwise: bool, null: bool) -> Quad {
    let (lo, hi) = ((f64::from(x1.min(x2)), f64::from(y1.min(y2))), (f64::from(x1.max(x2)), f64::from(y1.max(y2))));
    // Where a path keeps the corners: sixteenths in GM_ADVANCED, whole
    // pixels in GM_COMPATIBLE.
    let at = |(x, y): (f64, f64)| {
        let (dx, dy) = path_point64(attrs, x as i32, y as i32);
        ((dx * 16.0).round() as i64, (dy * 16.0).round() as i64)
    };
    let (top, bottom) = if clockwise { (hi.1, lo.1) } else { (lo.1, hi.1) };
    let (k0, k1, k2) = (at((hi.0, top)), at((lo.0, top)), at((lo.0, bottom)));
    let mut q = [k0, k1, k2, (k0.0 - k1.0 + k2.0, k0.1 - k1.1 + k2.1)];
    if let Some((d0, d1)) = inside_offsets(attrs, inset, hi.0 - lo.0, hi.1 - lo.1, clockwise) {
        q = [(k0.0 + d0.0, k0.1 + d0.1), (k1.0 + d1.0, k1.1 + d1.1), (q[2].0 - d0.0, q[2].1 - d0.1), (q[3].0 - d1.0, q[3].1 - d1.1)];
    }
    if null && q.iter().all(|p| p.0 % 16 == 0 && p.1 % 16 == 0) {
        let away = |d: i64| if d >= 0 { 4 } else { -4 };
        let (a, b) = (away(k0.0 - k2.0), away(k0.1 - k2.1));
        for (p, (sa, sb)) in q.iter_mut().zip([(1, 1), (-1, 1), (-1, -1), (1, -1)]) {
            *p = (p.0 + sa * a, p.1 + sb * b);
        }
    }
    q
}

/// How far a PS_INSIDEFRAME pen moves a [`turned_quad`]'s first two
/// corners in, in sixteenths (the third and fourth move by the opposite):
/// None where it leaves the box as it is.
///
/// Measured (caps1032 `inside1234`, #1234: CreatePen's PS_INSIDEFRAME
/// pens 1 to 12 wide, six boxes, turned 20, 30, 45 and 120 degrees,
/// turned and scaled by 1.5, sheared, both arc directions; all 780
/// Rectangles that move in): Windows does not transform the moved-in box.
/// It rounds the call's box as ever, three corners and the fourth
/// derived, and moves each corner by its own vector: the logical
/// (-d, d) and (d, d) for the first two (d half the pen's width, the
/// logical down negated for a figure drawn `clockwise`) where the
/// transform's linear part puts them, in sixteenths, each coordinate
/// rounded as floor(v + 3/4) (a fraction above a quarter goes up: turned
/// 30 degrees a pen of 7 moves the top left corner by 20.497 and 76.497,
/// (21,77); a pen of 11 by 32.21 and 120.21, (32,120)); the third and
/// fourth corners by those negated, so every box of a pen has the same
/// moves. A pen wider or higher than the logical box leaves the box; so
/// does CreatePen's pen one pixel wide on the device, which is not an
/// inside frame at all ([`inside_moves`]).
fn inside_offsets(attrs: &DcAttrs, inset: f64, w: f64, h: f64, clockwise: bool) -> Option<(Q16, Q16)> {
    if inset == 0.0 || 2.0 * inset > w || 2.0 * inset > h {
        return None;
    }
    let moved = |x: f64, y: f64| {
        let p = vector_to_device(attrs, x, y);
        (p.0 * 16.0, p.1 * 16.0)
    };
    let down = if clockwise { -inset } else { inset };
    let round = |v: (f64, f64)| ((v.0 + 0.75).floor() as i64, (v.1 + 0.75).floor() as i64);
    Some((round(moved(-inset, down)), round(moved(inset, down))))
}

/// The [`Oval`] of a [`turned_quad`]: C the middle of K0 and K2, U and V
/// half its sides (measured, fill1349 `xf`, #1350: turned 30 degrees,
/// Ellipse(6,7,26,22) starts at (884,409) sixteenths, the middle of the
/// corners (944,305) and (824,513) of Rectangle(6,7,26,22)).
fn quad_oval(q: Quad) -> Oval {
    let half = |a: Q16, b: Q16| ((a.0 - b.0) as f64 / 32.0, (a.1 - b.1) as f64 / 32.0);
    Oval { c: ((q[0].0 + q[2].0) as f64 / 32.0, (q[0].1 + q[2].1) as f64 / 32.0), u: half(q[0], q[1]), v: half(q[0], q[3]), quad: Some(Corners::of(q)) }
}

/// The [`Oval`] of a shape's box under a transform that turns or shears
/// ([`turned_quad`]).
fn turned_oval(attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32, frame: Frame, clockwise: bool) -> Oval {
    quad_oval(turned_quad(attrs, x1, y1, x2, y2, frame.inset(), clockwise, frame == Frame::Null))
}

/// A PS_INSIDEFRAME pen's box on a DC whose transform keeps the axes,
/// where its moves make it a parallelogram: [`turned_quad`]'s, which it
/// is everywhere, but most moves are whole sixteenths, and then it is the
/// box [`inset_box`] moves in. None for another pen and where it is a box.
///
/// Measured (caps1032 `inside1372`, #1372): scaled by 1.45, ExtCreatePen's
/// pen of 1 moves Rectangle(6,7,26,22)'s corners (603,162) (139,162)
/// (139,510) (603,510) sixteenths by (-11,12) and (12,12), each
/// coordinate of 11.6 as floor(v + 3/4), and the other two by those
/// negated: (592,174) (151,174) (150,498) (591,498). In a mapping of
/// 1.45 the corners are whole pixels first, (608,160) and so on.
fn skewed_inside(attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32, frame: Frame, clockwise: bool) -> Option<Quad> {
    let Frame::Inside(inset) = frame else { return None };
    if turns(attrs) {
        return None;
    }
    let q = turned_quad(attrs, x1, y1, x2, y2, inset, clockwise, false);
    let boxed = |a: Q16, b: Q16| a.0 == b.0 || a.1 == b.1;
    let square = (0..4).all(|i| boxed(q[i], q[(i + 1) % 4]));
    (!square).then_some(q)
}

/// The quad of a shape's box where it is not a box on the device: under
/// a transform that turns or shears ([`turned_quad`]), or
/// [`skewed_inside`]'s.
fn shape_quad(attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32, frame: Frame, clockwise: bool) -> Option<Quad> {
    if turns(attrs) {
        return Some(turned_quad(attrs, x1, y1, x2, y2, frame.inset(), clockwise, frame == Frame::Null));
    }
    skewed_inside(attrs, x1, y1, x2, y2, frame, clockwise)
}

/// The device box `c` (top left, bottom right) on a DC whose transform
/// keeps the axes as a [`Quad`] in sixteenths, for a figure drawn
/// `clockwise` or not: K0 its logical top right ([`box_oval`]'s C + U + V,
/// wherever a transform that mirrors puts it), K1 top left, K2 bottom
/// left, K3 bottom right.
fn box_quad(attrs: &DcAttrs, c: [(f64, f64); 2], clockwise: bool) -> Quad {
    let (sx, sy) = box_axes(attrs);
    let up = if clockwise { sy } else { -sy };
    let q16 = |v: f64| (v * 16.0 + 0.5).floor() as i64;
    let (l, t, r, b) = (q16(c[0].0), q16(c[0].1), q16(c[1].0), q16(c[1].1));
    let (xu, xd) = if sx < 0.0 { (l, r) } else { (r, l) };
    let (yv, yd) = if up < 0.0 { (t, b) } else { (b, t) };
    [(xu, yv), (xd, yv), (xd, yd), (xu, yd)]
}

/// The [`Oval`] of an Ellipse's or RoundRect's box as the DC's pen
/// places it (`frame_corners`, or a [`shape_quad`]'s); None for none.
///
/// Its whole quarters are built from the box's corners as a turned box's
/// are ([`quad_bezier`]) also where the transform keeps the axes
/// (measured, caps1032 `inside1372`, #1384: scaled by 1.45,
/// Ellipse(5,9,30,20) is 116 to 696 by 209 to 464 sixteenths, V half_up
/// of 255, so its right end is (696,337), 128 down from the top right
/// corner, its left (116,336), 128 up from the bottom left, and each
/// quarter's control points ceil(k·128) = 71 from its own end: (696,266)
/// and (116,266); the box's middle, 336.5, would put both ends at 337;
/// every Ellipse and RoundRect path of the probe without a turn).
fn shape_oval(attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32, frame: Frame, clockwise: bool) -> Option<Oval> {
    if let Some(q) = shape_quad(attrs, x1, y1, x2, y2, frame, clockwise) {
        return Some(quad_oval(q));
    }
    let c = frame_corners(attrs, x1, y1, x2, y2, frame)?;
    Some(quad_oval(box_quad(attrs, c, clockwise)))
}

/// A shape's device box (top left, bottom right) drawn with a
/// PS_INSIDEFRAME pen (#429): moved in by `inset`, half the pen's width,
/// each way, as the pen's width goes on the device. Windows keeps it in
/// its 28.4 fixed point, so a pen of 9 puts it half a pixel in, and it
/// has no GM_COMPATIBLE lost right and bottom edge: Rectangle(20,20,80,60)
/// is (25,25)-(75,55) for a pen of 10 and (24.5,24.5)-(75.5,55.5) for one
/// of 9 (widened: 20 to 80 and 20 to 60 both times). A pen wider than
/// the box leaves a line through its middle.
fn inset_box(attrs: &DcAttrs, c: [(f64, f64); 2], inset: f64) -> [(f64, f64); 2] {
    let l = linear(attrs).map(f64::from);
    let (dx, dy) = (l[0].hypot(l[1]) * inset, l[2].hypot(l[3]) * inset);
    let inward = |lo: f64, hi: f64, d: f64| {
        let (lo, hi) = (lo + d, hi - d);
        if lo > hi {
            let mid = (lo + hi) / 2.0;
            (mid, mid)
        } else {
            (lo, hi)
        }
    };
    let ((l0, r0), (t0, b0)) = (inward(c[0].0, c[1].0, dx), inward(c[0].1, c[1].1, dy));
    [(l0, t0), (r0, b0)]
}

/// Rectangle's box: [`frame_corners`], or the whole box when a
/// PS_INSIDEFRAME pen is wider than it (see [`add_rectangle`]).
fn rect_corners(attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32, frame: Frame) -> Option<[(f64, f64); 2]> {
    if let Frame::Inside(inset) = frame {
        let (a, b) = (path_point64(attrs, x1, y1), path_point64(attrs, x2, y2));
        let (c0, c1) = ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)));
        let l = linear(attrs).map(f64::from);
        let (dx, dy) = (l[0].hypot(l[1]) * inset, l[2].hypot(l[3]) * inset);
        if 2.0 * dx > c1.0 - c0.0 || 2.0 * dy > c1.1 - c0.1 {
            return (attrs.advanced || (c0.0 != c1.0 && c0.1 != c1.1)).then_some([c0, c1]);
        }
    }
    frame_corners(attrs, x1, y1, x2, y2, frame)
}

/// Half the width of the DC's pen (logical units) if it is a
/// PS_INSIDEFRAME pen that draws a shape inside its box (#429); None for
/// another pen, which leaves the box as it is.
///
/// Measured (caps1032 `inside1372`, #1372: CreatePen's and ExtCreatePen's
/// geometric PS_INSIDEFRAME pens 0 to 5 wide in MM_TEXT, under 29 world
/// transforms, 9 mappings and 3 of both): ExtCreatePen's geometric pen always moves
/// the box in, by half its width, so one of width 0 by nothing, its box
/// keeping its right and bottom edges in GM_COMPATIBLE as a moved-in box
/// does (Rectangle(6,7,26,22) is 6 to 26 by 7 to 22 where CreatePen's
/// is 6 to 25 by 7 to 21). CreatePen's moves it only when the pen is
/// wider than a pixel on the device ([`inside_moves`]); otherwise it is
/// any one-pixel pen, the box not moved and its edges lost in
/// GM_COMPATIBLE.
fn inside_frame(ctx: &ApiContext, attrs: &DcAttrs) -> Option<f64> {
    match ctx.shared.borrow().gdi.objects.get(&attrs.pen) {
        Some(GdiObject::Pen(pen)) if pen.style & gdipen::PS_STYLE_MASK == gdipen::PS_INSIDEFRAME => {
            let geometric = pen.ext.is_some() && pen.style & gdipen::PS_TYPE_MASK == gdipen::PS_GEOMETRIC;
            (geometric || inside_moves(attrs, pen.width)).then(|| f64::from(pen.width.max(0)) / 2.0)
        }
        _ => None,
    }
}

/// Whether CreatePen's PS_INSIDEFRAME pen `width` wide moves a shape's
/// box in: when it is more than a pixel wide on the device, its width in
/// sixteenths rounded and then to whole pixels, halves up (as a pen is
/// drawn, [`DcAttrs::pen_size`]). Without a world transform (GM_COMPATIBLE,
/// or GM_ADVANCED's identity) the width counts along x alone; under one
/// the longer of the logical axes counts (measured, caps1032
/// `inside1372`, #1372: a pen of 1 moves nothing in MM_TEXT, scaled by
/// 1.45 (23.2 sixteenths), sheared by the whole of y (the y axis 1.414
/// long), turned (#1234) or flipped; it moves the box scaled by 1.49
/// (23.84), by 0.5 across and 2 down, and by 2 across and 0.5 down turned
/// 30 degrees; a pen of 2 moves nothing scaled by a half, nor in a
/// mapping of 0.5 across and 1.5 or 2 down, nor in GM_ADVANCED's
/// identity with that mapping, where the same scale as a world transform
/// moves a pen of 1).
fn inside_moves(attrs: &DcAttrs, width: i32) -> bool {
    attrs.pen_width(width) > 1
}

/// How the DC's pen places a shape's box in a path: [`Frame`].
fn pen_frame(ctx: &ApiContext, attrs: &DcAttrs) -> Frame {
    match ctx.shared.borrow().gdi.objects.get(&attrs.pen) {
        Some(GdiObject::Pen(pen)) if pen.style & gdipen::PS_STYLE_MASK == gdipen::PS_NULL => Frame::Null,
        _ => Frame::of_inset(inside_frame(ctx, attrs)),
    }
}

/// Rectangle: four lines from the top-right corner, counterclockwise on
/// the screen (clockwise with AD_CLOCKWISE), closed. `inset`: see
/// `frame_corners`.
///
/// A PS_INSIDEFRAME pen wider than the box (either way) leaves the whole
/// box, its right and bottom edges kept, not moved in at all (measured,
/// caps1196 `rect1196`: pen 5 in Rectangle(20,10,24,50) is 20 to 24 by
/// 10 to 50, pen 4 the line x = 22 from 12 to 48).
///
/// Under a world transform that turns or shears, the box (moved in by
/// `inset` logical units) is [`turned_quad`]'s, from its first corner
/// (caps1196 `rect1196`, turned 30 degrees: Rectangle(10,12,41,33) from
/// (45.5,30.875), its top right corner; fill1349 `xf`, #1355: turned 45
/// degrees its fourth corner is the parallelogram's).
fn add_rectangle(path: &mut Path, attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32, frame: Frame) {
    // The null pen's Rectangle is any pen's.
    let frame = if frame == Frame::Null { Frame::Pen } else { frame };
    let points = if let Some(q) = shape_quad(attrs, x1, y1, x2, y2, frame, attrs.arc_direction == 2) {
        // In the order the figure goes: for AD_CLOCKWISE the quad starts
        // at the bottom right already.
        q.map(|(x, y)| (x as f64 / 16.0, y as f64 / 16.0))
    } else {
        // The logical box's top right, top left, bottom left and bottom
        // right corners, wherever a transform that mirrors puts them
        // (measured, fill1349 `xf`: mirrored, Rectangle(6,7,26,22) starts
        // at its left on the device, flipped at its bottom).
        let Some([c0, c1]) = rect_corners(attrs, x1, y1, x2, y2, frame) else { return };
        let (sx, sy) = box_axes(attrs);
        let (r, l) = if sx < 0.0 { (c0.0, c1.0) } else { (c1.0, c0.0) };
        let (t, b) = if sy < 0.0 { (c1.1, c0.1) } else { (c0.1, c1.1) };
        let mut points = [(r, t), (l, t), (l, b), (r, b)];
        if attrs.arc_direction == 2 {
            points.reverse();
        }
        points
    };
    for (i, &p) in points.iter().enumerate() {
        let p = (p.0 as f32, p.1 as f32);
        if i == 0 {
            path.begin(p);
        } else {
            path.line(p);
        }
    }
    path.close();
}

/// The quarter turns of an [`Oval`]'s frame, from U towards V.
const QUARTERS: [(f64, f64); 4] = {
    use core::f64::consts::{FRAC_PI_2, PI};
    [(0.0, FRAC_PI_2), (FRAC_PI_2, PI), (PI, 3.0 * FRAC_PI_2), (3.0 * FRAC_PI_2, 2.0 * PI)]
};

/// Adds `points` with their types and closes the figure.
fn push_closed(path: &mut Path, points: Vec<(f32, f32)>, kind: impl Fn(usize) -> u8) {
    for (i, &p) in points.iter().enumerate() {
        path.points.push((p.0, p.1, kind(i)));
    }
    path.close();
}

/// Ellipse: four quarter-turn Béziers of its [`Oval`] from the middle of
/// the logical box's right side, round the way the arc direction says in
/// logical units, closed. Each point is the rounded point of the ellipse
/// (as an arc's are), not an offset from a side: so the last point is
/// the first, where Wine's offsets from the bottom left a box of odd
/// height a pixel short (Windows: (39,30) both ends for
/// Ellipse(20,20,40,40)).
fn add_ellipse(path: &mut Path, attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32, frame: Frame) {
    let Some(oval) = shape_oval(attrs, x1, y1, x2, y2, frame, attrs.arc_direction == 2) else { return };
    let mut points = Vec::with_capacity(13);
    for &(from, to) in QUARTERS.iter() {
        arc_part(&mut points, &oval, from, to, false, Snap::Fixed);
    }
    // The figure starts where its last quarter ends (a turned oval's
    // first quarter has its own start, which the path leaves out).
    points.insert(0, points[points.len() - 1]);
    push_closed(path, points, |i| if i == 0 { PT_MOVETO } else { PT_BEZIERTO });
}

/// RoundRect: a quarter of the corners' ellipse at each corner (its size
/// in device units, at most the rectangle's), joined by lines; a Rectangle
/// if a size is zero. On Windows a corner size cut to zero by a flat
/// rectangle makes both zero: the corners' points are the rectangle's.
///
/// In GM_COMPATIBLE Windows lays the corners out in the whole rectangle
/// (the corners' size at most its size) and then squeezes the figure
/// into the rectangle less its right and bottom edges, so the corners
/// shrink with it: RoundRect(60,60,35,45,5,2) has its top left corner's
/// top at 35 + 2.5 · 24/25 = 37.4, which is 37 on Windows, where a
/// corner of 5 in the smaller rectangle puts it at 37.5, 38 (#339).
#[allow(clippy::too_many_arguments)]
fn add_round_rect(path: &mut Path, attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32, ew: i32, eh: i32, frame: Frame) {
    if ew == 0 || eh == 0 {
        return add_rectangle(path, attrs, x1, y1, x2, y2, frame);
    }
    let clockwise = attrs.arc_direction == 2;
    let Some((oval, fx, fy)) = round_rect_oval(attrs, [x1, y1, x2, y2], ew, eh, frame, clockwise) else { return };
    // Each corner's ellipse is the part of the box's oval at that corner:
    // the logical box's top right, top left, bottom left and bottom right
    // (for AD_CLOCKWISE bottom right, bottom left, top left, top right),
    // so the figure starts on the logical right side wherever the
    // transform puts it.
    let (x, y) = ((1.0 - 2.0 * fx, 1.0), (1.0 - 2.0 * fy, 1.0));
    let (xn, yn) = ((-1.0, -x.0), (-1.0, -y.0));
    let mut corners = [oval.part(x, y), oval.part(xn, y), oval.part(xn, yn), oval.part(x, yn)];
    if let Some(q) = oval.quad {
        // Each corner is built from the box's corner with the corners'
        // radii ([`Corners::round_rect`]; the call's box, also for a
        // PS_INSIDEFRAME pen, whose moved-in U and V it scales: measured,
        // caps1032 `inside1234`, #1234, all 864 such RoundRects under a
        // turn; `inside1372`, #1384, all of them without one, where the
        // corners shrink with a box less its right and bottom edges too:
        // caps1102, RoundRect(8,8,50,40,20,14) in GM_COMPATIBLE has V 248
        // sixteenths and corners 248 · 14/32 = 108.5, 109, high). A flat
        // box without a turn has no corners.
        let (w, h) = ((i64::from(x2) - i64::from(x1)).abs(), (i64::from(y2) - i64::from(y1)).abs());
        let (ew, eh) = if (w == 0 || h == 0) && !turns(attrs) { (0, 0) } else { (i64::from(ew).abs().min(w), i64::from(eh).abs().min(h)) };
        let radii = q.round_rect(ew, w, eh, h);
        for c in &mut corners {
            c.quad = Some(radii);
        }
    }
    let mut points = Vec::with_capacity(16);
    for (corner, &(from, to)) in corners.iter().zip(QUARTERS.iter()) {
        arc_part(&mut points, corner, from, to, true, Snap::Fixed);
    }
    push_closed(path, points, |i| match i {
        0 => PT_MOVETO,
        4 | 8 | 12 => PT_LINETO,
        _ => PT_BEZIERTO,
    });
}

/// RoundRect's [`Oval`] (its whole box's) and its corners' width and
/// height as parts of the box's (at most 1).
fn round_rect_oval(attrs: &DcAttrs, a: [i32; 4], ew: i32, eh: i32, frame: Frame, clockwise: bool) -> Option<(Oval, f64, f64)> {
    let [x1, y1, x2, y2] = a;
    // The parts only place the corners' frames; their points are the
    // box's corners' (`add_round_rect`).
    let part = |e: i32, d: i32| if d == 0 { 0.0 } else { f64::from(e.unsigned_abs().min(d.unsigned_abs())) / f64::from(d.unsigned_abs()) };
    Some((shape_oval(attrs, x1, y1, x2, y2, frame, clockwise)?, part(ew, x2 - x1), part(eh, y2 - y1)))
}

/// What follows an arc in a path.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ArcEnd {
    /// ArcTo and AngleArc: a line from the current position to the arc,
    /// and the current position moves to its end.
    To,
    Arc,
    /// Closed.
    Chord,
    /// A line to the centre, closed.
    Pie,
}

/// Arc, ArcTo, Chord and Pie: the ellipse in the logical rectangle from
/// the ray through `start` to the ray through `end`, `clockwise` or not,
/// as one Bézier per quadrant it crosses, built as Windows builds them
/// (`arc`, #1193). The first starts the figure (a line to it for ArcTo).
#[allow(clippy::too_many_arguments)]
fn add_arc(path: &mut Path, attrs: &DcAttrs, rect: [i32; 4], start: (i32, i32), end: (i32, i32), clockwise: bool, kind: ArcEnd, frame: Frame) {
    if rect[0] == rect[2] || rect[1] == rect[3] {
        return;
    }
    // The radials are taken in the whole box, whatever the pen
    // (measured, caps1102: a PS_INSIDEFRAME pen's arc starts at the same
    // angle of its smaller ellipse), and where the transform puts it and
    // them, unrounded (in a mapping of 1.25 by 1.5 the arc of
    // (6,7,26,22) from the radial through (26,8) starts at 479,237
    // sixteenths; whole pixels would make it 476,234). GM_ADVANCED takes
    // the arc's direction, and the axes the radials are read on, in
    // logical units ([`Oval`]): a transform that mirrors turns the arc
    // round on the device (measured, thin1197 `adv-mirror`: each arc is
    // the unmirrored one's mirrored; fill1349 `xf`, #1350: so is a
    // radial on an axis, whose Bézier of no length stays at the logical
    // start).
    let exact = |x: i32, y: i32| to_device64(attrs, x as f64, y as f64);
    let whole = if turns(attrs) {
        let (lx, ly) = ((f64::from(rect[0]) + f64::from(rect[2])) / 2.0, (f64::from(rect[1]) + f64::from(rect[3])) / 2.0);
        let (hw, hh) = ((f64::from(rect[2]) - f64::from(rect[0])).abs() / 2.0, (f64::from(rect[3]) - f64::from(rect[1])).abs() / 2.0);
        let c = to_device64(attrs, lx, ly);
        let (u, v) = (vector_to_device(attrs, hw, 0.0), vector_to_device(attrs, 0.0, if clockwise { hh } else { -hh }));
        Oval { c, u, v, quad: None }
    } else {
        let (a, b) = (exact(rect[0], rect[1]), exact(rect[2], rect[3]));
        box_oval(attrs, [(a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1))], clockwise)
    };
    if whole.u.0.hypot(whole.u.1) == 0.0 || whole.v.0.hypot(whole.v.1) == 0.0 {
        return;
    }
    let radial = |p: (i32, i32)| whole.frame_of(exact(p.0, p.1));
    let arc = arc::between_radials(radial(start), radial(end));
    let oval = if turns(attrs) {
        turned_oval(attrs, rect[0], rect[1], rect[2], rect[3], frame, clockwise)
    } else {
        // The corners as a path keeps points: whole pixels in
        // GM_COMPATIBLE, sixteenths in GM_ADVANCED (measured, caps1102
        // "box1102"). A PS_INSIDEFRAME pen's arc is of the box moved in
        // (and not less its right and bottom edges); GM_COMPATIBLE leaves
        // out the right and bottom edges; the null pen's box is `null_box`
        // of that one (fill1349: Arc and ArcTo as Chord and Pie, no path
        // at all for Arc(10,10,11,30,…) in GM_COMPATIBLE).
        let f = |x: i32, y: i32| path_point64(attrs, x, y);
        let (a, b) = (f(rect[0], rect[1]), f(rect[2], rect[3]));
        let mut c = [(a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1))];
        if let Frame::Inside(inset) = frame {
            c = inset_box(attrs, c, inset);
        } else if loses_edges(attrs) {
            c[1] = (c[1].0 - 1.0, c[1].1 - 1.0);
        }
        if frame == Frame::Null {
            let Some(b) = null_box(attrs, c) else { return };
            c = b;
        }
        box_oval(attrs, c, clockwise)
    };
    // A Pie's centre is the middle of the ellipse's box, kept to the
    // sixteenth (measured, caps1102: (28,24) for Pie(10,12,47,37) and
    // (15.5,14) for Pie(6,7,26,22); (58,60.5) for Pie(52,54,65,68), which
    // GetPath gives as (58,61)).
    // Under a turn [`Corners::centre`].
    let centre = match oval.quad {
        Some(q) => (q.centre().0 as f32 / 16.0, q.centre().1 as f32 / 16.0),
        None => (oval.c.0 as f32, oval.c.1 as f32),
    };
    if kind == ArcEnd::To {
        path.start_stroke();
    }
    push_arc(path, &oval, &arc, kind == ArcEnd::To);
    match kind {
        ArcEnd::To => path.update_pos(),
        ArcEnd::Arc => {}
        ArcEnd::Chord => path.close(),
        ArcEnd::Pie => {
            path.points.push((centre.0, centre.1, PT_LINETO | PT_CLOSEFIGURE));
        }
    }
}

/// AngleArc (an ArcTo round `centre`, Wine's pathdrv_AngleArc): its
/// circle's box whole, also in GM_COMPATIBLE (Windows' 100-pixel circle
/// round (300,300) starts at (371,229), not (370,229)), its arc from the
/// angles as they are (`arc::from_angles`), counterclockwise on the
/// device for a sweep that is not negative.
fn add_angle_arc(path: &mut Path, attrs: &DcAttrs, centre: (i32, i32), r: i32, start: f32, sweep: f32) {
    let f = |x: i32, y: i32| path_point64(attrs, x, y);
    let (a, b) = (f(centre.0.wrapping_sub(r), centre.1.wrapping_sub(r)), f(centre.0.wrapping_add(r), centre.1.wrapping_add(r)));
    let c = [(a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1))];
    if c[0].0 == c[1].0 || c[0].1 == c[1].1 {
        return;
    }
    path.start_stroke();
    let (hw, hh) = ((c[1].0 - c[0].0) / 2.0, (c[1].1 - c[0].1) / 2.0);
    let v = if sweep < 0.0 { hh } else { -hh };
    let oval = Oval { c: ((c[0].0 + c[1].0) / 2.0, (c[0].1 + c[1].1) / 2.0), u: (hw, 0.0), v: (0.0, v), quad: None };
    push_arc(path, &oval, &arc::from_angles(start as f64, sweep as f64), true);
    path.update_pos();
}

/// An arc's Béziers (`arc`, on the unit circle in its frame) put on
/// `oval`: the quarters strictly inside it with an Ellipse's control
/// points (`Snap::Fixed`), the rest every point to the nearest sixteenth
/// (measured, caps1193). Its first point is a line for ArcTo
/// (`line_first`), else it starts a figure.
fn push_arc(path: &mut Path, oval: &Oval, arc: &arc::UnitArc, line_first: bool) {
    for (i, (piece, &inner)) in arc.pieces.iter().zip(&arc.inner).enumerate() {
        let snap = if inner { Snap::Fixed } else { Snap::Nearest };
        let points = snap_bezier(*piece, oval, snap);
        for (j, &p) in points.iter().enumerate().skip(usize::from(i > 0)) {
            let kind = match (i, j) {
                (0, 0) if line_first => PT_LINETO,
                (0, 0) => PT_MOVETO,
                _ => PT_BEZIERTO,
            };
            path.points.push((p.0, p.1, kind));
        }
    }
}

// ── Transforms ───────────────────────────────────────────────────────────

/// `a` then `b` (XFORMs, as CombineTransform).
pub fn combine(a: &[f32; 6], b: &[f32; 6]) -> [f32; 6] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

/// Page space to device units (the mapping mode).
fn page_to_device(attrs: &DcAttrs, x: f64, y: f64) -> (f64, f64) {
    let (wo, vo) = (attrs.window_org, attrs.viewport_org);
    if attrs.map_mode == 1 {
        return (x - wo.0 as f64 + vo.0 as f64, y - wo.1 as f64 + vo.1 as f64);
    }
    let we = (if attrs.window_ext.0 == 0 { 1 } else { attrs.window_ext.0 }, if attrs.window_ext.1 == 0 { 1 } else { attrs.window_ext.1 });
    (
        (x - wo.0 as f64) * attrs.viewport_ext.0 as f64 / we.0 as f64 + vo.0 as f64,
        (y - wo.1 as f64) * attrs.viewport_ext.1 as f64 / we.1 as f64 + vo.1 as f64,
    )
}

/// A logical point in device units (relative to the DC), unrounded: a
/// mirrored DC's mirrored (#805).
pub(crate) fn to_device64(attrs: &DcAttrs, x: f64, y: f64) -> (f64, f64) {
    let w = attrs.world_fixed();
    let (x, y) = page_to_device(attrs, x * w[0] + y * w[2] + w[4], x * w[1] + y * w[3] + w[5]);
    (attrs.mirror_xf(x), y)
}

/// A logical point in device units (relative to the DC), unrounded.
pub fn to_device(attrs: &DcAttrs, x: f32, y: f32) -> (f32, f32) {
    let (x, y) = to_device64(attrs, x as f64, y as f64);
    (x as f32, y as f32)
}

/// A logical point as a path keeps it (measured, caps1102): in
/// GM_ADVANCED where the transform puts it, to the nearest sixteenth of
/// a pixel; in GM_COMPATIBLE on the nearest whole pixel, in a mapping
/// too.
fn path_point64(attrs: &DcAttrs, x: i32, y: i32) -> (f64, f64) {
    let (dx, dy) = to_device64(attrs, x as f64, y as f64);
    if attrs.advanced {
        ((dx * 16.0 + 0.5).floor() / 16.0, (dy * 16.0 + 0.5).floor() / 16.0)
    } else {
        (gdi_round(dx) as f64, gdi_round(dy) as f64)
    }
}

/// Rectangle's box with a one-pixel pen in GM_ADVANCED under a world
/// transform that keeps the axes, on the device relative to the DC: each
/// corner where its path puts it (to the sixteenth), rounded up to a whole
/// pixel (measured, caps1032 `inside1372`, #1385: scaled by 1.25,
/// Rectangle(5,9,30,20) from 6.25,11.25 to 37.5,25 has its pen from 7,12
/// to 38,25; by 1.375 and 1.45, and by 1.49 with a pen of 0, the same;
/// halves and whole pixels are where rounding to the nearest put them).
/// None on a mirrored DC, for a played metafile's shapes and under a turn
/// or a shear.
pub fn thin_rect_box(attrs: &DcAttrs, a: [i32; 4]) -> Option<Rect> {
    let l = linear(attrs);
    if !attrs.advanced || attrs.compat_shapes || attrs.mirrored() || l[1] != 0.0 || l[2] != 0.0 {
        return None;
    }
    let up = |v: f64| ((v * 16.0).round() as i32 + 15).div_euclid(16);
    let (p, q) = (path_point64(attrs, a[0], a[1]), path_point64(attrs, a[2], a[3]));
    Some(Rect::new(up(p.0), up(p.1), up(q.0), up(q.1)).normalized())
}

/// Whether GM_ADVANCED's world transform turns or shears the device's
/// axes (a played metafile's shapes aside): a one-pixel pen's Rectangle
/// is then its path's four lines, as [`draw_thin_shape`] draws them
/// (measured, caps1032 `inside1372`, #1385: sheared by half of y, a pen
/// of 1 round Rectangle(6,7,26,22) is the parallelogram's 70 pixels in
/// 59,67 to 88,83).
pub fn turns_or_shears(attrs: &DcAttrs) -> bool {
    let l = linear(attrs);
    attrs.advanced && !attrs.compat_shapes && (l[1] != 0.0 || l[2] != 0.0)
}

fn path_point(attrs: &DcAttrs, x: i32, y: i32) -> (f32, f32) {
    let (x, y) = path_point64(attrs, x, y);
    (x as f32, y as f32)
}

/// GDI_ROUND: to the nearest, halves up.
fn gdi_round(v: f64) -> i32 {
    (v + 0.5).floor() as i32
}

/// The linear part of logical to device units, as (xx, yx, xy, yy): a
/// logical vector (x, y) is (xx·x + xy·y, yx·x + yy·y) on the device.
/// Read from the extents and the world transform's coefficients
/// ([`vector_to_device`]), never from two points' difference, whose
/// origin would eat the low bits (#1396).
pub fn linear(attrs: &DcAttrs) -> [f32; 4] {
    let x = vector_to_device(attrs, 1.0, 0.0);
    let y = vector_to_device(attrs, 0.0, 1.0);
    [x.0 as f32, x.1 as f32, y.0 as f32, y.1 as f32]
}

/// A logical vector in device units: the world transform's and the
/// mapping's linear part alone, no origin, translation or mirroring
/// offset taking part (#1396). Worked out as [`to_device64`] works out
/// the point (x, y) on the same DC with every origin and translation 0,
/// so it is that point exactly there; a mirrored DC negates x.
pub(crate) fn vector_to_device(attrs: &DcAttrs, x: f64, y: f64) -> (f64, f64) {
    let w = attrs.world.map(f64::from);
    let (px, py) = (x * w[0] + y * w[2], x * w[1] + y * w[3]);
    let (dx, dy) = if attrs.map_mode == 1 {
        (px, py)
    } else {
        let we = (if attrs.window_ext.0 == 0 { 1 } else { attrs.window_ext.0 }, if attrs.window_ext.1 == 0 { 1 } else { attrs.window_ext.1 });
        (px * attrs.viewport_ext.0 as f64 / we.0 as f64, py * attrs.viewport_ext.1 as f64 / we.1 as f64)
    };
    (if attrs.mirrored() { -dx } else { dx }, dy)
}

/// `path` widened by `pen` (#325): the outline worked out in logical
/// units (`l`, the DC's logical to device transform, takes them to the
/// device), its points whole device units.
fn widened(path: &Path, pen: &WidenPen, l: [f32; 4]) -> Vec<(f32, f32, u8)> {
    let [xx, yx, xy, yy] = l.map(f64::from);
    let det = xx * yy - xy * yx;
    let (to_logical, to_device): (Box<dyn Fn((f64, f64)) -> (f64, f64)>, Box<dyn Fn((f64, f64)) -> (f64, f64)>) = if det.abs() > 1e-12 {
        (Box::new(move |(x, y)| ((x * yy - y * xy) / det, (y * xx - x * yx) / det)), Box::new(move |(x, y)| (xx * x + xy * y, yx * x + yy * y)))
    } else {
        (Box::new(|p| p), Box::new(|p| p))
    };
    let figures: Vec<(Vec<(f64, f64)>, bool)> =
        path.polygons().into_iter().map(|(points, closed)| (points.into_iter().map(|(x, y)| to_logical((f64::from(x), f64::from(y)))).collect(), closed)).collect();
    let mut out = Vec::new();
    for figure in widen::outline(&figures, pen) {
        let n = figure.len();
        for (i, p) in figure.into_iter().enumerate() {
            let (x, y) = to_device(p);
            let kind = if i == 0 { PT_MOVETO } else if i + 1 == n { PT_LINETO | PT_CLOSEFIGURE } else { PT_LINETO };
            out.push((gdi_round(x) as f32, gdi_round(y) as f32, kind));
        }
    }
    out
}

/// `path` widened by a pen as Windows widens it (#1102): each figure's
/// points in sixteenths (Béziers flattened) round the pen's polygon
/// ([`fixed::outline`]), the outline's points sixteenths too; with
/// `dashes` (a geometric pen's, in logical units) each dash a figure of
/// its own ([`fixed::outline_dashed`], #1192). None when a solid pen's
/// figure has no length to widen along.
fn widened16(path: &Path, pen: fixed::Pen, dashes: &[u32]) -> Option<Vec<(f32, f32, u8)>> {
    let mut out = Vec::new();
    for trace in path.traces16() {
        let figures = if dashes.is_empty() { fixed::outline_trace(pen, &trace)? } else { fixed::outline_dashed(pen, &trace, dashes) };
        for figure in figures {
            let n = figure.len();
            for (i, p) in figure.into_iter().enumerate() {
                let kind = if i == 0 { PT_MOVETO } else if i + 1 == n { PT_LINETO | PT_CLOSEFIGURE } else { PT_LINETO };
                out.push((p.0 as f32 / 16.0, p.1 as f32 / 16.0, kind));
            }
        }
    }
    Some(out)
}

/// The path's figures as a pen on the surface takes them: sixteenths,
/// moved by the DC's origin there; all of them closed for `close`.
fn surface_traces(path: &Path, origin: (i32, i32), close: bool) -> Vec<fixed::Trace> {
    let mut traces = path.traces16();
    for t in &mut traces {
        for p in &mut t.points {
            *p = (p.0 + 16 * origin.0, p.1 + 16 * origin.1);
        }
        t.closed |= close && t.points.len() > 2;
    }
    traces
}

/// Whether the 28.4 widener draws the DC's pen: a solid wide one under
/// any transform that keeps its nib ([`nib_fits`]) or whose nib is the
/// pen's circle through it (a shear or a turned uneven scale, the pen's
/// `skew`, #1385) or that is a pixel wide on the device (a geometric pen
/// of 0, the diamond), or a dashed geometric one that no transform turns
/// or shears.
fn widens16(dctx: &gdi::DrawCtx) -> bool {
    let pen = &dctx.pen;
    pen.widens_fixed() && (nib_fits(&dctx.attrs, pen.dashes.is_empty()) || (pen.dashes.is_empty() && (pen.skew.is_some() || pen.width <= 1))) && !dctx.attrs.mirrored()
}

/// Whether the widener's nib, an ellipse on the device's axes, is the
/// pen's under the DC's transforms: none turns or shears, or (`solid`, a
/// pen without dashes) the world transform only turns and scales the same
/// both ways, which leaves the round nib round (the mapping then stretches
/// it along the axes). Windows widens a path under a turn just as without
/// one (#1233, measured: caps1196 `rect1196`, StrokeAndFillPath of a
/// Rectangle's path turned 30 degrees is FillPath of WidenPath).
fn nib_fits(attrs: &DcAttrs, solid: bool) -> bool {
    let l = linear(attrs);
    if l[1] == 0.0 && l[2] == 0.0 {
        return true;
    }
    let w = attrs.world.map(f64::from);
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-6 * w[0].hypot(w[1]);
    solid && near(w[0], w[3]) && near(w[1], -w[2]) && w[0].hypot(w[1]) > 0.0
}

/// Half the width of the DC's pen if it is a PS_INSIDEFRAME pen that
/// moves a shape's box in ([`inside_frame`]), for [`draw_wide_shape`]
/// and [`draw_wide_rect`].
pub fn shape_inset(ctx: &ApiContext, hdc: u32) -> Option<f64> {
    attrs(ctx, hdc).and_then(|a| inside_frame(ctx, &a))
}

/// Ellipse, RoundRect, Arc, ArcTo, Chord and Pie (`a`: their arguments
/// after the DC) with a solid wide pen, as Windows draws them (#1102):
/// the path the call makes, widened in sixteenths and filled, over the
/// brush's fill of that path for the closed ones (measured, caps1102
/// "shape1102": each of them is FillPath of WidenPath, and with a brush
/// StrokeAndFillPath, which widens the path flattened: caps1194
/// "brush1194", #1194). False, drawing nothing, for another pen.
pub fn draw_wide_shape(target: &mut gfx::Target<'_>, dctx: &gdi::DrawCtx, name: &str, a: &[i32], inset: Option<f64>) -> bool {
    // Not while an enhanced metafile plays: its shapes are GM_COMPATIBLE's
    // under its transform (#1036), which a path there would not be.
    if !widens16(dctx) || dctx.attrs.compat_shapes {
        return false;
    }
    let Some(path) = shape_path(&dctx.attrs, name, a, Frame::of_inset(inset)) else { return false };
    let closed = !matches!(name, "Arc" | "ArcTo");
    stroke_and_fill(target, dctx, &path, closed)
}

/// The path Ellipse, RoundRect, Arc, ArcTo, Chord or Pie (`a`: their
/// arguments after the DC) makes; None for another call, and for a
/// RoundRect whose corners make it a Rectangle.
fn shape_path(attrs: &DcAttrs, name: &str, a: &[i32], frame: Frame) -> Option<Path> {
    let mut path = Path::opened(path_point(attrs, attrs.pos.0, attrs.pos.1));
    match (name, a.len()) {
        ("Rectangle", 4) => add_rectangle(&mut path, attrs, a[0], a[1], a[2], a[3], frame),
        ("Ellipse", 4) => add_ellipse(&mut path, attrs, a[0], a[1], a[2], a[3], frame),
        ("RoundRect", 6) => {
            // Corners of two pixels or less are a Rectangle, which is
            // not its widened path; with the null pen only corners of
            // no size are (fill1349: the null pen's RoundRect(10,10,30,
            // 23,2,5) fills its path, 224 pixels).
            // The corners' size on the device: the scale alone, whatever
            // the origins (#1396).
            let mut flat = attrs.clone();
            (flat.window_org, flat.viewport_org, flat.world[4], flat.world[5]) = ((0, 0), (0, 0), 0.0, 0.0);
            let mut e = flat.lp_to_dp_ltr(a[4], a[5]);
            // Under a shear or a turned uneven scale the corners' axes
            // are long however the turn splits them between x and y
            // (measured, caps1032 `inside1372`, #1385: scaled by 0.5
            // across and 2 down after a turn of 30 degrees, corners of
            // 7 by 9 are a round rectangle's, not a Rectangle's).
            if turns_or_shears(attrs) && attrs.pen_turn() == (1.0, 0.0) {
                let l = linear(attrs).map(f64::from);
                let len = |v: i32, x: f64, y: f64| gdi_round(f64::from(v) * x.hypot(y));
                e = (len(a[4], l[0], l[1]), len(a[5], l[2], l[3]));
            }
            let least = if frame == Frame::Null { 0 } else { 2 };
            if e.0.abs() <= least || e.1.abs() <= least {
                return None;
            }
            add_round_rect(&mut path, attrs, a[0], a[1], a[2], a[3], a[4], a[5], frame)
        }
        ("Arc" | "ArcTo" | "Chord" | "Pie", 8) => {
            let kind = match name {
                "Arc" => ArcEnd::Arc,
                "ArcTo" => ArcEnd::To,
                "Chord" => ArcEnd::Chord,
                _ => ArcEnd::Pie,
            };
            add_arc(&mut path, attrs, [a[0], a[1], a[2], a[3]], (a[4], a[5]), (a[6], a[7]), attrs.arc_direction == 2, kind, frame)
        }
        _ => return None,
    }
    Some(path)
}

/// Ellipse, RoundRect, Arc, ArcTo, Chord and Pie with a one-pixel solid
/// pen (cosmetic, or a 1-wide PS_INSIDEFRAME one, which is not moved in)
/// or the null pen: the call's path flattened, the brush filling it and
/// the pen's one-pixel line through its points over it. So the box keeps
/// its right and bottom edges where the path does: in GM_ADVANCED, and
/// back in GM_COMPATIBLE on a DC whose world transform was once not the
/// identity (measured, thin1197: Ellipse(6,7,26,22) is 6,7 to 27,23
/// there and 6,7 to 26,22 on a fresh DC, every pen's pixels Windows'
/// in all twelve setups). The null pen's path is of another box
/// ([`null_box`], #1349). Rectangle too under a world transform that
/// turns or shears ([`turns_or_shears`], #1385). False, drawing nothing,
/// for another pen, a mirrored DC or a played metafile.
pub fn draw_thin_shape(target: &mut gfx::Target<'_>, dctx: &gdi::DrawCtx, name: &str, a: &[i32]) -> bool {
    let pen = &dctx.pen;
    if dctx.attrs.compat_shapes || dctx.attrs.mirrored() || !(pen.null || (!pen.region && pen.dashes.is_empty() && pen.gap.is_none())) {
        return false;
    }
    let Some(path) = shape_path(&dctx.attrs, name, a, if pen.null { Frame::Null } else { Frame::Pen }) else { return false };
    let closed = !matches!(name, "Arc" | "ArcTo");
    let traces = surface_traces(&path.flattened(), dctx.origin, false);
    if closed && !dctx.fill.is_null() {
        let figures: Vec<Vec<P16>> = traces.iter().filter(|t| t.points.len() >= 2).map(|t| t.points.clone()).collect();
        let interior = fixed::fill_rule(&figures, dctx.attrs.poly_fill == 2);
        target.fill_spans(&interior, &dctx.fill, dctx.attrs.rop2, dctx.brush_origin(), dctx.mono);
    }
    for t in &traces {
        let mut points = t.points.clone();
        if (t.closed || closed) && points.len() > 2 {
            points.push(points[0]);
        }
        gdipen::thin_fixed(target, pen, &points);
    }
    true
}

/// PolyBezier and PolyBezierTo (`logical`: the curve's points, its start
/// first) with a solid wide pen: the curves flattened and widened in
/// sixteenths (#1102). False, drawing nothing, for another pen.
pub fn draw_wide_beziers(target: &mut gfx::Target<'_>, dctx: &gdi::DrawCtx, logical: &[(i32, i32)]) -> bool {
    if !widens16(dctx) || logical.len() < 4 {
        return false;
    }
    let at = |i: usize| path_point(&dctx.attrs, logical[i].0, logical[i].1);
    let mut path = Path::opened(at(0));
    path.begin(at(0));
    let mut i = 0;
    while i + 3 < logical.len() {
        path.bezier(at(i + 1), at(i + 2), at(i + 3));
        i += 3;
    }
    stroke_and_fill(target, dctx, &path, false)
}

/// Polygon and PolyPolygon (`logical`: all the points, `counts`: each
/// polygon's) in GM_ADVANCED with a pen the 28.4 widener draws: the
/// call's path, its points where the world transform puts them to the
/// sixteenth, widened and filled, the brush inside it (in the DC's fill
/// mode) where the pen is not (#1232; measured, caps1192 `dash1192` and
/// caps1232 `poly1232`: each is FillPath of WidenPath of its path). In
/// GM_COMPATIBLE the points are whole pixels anyway. False, drawing
/// nothing, for another pen or DC.
pub fn draw_wide_polygons(target: &mut gfx::Target<'_>, dctx: &gdi::DrawCtx, logical: &[(i32, i32)], counts: &[u32]) -> bool {
    let attrs = &dctx.attrs;
    if !attrs.advanced || !widens16(dctx) || attrs.compat_shapes || counts.is_empty() || counts.iter().any(|&n| n < 2) {
        return false;
    }
    let mut path = Path::opened(path_point(attrs, attrs.pos.0, attrs.pos.1));
    let mut at = 0usize;
    for &n in counts {
        let figure = &logical[at.min(logical.len())..(at + n as usize).min(logical.len())];
        at += n as usize;
        for (i, &(x, y)) in figure.iter().enumerate() {
            let p = path_point(attrs, x, y);
            if i == 0 {
                path.begin(p);
            } else {
                path.line(p);
            }
        }
        path.close();
    }
    let pen = dctx.pen.clone();
    stroke_and_fill_with(target, dctx, &pen, &path, true, None, attrs.poly_fill == 2)
}

/// Whether the DC's pen is an old-style one (CreatePen, not
/// ExtCreatePen), which draws a Rectangle with mitred corners.
pub fn old_style_pen(ctx: &ApiContext, hdc: u32) -> bool {
    let Some(attrs) = attrs(ctx, hdc) else { return false };
    matches!(ctx.shared.borrow().gdi.objects.get(&attrs.pen), Some(GdiObject::Pen(pen)) if pen.ext.is_none())
}

/// Rectangle (`a`: its arguments after the DC) with a solid wide pen
/// (#1196). Rectangle is the one shape Windows does not draw as
/// FillPath of WidenPath with the DC's pen, but all of it is measured
/// (caps1196 `rect1196`, 621 rectangles):
///
/// - an ExtCreatePen pen draws the call's path widened, its joins
///   included (FillPath of WidenPath: 240 of 240 with mitre, bevel and
///   round joins, square and round caps);
/// - an old-style pen (`old_style`: CreatePen, solid or dashed, which
///   are round-joined everywhere else) draws it with mitred corners:
///   every picture is that of the same width's mitre-joined
///   ExtCreatePen pen;
/// - a PS_INSIDEFRAME pen draws its path (moved in, see
///   [`add_rectangle`]) widened the same way and kept to the box: a pen
///   wider than the box fills the box, nothing outside it.
///
/// With a brush the brush is inside the path where the pen is not.
/// False, drawing nothing, for another pen.
pub fn draw_wide_rect(target: &mut gfx::Target<'_>, dctx: &gdi::DrawCtx, a: [i32; 4], inset: Option<f64>, old_style: bool) -> bool {
    let pen = &dctx.pen;
    // A 1-wide ExtCreatePen pen draws its path too (measured, thin1197
    // `geo1`: it keeps the right and bottom edges where a path does).
    if pen.null || !pen.region || (pen.width <= 1 && old_style) || !pen.dashes.is_empty() || dctx.attrs.mirrored() || dctx.attrs.compat_shapes {
        return false;
    }
    let attrs = &dctx.attrs;
    let mut path = Path::opened(path_point(attrs, attrs.pos.0, attrs.pos.1));
    add_rectangle(&mut path, attrs, a[0], a[1], a[2], a[3], Frame::of_inset(inset));
    let mut pen = pen.clone();
    if old_style {
        pen.join = gdipen::PS_JOIN_MITER;
    }
    let l = linear(attrs).map(f64::from);
    let (p, q) = (path_point64(attrs, a[0], a[1]), path_point64(attrs, a[2], a[3]));
    let inset = inset.unwrap_or(0.0);
    let (dx, dy) = (l[0].hypot(l[1]) * inset, l[2].hypot(l[3]) * inset);
    let wider = inset != 0.0 && l[1] == 0.0 && l[2] == 0.0 && (2.0 * dx > (p.0 - q.0).abs() || 2.0 * dy > (p.1 - q.1).abs());
    let clip = wider.then(|| {
        let px = |v: f64, o: i32| v.ceil() as i32 + o;
        let (ox, oy) = dctx.origin;
        Rect::new(px(p.0.min(q.0), ox), px(p.1.min(q.1), oy), px(p.0.max(q.0), ox), px(p.1.max(q.1), oy))
    });
    stroke_and_fill_with(target, dctx, &pen, &path, true, clip, true)
}

/// `path` drawn by the DC's solid wide pen, with the brush inside it for
/// `fill`: the brush where the pen is not, then the pen, each pixel once.
fn stroke_and_fill(target: &mut gfx::Target<'_>, dctx: &gdi::DrawCtx, path: &Path, fill: bool) -> bool {
    let pen = dctx.pen.clone();
    stroke_and_fill_with(target, dctx, &pen, path, fill, None, true)
}

/// [`stroke_and_fill`] with `pen`, all of it kept to `clip`, the brush
/// inside the path by the winding rule or (`!winding`) the alternate one.
/// With a brush the pen widens the path flattened, a line and a join of
/// the pen's at every point of a curve, as StrokeAndFillPath does; with
/// none the curve as one smooth line, as StrokePath does (#1194;
/// measured, caps1194 `brush1194`: 240 shapes and paths).
fn stroke_and_fill_with(target: &mut gfx::Target<'_>, dctx: &gdi::DrawCtx, pen: &gdipen::PenDraw, path: &Path, fill: bool, clip: Option<Rect>, winding: bool) -> bool {
    let fill = fill && !dctx.fill.is_null();
    let flat;
    let path = if fill {
        flat = path.flattened();
        &flat
    } else {
        path
    };
    let traces = surface_traces(path, dctx.origin, false);
    let mut cover = gdipen::Coverage::default();
    if !gdipen::widen_traces(pen, &traces, &mut cover) {
        return false;
    }
    if let Some(c) = clip {
        let mut kept = gdipen::Coverage::default();
        for (y, x0, x1) in cover.spans() {
            if (c.top..c.bottom).contains(&y) {
                kept.add_span(y, x0.max(c.left), x1.min(c.right));
            }
        }
        cover = kept;
    }
    if fill {
        let figures: Vec<Vec<P16>> = traces.iter().filter(|t| t.points.len() >= 2).map(|t| t.points.clone()).collect();
        let interior = fixed::fill_rule(&figures, winding);
        target.fill_spans(&cover.uncovered(&interior), &dctx.fill, dctx.attrs.rop2, dctx.brush_origin(), dctx.mono);
    }
    gdipen::paint(target, pen, &cover);
    true
}

/// A device point (in sixteenths) in logical units, as GetPath gives
/// it: the mapping's and the world transform's inverses, rounded halves
/// up (measured, caps1032-line: 20.5 is 21 and 19.5 is 20 in MM_TEXT, and
/// a mapping of 16 to 1 gives the sixteenths).
fn logical_point(attrs: &DcAttrs, p: P16) -> (i32, i32) {
    if p.0 % 16 == 0 && p.1 % 16 == 0 {
        return attrs.dp_to_lp(p.0 / 16, p.1 / 16);
    }
    let (x, y) = (attrs.mirror_xf(p.0 as f64 / 16.0), p.1 as f64 / 16.0);
    let (wo, vo) = (attrs.window_org, attrs.viewport_org);
    let (x, y) = if attrs.map_mode == 1 {
        (x - vo.0 as f64 + wo.0 as f64, y - vo.1 as f64 + wo.1 as f64)
    } else {
        let ve = (if attrs.viewport_ext.0 == 0 { 1 } else { attrs.viewport_ext.0 }, if attrs.viewport_ext.1 == 0 { 1 } else { attrs.viewport_ext.1 });
        ((x - vo.0 as f64) * attrs.window_ext.0 as f64 / ve.0 as f64 + wo.0 as f64, (y - vo.1 as f64) * attrs.window_ext.1 as f64 / ve.1 as f64 + wo.1 as f64)
    };
    let w = attrs.world.map(f64::from);
    let det = w[0] * w[3] - w[1] * w[2];
    let (x, y) = if attrs.world == IDENTITY || det.abs() < 1e-12 {
        (x, y)
    } else {
        let (px, py) = (x - w[4], y - w[5]);
        ((px * w[3] - py * w[2]) / det, (py * w[0] - px * w[1]) / det)
    };
    (gdi_round(x), gdi_round(y))
}

/// The XFORM at `va`, a whole address (#2064).
fn read_xform(memory: &mut dyn GuestMemory, va: u64) -> Option<[f32; 6]> {
    if va == 0 {
        return None;
    }
    let bytes = memory.read_bytes_at(va, 24)?;
    let mut xform = [0.0; 6];
    for (i, value) in xform.iter_mut().enumerate() {
        *value = f32::from_le_bytes([bytes[i * 4], bytes[i * 4 + 1], bytes[i * 4 + 2], bytes[i * 4 + 3]]);
    }
    Some(xform)
}

fn write_xform(memory: &mut dyn GuestMemory, va: u64, xform: &[f32; 6]) -> bool {
    let bytes: Vec<u8> = xform.iter().flat_map(|v| v.to_le_bytes()).collect();
    va != 0 && memory.write_bytes_at(va, &bytes).is_some()
}

// ── The API ──────────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "BeginPath" | "EndPath" | "AbortPath" | "CloseFigure" | "FillPath" | "StrokePath" | "StrokeAndFillPath" | "FlattenPath"
        | "PathToRegion" | "GetGraphicsMode" | "WidenPath" => 1,
        "SelectClipPath" | "SetWorldTransform" | "GetWorldTransform" => 2,
        "ModifyWorldTransform" | "CombineTransform" => 3,
        "GetPath" => 4,
        _ => return None,
    })
}

fn attrs(ctx: &ApiContext, hdc: u32) -> Option<DcAttrs> {
    ctx.shared.borrow().gdi.dcs.get(&hdc).map(|dc| dc.attrs.clone())
}

/// The DC's finished path, taken (FillPath and the like use it up).
fn take_closed(ctx: &ApiContext, hdc: u32) -> Option<Path> {
    let mut shared = ctx.shared.borrow_mut();
    match shared.gdipath.paths.get(&hdc) {
        Some(path) if !path.open => shared.gdipath.paths.remove(&hdc),
        _ => None,
    }
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let hdc = args[0];
    // A 64-bit program's XFORMs and GetPath's arrays whole (#2064).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let value = match name {
        "BeginPath" => {
            if attrs(ctx, hdc).is_none() {
                return Some(ApiOutcome::new(0, count));
            }
            // The path's current position starts at the DC's.
            let pos = attrs(ctx, hdc).map_or((0.0, 0.0), |a| path_point(&a, a.pos.0, a.pos.1));
            ctx.shared.borrow_mut().gdipath.paths.insert(hdc, Path::opened(pos));
            1
        }
        "EndPath" => match ctx.shared.borrow_mut().gdipath.paths.get_mut(&hdc) {
            Some(path) if path.open => {
                path.open = false;
                1
            }
            _ => 0,
        },
        "AbortPath" => {
            ctx.shared.borrow_mut().gdipath.paths.remove(&hdc);
            u32::from(attrs(ctx, hdc).is_some())
        }
        "CloseFigure" => match ctx.shared.borrow_mut().gdipath.paths.get_mut(&hdc) {
            Some(path) if path.open && !path.points.is_empty() => {
                path.close();
                1
            }
            _ => 0,
        },
        "FlattenPath" => {
            let mut shared = ctx.shared.borrow_mut();
            match shared.gdipath.paths.get_mut(&hdc) {
                Some(path) if !path.open => {
                    *path = path.flattened();
                    1
                }
                _ => {
                    shared.last_error = ERROR_CAN_NOT_COMPLETE;
                    0
                }
            }
        }
        // The path replaced by the outline the DC's pen would paint along
        // it (#315). Not for a cosmetic pen from ExtCreatePen, nor without
        // a finished path (ERROR_CAN_NOT_COMPLETE, as Wine's path.c tests
        // show Windows does).
        "WidenPath" => {
            let mut shared = ctx.shared.borrow_mut();
            let shared = &mut *shared;
            let pen = shared.gdi.dcs.get(&hdc).map(|dc| {
                let pen = match shared.gdi.objects.get(&dc.attrs.pen) {
                    Some(GdiObject::Pen(pen)) => pen.clone(),
                    _ => gdi::Pen::plain(0, 1, 0),
                };
                let geometric = pen.style & gdipen::PS_TYPE_MASK == gdipen::PS_GEOMETRIC;
                let cosmetic_ext = pen.ext.is_some() && !geometric;
                let dashes = match &pen.ext {
                    Some(ext) if geometric => gdipen::PenDraw::dash_pattern(pen.style, pen.width.max(1), true, &ext.entries),
                    _ => Vec::new(),
                };
                let widen = WidenPen { style: pen.style, width: f64::from(pen.width.max(1)), miter: f64::from(dc.attrs.miter_limit), dashes };
                let l = linear(&dc.attrs);
                // A pen widens in sixteenths, as Windows does (#1102; a
                // dashed geometric one dash by dash, #1192, a solid one
                // turned too, #1233); one a transform shears, or a dashed
                // one it turns, keeps the older outline of whole points.
                let draw = shared.gdi.pen_draw(&dc.attrs, (0, 0));
                let fixed = (!draw.null && nib_fits(&dc.attrs, widen.dashes.is_empty()) && (widen.dashes.is_empty() || draw.widens_fixed()))
                    .then(|| (gdipen::widen_pen(&draw), draw.dash_units.clone()));
                (!cosmetic_ext).then_some((widen, l, fixed))
            });
            let widened = match (shared.gdipath.paths.get(&hdc), pen) {
                (Some(path), Some(Some((pen, l, fixed)))) if !path.open => Some(match fixed.and_then(|(f, dashes)| widened16(path, f, &dashes)) {
                    Some(points) => Path { points, ..path.clone() },
                    None => Path { points: widened(path, &pen, l), ..path.clone() },
                }),
                _ => {
                    shared.last_error = ERROR_CAN_NOT_COMPLETE;
                    None
                }
            };
            match widened {
                Some(path) => {
                    shared.gdipath.paths.insert(hdc, path);
                    1
                }
                None => 0,
            }
        }
        "FillPath" | "StrokePath" | "StrokeAndFillPath" => {
            let Some(path) = take_closed(ctx, hdc) else { return Some(ApiOutcome::new(0, count)) };
            let polygons = path.polygons();
            let (fill, stroke) = (name != "StrokePath", name != "FillPath");
            gdi::with_dc_in(ctx, memory, hdc, |dctx| dctx.path_reach(path.points.iter().map(|&(x, y, _)| (x, y))), |target, dctx| {
                let (ox, oy) = dctx.origin;
                if fill && !dctx.fill.is_null() {
                    let spans = fill_spans(&path, dctx.origin, dctx.attrs.poly_fill == 2);
                    target.fill_spans(&spans, &dctx.fill, dctx.attrs.rop2, dctx.brush_origin(), dctx.mono);
                }
                // A solid wide pen draws the path's outline in
                // sixteenths, which is what WidenPath makes of it (#1102;
                // measured, caps1102: StrokePath is FillPath of WidenPath
                // in all 380 cases).
                let mut cover = gdipen::Coverage::default();
                // With a brush, StrokeAndFillPath widens the path
                // flattened, a join at every point of a curve (#1194;
                // measured, caps1194: its pen is StrokePath's of the
                // flattened path; with NULL_BRUSH StrokePath's).
                let flat;
                let widened = if fill && !dctx.fill.is_null() {
                    flat = path.flattened();
                    &flat
                } else {
                    &path
                };
                if stroke && widens16(dctx) && gdipen::widen_traces(&dctx.pen, &surface_traces(widened, dctx.origin, fill), &mut cover) {
                    gdipen::paint(target, &dctx.pen, &cover);
                } else if stroke && !dctx.pen.null {
                    for (polygon, closed) in &polygons {
                        let closed = (*closed || fill) && polygon.len() > 2;
                        // A one-pixel pen between points off the pixel
                        // grid (GM_ADVANCED keeps a path's sixteenths)
                        // lights the pixels a Polyline there does (#1104,
                        // measured: caps1104-line `move1104 path`).
                        let mut fine: Vec<gdipen::fixed::P16> =
                            polygon.iter().map(|&(x, y)| ((x as f64 * 16.0).round() as i32 + 16 * ox, (y as f64 * 16.0).round() as i32 + 16 * oy)).collect();
                        if fine.iter().any(|p| p.0 % 16 != 0 || p.1 % 16 != 0) {
                            if closed {
                                fine.push(fine[0]);
                            }
                            if gdipen::thin_fixed(target, &dctx.pen, &fine) {
                                continue;
                            }
                        }
                        let points: Vec<(i32, i32)> = polygon.iter().map(|&(x, y)| (gdi_round(x as f64) + ox, gdi_round(y as f64) + oy)).collect();
                        // A filled figure is closed; a stroked one only if
                        // CloseFigure closed it. Each figure is a polyline
                        // of the pen's, joined and capped (#304).
                        gdi::stroke_polyline(target, dctx, &points, closed);
                    }
                }
            });
            1
        }
        "PathToRegion" | "SelectClipPath" => {
            let Some(path) = take_closed(ctx, hdc) else { return Some(ApiOutcome::new(0, count)) };
            let winding = attrs(ctx, hdc).is_some_and(|a| a.poly_fill == 2);
            let region = Region::from_spans(&fill_spans(&path, (0, 0), winding));
            let handle = ctx.shared.borrow_mut().gdi.insert(GdiObject::Region(region));
            if name == "PathToRegion" {
                handle
            } else {
                let kind = crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName("ExtSelectClipRgn".into()), &[hdc, handle, args[1]], 0)
                    .map_or(0, |o| o.value);
                ctx.shared.borrow_mut().gdi.objects.remove(&handle);
                u32::from(kind != 0)
            }
        }
        "GetPath" => {
            let (points, attrs) = {
                let shared = ctx.shared.borrow();
                match (shared.gdipath.paths.get(&hdc), shared.gdi.dcs.get(&hdc)) {
                    (Some(path), Some(dc)) if !path.open => (path.points.clone(), dc.attrs.clone()),
                    _ => return Some(ApiOutcome::new(u32::MAX, count)),
                }
            };
            let (apt, aj, wanted) = (arg(1), arg(2), args[3]);
            if wanted == 0 {
                points.len() as u32
            } else if (wanted as usize) < points.len() {
                u32::MAX
            } else {
                for (i, &(x, y, kind)) in points.iter().enumerate() {
                    let (lx, ly) = logical_point(&attrs, point16((x, y)));
                    let _ = memory.write_u32_at(apt + i as u64 * 8, lx as u32);
                    let _ = memory.write_u32_at(apt + i as u64 * 8 + 4, ly as u32);
                    let _ = memory.write_bytes_at(aj + i as u64, &[kind]);
                }
                points.len() as u32
            }
        }
        "GetGraphicsMode" => attrs(ctx, hdc).map_or(0, |a| if a.advanced { 2 } else { 1 }),
        "SetWorldTransform" | "ModifyWorldTransform" => {
            let xform = read_xform(memory, arg(1));
            let mode = if name == "SetWorldTransform" { 4 } else { args[2] };
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&hdc) else { return Some(ApiOutcome::new(0, count)) };
            // Only in GM_ADVANCED.
            if !dc.attrs.advanced {
                0
            } else {
                let world = dc.attrs.world;
                let next = match (mode, xform) {
                    (1, _) => Some(IDENTITY),
                    // MWT_LEFTMULTIPLY: the new transform first.
                    (2, Some(x)) => Some(combine(&x, &world)),
                    (3, Some(x)) => Some(combine(&world, &x)),
                    // MWT_SET.
                    (4, Some(x)) => Some(x),
                    _ => None,
                };
                match next {
                    Some(next) if next.iter().all(|v| v.is_finite()) => {
                        dc.attrs.world = next;
                        dc.attrs.world_was_set |= next != IDENTITY;
                        1
                    }
                    _ => 0,
                }
            }
        }
        "GetWorldTransform" => match attrs(ctx, hdc) {
            Some(a) => u32::from(write_xform(memory, arg(1), &a.world)),
            None => 0,
        },
        "CombineTransform" => match (read_xform(memory, arg(1)), read_xform(memory, arg(2))) {
            (Some(a), Some(b)) => u32::from(write_xform(memory, arg(0), &combine(&a, &b))),
            _ => 0,
        },
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

/// Drawing calls on a DC whose path is open: they add to the path and
/// draw nothing, as Wine's path driver records them (dlls/win32u/path.c),
/// and move the DC's current position as drawing would. None for
/// anything else.
pub fn intercept(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = match name {
        "LineTo" | "Polyline" | "PolylineTo" | "PolyBezier" | "PolyBezierTo" | "Polygon" => 3,
        "MoveToEx" | "PolyPolygon" | "PolyPolyline" | "PolyDraw" => 4,
        "Rectangle" | "Ellipse" | "TextOutA" | "TextOutW" => 5,
        "AngleArc" => 6,
        "RoundRect" => 7,
        "ExtTextOutA" | "ExtTextOutW" => 8,
        "Arc" | "ArcTo" | "Chord" | "Pie" => 9,
        _ => return None,
    };
    let hdc = *args.first()?;
    if args.len() < count || !ctx.shared.borrow().gdipath.paths.get(&hdc).is_some_and(|p| p.open) {
        return None;
    }
    let attrs = attrs(ctx, hdc)?;
    let a = |i: usize| args[i] as i32;
    // A 64-bit program's points, counts, types, text and advances whole:
    // they may be above 4 GiB (#2064).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let dev = |p: (i32, i32)| path_point(&attrs, p.0, p.1);
    let read_logical = |memory: &mut dyn GuestMemory, va: u64, n: u32| -> Vec<(i32, i32)> {
        let bytes = memory.read_bytes_at(va, n.min(1 << 16) as usize * 8).unwrap_or_default();
        bytes.chunks_exact(8).map(|c| (i32::from_le_bytes([c[0], c[1], c[2], c[3]]), i32::from_le_bytes([c[4], c[5], c[6], c[7]]))).collect()
    };
    let read_counts = |memory: &mut dyn GuestMemory, va: u64, n: u32| -> Vec<u32> {
        memory.read_bytes_at(va, n.min(1 << 14) as usize * 4).unwrap_or_default().chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
    };
    let mut new_pos = None;
    let mut ok = true;
    // Glyph outlines of text, worked out before the path is borrowed.
    let mut text_figures = None;
    // AngleArc's sweep and its arc's ends (logical).
    let mut angle_arc = None;
    match name {
        "TextOutA" | "TextOutW" | "ExtTextOutA" | "ExtTextOutW" => {
            let wide = name.ends_with('W');
            let (options, text_va, length, dx_va) = if name.starts_with("TextOut") { (0, arg(3), args[4], 0) } else { (args[3], arg(5), args[6], arg(7)) };
            let length = length.min(8192);
            let units: Vec<u16> = if wide {
                memory.read_bytes_at(text_va, length as usize * 2).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
            } else {
                crate::win32::unicode::ansi_to_wide(&memory.read_bytes_at(text_va, length as usize).unwrap_or_default())
            };
            let pdy = options & crate::win32::ttfont::ETO_PDY != 0;
            let dx: Option<Vec<i32>> = (dx_va != 0).then(|| {
                let n = length as usize * if pdy { 2 } else { 1 };
                memory.read_bytes_at(dx_va, n * 4).unwrap_or_default().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
            });
            let run = crate::win32::ttfont::run_contours(ctx, hdc, &attrs, a(1), a(2), &units, options, dx.as_deref());
            if let Some(run) = run {
                new_pos = run.end;
                text_figures = Some(run.contours);
            }
        }
        "AngleArc" => {
            if a(3) < 0 {
                return Some(ApiOutcome::new(0, count));
            }
            let (start, sweep) = gdi::angle_arc_floats(memory, args);
            angle_arc = Some((start, sweep, gdi::angle_arc_points((a(1), a(2)), args[3], start, sweep).1));
        }
        _ => {}
    }
    // A PS_INSIDEFRAME pen's shapes and arcs go in by half its width
    // (not AngleArc's, which has no box).
    // The null pen's Ellipse, RoundRect, Arc, ArcTo, Chord and Pie are
    // of another box (`null_box`); its Rectangle is any pen's.
    let frame = if matches!(name, "Rectangle" | "Ellipse" | "RoundRect" | "Arc" | "ArcTo" | "Chord" | "Pie") { pen_frame(ctx, &attrs) } else { Frame::Pen };
    let mut added = Path::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        let path = shared.gdipath.paths.get_mut(&hdc)?;
        std::mem::swap(path, &mut added);
    }
    let path = &mut added;
    match name {
        "MoveToEx" => {
            // (The previous position's POINT whole, #2028.)
            let previous = arg(3);
            if previous != 0 {
                let _ = crate::win32::GuestMemoryAt::write_u32_at(memory, previous, attrs.pos.0 as u32);
                let _ = crate::win32::GuestMemoryAt::write_u32_at(memory, previous + 4, attrs.pos.1 as u32);
            }
            path.new_stroke = true;
            path.pos = dev((a(1), a(2)));
            new_pos = Some((a(1), a(2)));
        }
        "LineTo" => {
            path.start_stroke();
            path.line(dev((a(1), a(2))));
            path.update_pos();
            new_pos = Some((a(1), a(2)));
        }
        // Polyline is a PolyPolyline of one, Polygon a PolyPolygon of one:
        // figures of their own that leave the current position.
        "Polyline" | "Polygon" | "PolyPolyline" | "PolyPolygon" => {
            let one = name == "Polyline" || name == "Polygon";
            let counts = if one { vec![args[2]] } else { read_counts(memory, arg(2), args[3]) };
            ok = !counts.is_empty() && counts.iter().all(|&n| n >= 2);
            if ok {
                let all = read_logical(memory, arg(1), counts.iter().fold(0u32, |s, &n| s.saturating_add(n)));
                let mut at = 0usize;
                for n in counts {
                    let figure = &all[at.min(all.len())..(at + n as usize).min(all.len())];
                    at += n as usize;
                    for (i, &p) in figure.iter().enumerate() {
                        let p = dev(p);
                        if i == 0 {
                            path.begin(p);
                        } else {
                            path.line(p);
                        }
                    }
                    if name.ends_with("gon") {
                        path.close();
                    }
                }
            }
        }
        "PolyBezier" => {
            let n = args[2];
            ok = n > 1 && n % 3 == 1;
            if ok {
                let p: Vec<(f32, f32)> = read_logical(memory, arg(1), n).into_iter().map(dev).collect();
                if let Some(&first) = p.first() {
                    path.begin(first);
                }
                for c in p.get(1..).unwrap_or_default().chunks_exact(3) {
                    path.bezier(c[0], c[1], c[2]);
                }
            }
        }
        "PolylineTo" | "PolyBezierTo" => {
            let n = args[2];
            ok = if name == "PolylineTo" { n >= 1 } else { n >= 1 && n % 3 == 0 };
            if ok {
                let logical = read_logical(memory, arg(1), n);
                path.start_stroke();
                let p: Vec<(f32, f32)> = logical.iter().map(|&q| dev(q)).collect();
                if name == "PolyBezierTo" {
                    for c in p.chunks_exact(3) {
                        path.bezier(c[0], c[1], c[2]);
                    }
                } else {
                    for &q in &p {
                        path.line(q);
                    }
                }
                path.update_pos();
                new_pos = logical.last().copied();
            }
        }
        "PolyDraw" => {
            // Wine's pathdrv_PolyDraw: a bad type fails the call, leaving
            // the points before it in the path but the path's current
            // position where it was.
            let logical = read_logical(memory, arg(1), args[3]);
            let kinds = memory.read_bytes_at(arg(2), logical.len()).unwrap_or_default();
            let n = logical.len().min(kinds.len());
            let saved = path.pos;
            let mut last_move = path.points.iter().rposition(|p| p.2 == PT_MOVETO).unwrap_or(0);
            let mut i = 0;
            while i < n {
                match kinds[i] {
                    PT_MOVETO => {
                        path.new_stroke = true;
                        path.pos = dev(logical[i]);
                        last_move = path.points.len();
                    }
                    k if k & !PT_CLOSEFIGURE == PT_LINETO => {
                        path.start_stroke();
                        path.line(dev(logical[i]));
                        path.update_pos();
                    }
                    PT_BEZIERTO if i + 2 < n && kinds[i + 1] == PT_BEZIERTO && kinds[i + 2] & !PT_CLOSEFIGURE == PT_BEZIERTO => {
                        path.start_stroke();
                        path.bezier(dev(logical[i]), dev(logical[i + 1]), dev(logical[i + 2]));
                        path.update_pos();
                        i += 2;
                    }
                    _ => {
                        path.pos = saved;
                        ok = false;
                        break;
                    }
                }
                if kinds[i] & PT_CLOSEFIGURE != 0 {
                    path.close();
                    if let Some(p) = path.points.get(last_move) {
                        path.pos = (p.0, p.1);
                    }
                }
                i += 1;
            }
            if ok {
                new_pos = logical.last().copied();
            }
        }
        "Rectangle" => add_rectangle(path, &attrs, a(1), a(2), a(3), a(4), frame),
        "Ellipse" => add_ellipse(path, &attrs, a(1), a(2), a(3), a(4), frame),
        "RoundRect" => add_round_rect(path, &attrs, a(1), a(2), a(3), a(4), a(5), a(6), frame),
        "Arc" | "ArcTo" | "Chord" | "Pie" => {
            let kind = match name {
                "Arc" => ArcEnd::Arc,
                "ArcTo" => ArcEnd::To,
                "Chord" => ArcEnd::Chord,
                _ => ArcEnd::Pie,
            };
            let rect = [a(1), a(2), a(3), a(4)];
            add_arc(path, &attrs, rect, (a(5), a(6)), (a(7), a(8)), attrs.arc_direction == 2, kind, frame);
            if kind == ArcEnd::To {
                new_pos = gdi::arc_end(rect[0], rect[1], rect[2], rect[3], (a(7), a(8)));
            }
        }
        "AngleArc" => {
            let (start, sweep, to) = angle_arc.expect("worked out above");
            add_angle_arc(path, &attrs, (a(1), a(2)), args[3] as i32, start, sweep);
            new_pos = Some(to);
        }
        _ => {
            for figure in outline_figures(&text_figures.unwrap_or_default(), |x, y| (x, y)) {
                path.begin(figure.start);
                for segment in figure.segments {
                    match segment {
                        Segment::Line(p) => path.line(p),
                        Segment::Bezier(c1, c2, p) => path.bezier(c1, c2, p),
                    }
                }
                path.close();
            }
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    if let Some(slot) = shared.gdipath.paths.get_mut(&hdc) {
        std::mem::swap(slot, &mut added);
    }
    if let (Some(pos), Some(dc)) = (new_pos, shared.gdi.dcs.get_mut(&hdc)) {
        dc.attrs.pos = pos;
    }
    Some(ApiOutcome::new(u32::from(ok), count))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::{gdi::DcTarget, nt6::testing::Sparse};

    fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
            .unwrap_or_else(|| panic!("{name} not handled"))
            .value
    }

    fn put_points(memory: &mut Sparse, va: u32, points: &[(i32, i32)]) {
        for (i, &(x, y)) in points.iter().enumerate() {
            memory.write_u32(va + i as u32 * 8, x as u32);
            memory.write_u32(va + i as u32 * 8 + 4, y as u32);
        }
    }

    #[test]
    fn a_path_records_figures_and_draws_nothing_until_filled() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Info);
        assert_eq!(gdi(&ctx, &mut memory, "BeginPath", &[hdc]), 1);
        gdi(&ctx, &mut memory, "MoveToEx", &[hdc, 10, 10, 0]);
        gdi(&ctx, &mut memory, "LineTo", &[hdc, 20, 10]);
        gdi(&ctx, &mut memory, "LineTo", &[hdc, 20, 20]);
        assert_eq!(gdi(&ctx, &mut memory, "CloseFigure", &[hdc]), 1);
        // GetPath needs a finished path.
        assert_eq!(gdi(&ctx, &mut memory, "GetPath", &[hdc, 0, 0, 0]), u32::MAX);
        assert_eq!(gdi(&ctx, &mut memory, "EndPath", &[hdc]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "GetPath", &[hdc, 0, 0, 0]), 3);
        assert_eq!(gdi(&ctx, &mut memory, "GetPath", &[hdc, 0x1000, 0x2000, 3]), 3);
        assert_eq!(memory.read_bytes(0x2000, 3).unwrap(), vec![PT_MOVETO, PT_LINETO, PT_LINETO | PT_CLOSEFIGURE]);
        assert_eq!(memory.read_u32(0x1000 + 8).unwrap(), 20);
        assert_eq!(memory.read_u32(0x1000 + 20).unwrap(), 20);
        // The current position moved, as when drawing.
        assert_eq!(ctx.shared.borrow().gdi.dcs[&hdc].attrs.pos, (20, 20));
    }

    #[test]
    fn a_rectangle_path_becomes_its_region() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Info);
        ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc).unwrap().attrs.advanced = true;
        gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
        gdi(&ctx, &mut memory, "Rectangle", &[hdc, 2, 3, 12, 8]);
        gdi(&ctx, &mut memory, "EndPath", &[hdc]);
        let region = gdi(&ctx, &mut memory, "PathToRegion", &[hdc]);
        let shared = ctx.shared.borrow();
        let Some(GdiObject::Region(region)) = shared.gdi.objects.get(&region) else { panic!("no region") };
        assert_eq!(region.bounds(), crate::win32::gfx::Rect::new(2, 3, 12, 8));
        // The path is used up.
        assert!(!shared.gdipath.paths.contains_key(&hdc));
    }

    /// The DC's path after WidenPath of `points` (a polyline) with a
    /// black pen `width` wide: a geometric one of `style` from
    /// ExtCreatePen, or CreatePen's (round ends and joins) for style 0.
    fn widened(style: u32, width: u32, points: &[(i32, i32)]) -> Vec<(i32, i32, u8)> {
        widened_by("Polyline", style, width, points, 1)
    }

    /// `widened`, the figure drawn by `call` (Polyline or Polygon), with
    /// logical units `scale` device pixels (MM_ANISOTROPIC).
    fn widened_by(call: &str, style: u32, width: u32, points: &[(i32, i32)], scale: i32) -> Vec<(i32, i32, u8)> {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Info);
        let pen = if style == 0 {
            gdi(&ctx, &mut memory, "CreatePen", &[0, width, 0])
        } else {
            for i in 0..3 {
                memory.write_u32(0x2000 + i * 4, 0);
            }
            gdi(&ctx, &mut memory, "ExtCreatePen", &[gdipen::PS_GEOMETRIC | style, width, 0x2000, 0, 0])
        };
        gdi(&ctx, &mut memory, "SelectObject", &[hdc, pen]);
        put_points(&mut memory, 0x1000, points);
        gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
        if scale != 1 {
            gdi(&ctx, &mut memory, "SetMapMode", &[hdc, 8]);
            gdi(&ctx, &mut memory, "SetViewportExtEx", &[hdc, scale as u32, scale as u32, 0]);
        }
        gdi(&ctx, &mut memory, call, &[hdc, 0x1000, points.len() as u32]);
        gdi(&ctx, &mut memory, "EndPath", &[hdc]);
        assert_eq!(gdi(&ctx, &mut memory, "WidenPath", &[hdc]), 1);
        // GetPath's points in device units.
        gdi(&ctx, &mut memory, "SetMapMode", &[hdc, 1]);
        let n = gdi(&ctx, &mut memory, "GetPath", &[hdc, 0, 0, 0]);
        gdi(&ctx, &mut memory, "GetPath", &[hdc, 0x3000, 0x4000, n]);
        let kinds = memory.read_bytes(0x4000, n as usize).unwrap();
        (0..n).map(|i| (memory.read_u32(0x3000 + i * 8).unwrap() as i32, memory.read_u32(0x3004 + i * 8).unwrap() as i32, kinds[i as usize])).collect()
    }

    // #325: the rules Windows' points show (scripts/windows-oracle,
    // gdipath/widen_tests.rs has every case recorded there).

    #[test]
    fn widen_path_outlines_an_open_figure_as_one_closed_figure() {
        let (m, l, c) = (PT_MOVETO, PT_LINETO, PT_LINETO | PT_CLOSEFIGURE);
        // Width 4 round the L (10,10) (20,10) (20,20), as on Windows: the
        // start cap from the left side (10,8) to the right (10,12), the
        // right side to the corner, where the line turns right: the first
        // line's end (20,12), the vertex, the second's start (18,10); the
        // end cap; the left side back with the mitre (22,8) between the
        // ends; closed.
        let path = widened(gdipen::PS_ENDCAP_FLAT | gdipen::PS_JOIN_MITER, 4, &[(10, 10), (20, 10), (20, 20)]);
        assert_eq!(path, [(10, 8, m), (10, 12, l), (20, 12, l), (20, 10, l), (18, 10, l), (18, 20, l), (22, 20, l), (22, 10, l), (22, 8, l), (20, 8, c)]);
        // A bevel has nothing between the ends; a square cap is half a
        // width past the end.
        let bevel = widened(gdipen::PS_ENDCAP_SQUARE | gdipen::PS_JOIN_BEVEL, 4, &[(10, 10), (20, 10), (20, 20)]);
        assert_eq!(bevel, [(8, 8, m), (8, 12, l), (20, 12, l), (20, 10, l), (18, 10, l), (18, 22, l), (22, 22, l), (22, 10, l), (20, 8, c)]);
    }

    #[test]
    fn widen_path_has_more_points_than_its_polyline_for_any_width() {
        // Wine's test_widenpath: a six-point polyline with a 10-pixel and
        // a 1-pixel CreatePen pen.
        let polyline = [(100, 0), (200, 0), (300, 100), (300, 200), (200, 300), (100, 300)];
        assert!(widened(0, 10, &polyline).len() > 6);
        assert!(widened(0, 1, &polyline).len() > 6);
    }

    #[test]
    fn widen_path_bevels_a_mitre_over_the_limit() {
        // A 170-degree turn: the mitre would be 22 widths long, over the
        // DC's limit of 10, so it is a bevel.
        let sharp = widened(gdipen::PS_ENDCAP_FLAT | gdipen::PS_JOIN_MITER, 4, &[(10, 10), (100, 10), (10, 18)]);
        let bevelled = widened(gdipen::PS_ENDCAP_FLAT | gdipen::PS_JOIN_BEVEL, 4, &[(10, 10), (100, 10), (10, 18)]);
        assert_eq!(sharp, bevelled);
        assert_eq!(sharp.len(), 9);
    }

    #[test]
    fn widen_path_makes_a_closed_figure_two_closed_outlines() {
        // The right side (inside a clockwise square) from the second
        // vertex round, each corner the two ends with the vertex between;
        // then the left side back from the first vertex, with mitres.
        let (m, l, c) = (PT_MOVETO, PT_LINETO, PT_LINETO | PT_CLOSEFIGURE);
        let square = [(10, 10), (20, 10), (20, 20), (10, 20)];
        let path = widened_by("Polygon", gdipen::PS_ENDCAP_FLAT | gdipen::PS_JOIN_MITER, 4, &square, 1);
        assert_eq!(
            path,
            [
                (20, 12, m), (20, 10, l), (18, 10, l), (18, 20, l), (20, 20, l), (20, 18, l), (10, 18, l), (10, 20, l), (12, 20, l), (12, 10, l), (10, 10, l), (10, 12, c),
                (10, 8, m), (8, 8, l), (8, 10, l), (8, 20, l), (8, 22, l), (10, 22, l), (20, 22, l), (22, 22, l), (22, 20, l), (22, 10, l), (22, 8, l), (20, 8, c),
            ]
        );
    }

    #[test]
    fn widen_path_follows_a_geometric_pens_dashes_and_scales_its_width() {
        let (m, l, c) = (PT_MOVETO, PT_LINETO, PT_LINETO | PT_CLOSEFIGURE);
        let style = gdipen::PS_ENDCAP_FLAT | gdipen::PS_JOIN_MITER;
        // PS_DASH 4 wide: dashes of 12 with gaps of 4, each a figure.
        let dashed = widened(style | 1, 4, &[(20, 20), (100, 20)]);
        assert_eq!(dashed.len(), 20);
        assert_eq!(dashed[..8], [(20, 18, m), (20, 22, l), (32, 22, l), (32, 18, c), (36, 18, m), (36, 22, l), (48, 22, l), (48, 18, c)]);
        // Two device pixels a unit: the pen is 4 units, 8 pixels, wide.
        let scaled = widened_by("Polyline", style, 4, &[(10, 10), (20, 10), (20, 20)], 2);
        assert_eq!(scaled, [(20, 16, m), (20, 24, l), (40, 24, l), (40, 20, l), (36, 20, l), (36, 40, l), (44, 40, l), (44, 20, l), (44, 16, l), (40, 16, c)]);
    }

    #[test]
    fn widen_path_needs_a_finished_path_and_not_a_cosmetic_extended_pen() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Info);
        let failed = |memory: &mut Sparse, name: &str| {
            ctx.shared.borrow_mut().last_error = 0;
            let value = gdi(&ctx, memory, name, &[hdc]);
            (value, ctx.shared.borrow().last_error)
        };
        // No path, or one still open: ERROR_CAN_NOT_COMPLETE.
        assert_eq!(failed(&mut memory, "WidenPath"), (0, ERROR_CAN_NOT_COMPLETE));
        assert_eq!(failed(&mut memory, "FlattenPath"), (0, ERROR_CAN_NOT_COMPLETE));
        gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
        gdi(&ctx, &mut memory, "LineTo", &[hdc, 100, 100]);
        assert_eq!(failed(&mut memory, "WidenPath"), (0, ERROR_CAN_NOT_COMPLETE));
        gdi(&ctx, &mut memory, "EndPath", &[hdc]);
        // A cosmetic pen from ExtCreatePen can't be widened.
        memory.write_u32(0x2000, 0);
        memory.write_u32(0x2004, 0);
        memory.write_u32(0x2008, 0);
        let cosmetic = gdi(&ctx, &mut memory, "ExtCreatePen", &[0, 1, 0x2000, 0, 0]);
        let old = gdi(&ctx, &mut memory, "SelectObject", &[hdc, cosmetic]);
        assert_eq!(failed(&mut memory, "WidenPath"), (0, ERROR_CAN_NOT_COMPLETE));
        gdi(&ctx, &mut memory, "SelectObject", &[hdc, old]);
        // The default pen (one pixel, CreatePen's kind) widens it.
        assert_eq!(gdi(&ctx, &mut memory, "WidenPath", &[hdc]), 1);
        assert!(gdi(&ctx, &mut memory, "GetPath", &[hdc, 0, 0, 0]) > 2);
        // An empty finished path widens to an empty one.
        gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
        gdi(&ctx, &mut memory, "EndPath", &[hdc]);
        assert_eq!(gdi(&ctx, &mut memory, "WidenPath", &[hdc]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "GetPath", &[hdc, 0, 0, 0]), 0);
    }

    #[test]
    fn polygons_fill_by_their_fill_mode() {
        // Two nested squares: alternate leaves a hole, winding does not.
        let mut both = Path::default();
        for square in [[(0, 0), (10, 0), (10, 10), (0, 10)], [(3, 3), (7, 3), (7, 7), (3, 7)]] {
            for (i, &p) in square.iter().enumerate() {
                both.push(p, if i == 0 { PT_MOVETO } else { PT_LINETO });
            }
            both.close();
        }
        let row = |spans: &[(i32, i32, i32)], y: i32| -> Vec<(i32, i32)> { spans.iter().filter(|s| s.0 == y).map(|s| (s.1, s.2)).collect() };
        assert_eq!(row(&fill_spans(&both, (0, 0), false), 5), vec![(0, 3), (7, 10)]);
        assert_eq!(row(&fill_spans(&both, (0, 0), true), 5), vec![(0, 10)]);
        assert_eq!(row(&fill_spans(&both, (0, 0), false), 1), vec![(0, 10)]);
        // Moved by the DC's origin.
        assert_eq!(row(&fill_spans(&both, (100, 50), false), 51), vec![(100, 110)]);
    }

    /// A 16x16 white bitmap DC with the black brush and no pen.
    fn canvas(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
        let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[hdc, 16, 16]);
        gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
        gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, 16, 16, 0x00FF_0062]);
        let black = gdi(ctx, memory, "GetStockObject", &[4]);
        gdi(ctx, memory, "SelectObject", &[hdc, black]);
        let no_pen = gdi(ctx, memory, "GetStockObject", &[8]);
        gdi(ctx, memory, "SelectObject", &[hdc, no_pen]);
        hdc
    }

    /// Rows 0 to 3 of a canvas, '#' for black.
    fn rows(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> Vec<String> {
        (0..4).map(|y| (0..8).map(|x| if gdi(ctx, memory, "GetPixel", &[hdc, x, y]) == 0 { '#' } else { '.' }).collect()).collect()
    }

    #[test]
    fn a_filled_path_takes_a_diagonal_edges_pixels_by_their_corners() {
        // The triangle (0,0) (6,2) (0,2). Windows' region rule takes the
        // edge's x at the top of each row, rounded up: 0 on row 0, so
        // nothing; 3 on row 1, so x 0 to 2. Sampling pixel centres, as
        // paths did before #326, filled x 0 to 1 on row 0 and 0 to 4 on
        // row 1.
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let triangle = [(0, 0), (6, 2), (0, 2)];
        let hdc = canvas(&ctx, &mut memory);
        put_points(&mut memory, 0x1000, &triangle);
        gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
        gdi(&ctx, &mut memory, "Polygon", &[hdc, 0x1000, 3]);
        gdi(&ctx, &mut memory, "EndPath", &[hdc]);
        assert_eq!(gdi(&ctx, &mut memory, "FillPath", &[hdc]), 1);
        let filled = rows(&ctx, &mut memory, hdc);
        assert_eq!(filled, ["........", "###.....", "........", "........"]);
        // The same pixels as Polygon's (no pen), and StrokeAndFillPath's
        // fill.
        let hdc = canvas(&ctx, &mut memory);
        gdi(&ctx, &mut memory, "Polygon", &[hdc, 0x1000, 3]);
        assert_eq!(rows(&ctx, &mut memory, hdc), filled);
        let hdc = canvas(&ctx, &mut memory);
        gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
        gdi(&ctx, &mut memory, "Polygon", &[hdc, 0x1000, 3]);
        gdi(&ctx, &mut memory, "EndPath", &[hdc]);
        gdi(&ctx, &mut memory, "StrokeAndFillPath", &[hdc]);
        assert_eq!(rows(&ctx, &mut memory, hdc), filled);
    }

    #[test]
    fn a_paths_region_is_the_polygon_region_of_its_points() {
        // A slanted quadrilateral: PathToRegion gives CreatePolygonRgn's
        // region of the same points, row for row.
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Info);
        let quad = [(1, 0), (13, 3), (9, 11), (0, 7)];
        put_points(&mut memory, 0x1000, &quad);
        gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
        gdi(&ctx, &mut memory, "Polygon", &[hdc, 0x1000, 4]);
        gdi(&ctx, &mut memory, "EndPath", &[hdc]);
        let from_path = gdi(&ctx, &mut memory, "PathToRegion", &[hdc]);
        let polygon = gdi(&ctx, &mut memory, "CreatePolygonRgn", &[0x1000, 4, 1]);
        let pixels = |handle: u32| -> Vec<(i32, i32)> {
            let shared = ctx.shared.borrow();
            let Some(GdiObject::Region(region)) = shared.gdi.objects.get(&handle) else { panic!("no region") };
            (0..16).flat_map(|y| (0..16).map(move |x| (x, y))).filter(|&(x, y)| region.contains(x, y)).collect()
        };
        assert_eq!(pixels(from_path), pixels(polygon));
        // Row 1 by hand, x = x_top + ceil((y - y_top) * dx / dy): the left
        // edge from (1,0) to (0,7) is at 1 + ceil(-1/7) = 1, the right one
        // from (1,0) to (13,3) at 1 + ceil(12/3) = 5. So x 1 to 4.
        let shared = ctx.shared.borrow();
        let Some(GdiObject::Region(region)) = shared.gdi.objects.get(&from_path) else { panic!("no region") };
        let row1: Vec<i32> = (0..16).filter(|&x| region.contains(x, 1)).collect();
        assert_eq!(row1, [1, 2, 3, 4]);
    }

    #[test]
    fn world_transforms_combine_in_gm_advanced_only() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Info);
        let xform = |memory: &mut Sparse, va: u32, x: [f32; 6]| {
            memory.write_bytes(va, &x.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        };
        xform(&mut memory, 0x1000, [2.0, 0.0, 0.0, 3.0, 5.0, 7.0]);
        assert_eq!(gdi(&ctx, &mut memory, "SetWorldTransform", &[hdc, 0x1000]), 0);
        assert_eq!(gdi(&ctx, &mut memory, "SetGraphicsMode", &[hdc, 2]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "SetWorldTransform", &[hdc, 0x1000]), 1);
        assert_eq!(ctx.shared.borrow().gdi.dcs[&hdc].attrs.lp_to_dp(1, 1), (7, 10));
        assert_eq!(ctx.shared.borrow().gdi.dcs[&hdc].attrs.dp_to_lp(7, 10), (1, 1));
        // A translation applied after it (MWT_RIGHTMULTIPLY).
        xform(&mut memory, 0x1000, [1.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        assert_eq!(gdi(&ctx, &mut memory, "ModifyWorldTransform", &[hdc, 0x1000, 3]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "GetWorldTransform", &[hdc, 0x2000]), 1);
        assert_eq!(read_xform(&mut memory, 0x2000).unwrap(), [2.0, 0.0, 0.0, 3.0, 6.0, 8.0]);
        // Not back to GM_COMPATIBLE until it is reset.
        assert_eq!(gdi(&ctx, &mut memory, "SetGraphicsMode", &[hdc, 1]), 0);
        assert_eq!(gdi(&ctx, &mut memory, "ModifyWorldTransform", &[hdc, 0, 1]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "SetGraphicsMode", &[hdc, 1]), 2);
        assert_eq!(gdi(&ctx, &mut memory, "GetGraphicsMode", &[hdc]), 1);
    }

    #[test]
    fn a_filled_path_paints_with_the_brush() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[hdc, 16, 16]);
        gdi(&ctx, &mut memory, "SelectObject", &[hdc, bitmap]);
        gdi(&ctx, &mut memory, "PatBlt", &[hdc, 0, 0, 16, 16, 0x00FF_0062]);
        let black = gdi(&ctx, &mut memory, "GetStockObject", &[4]);
        gdi(&ctx, &mut memory, "SelectObject", &[hdc, black]);
        gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
        put_points(&mut memory, 0x1000, &[(2, 2), (12, 2), (12, 12), (2, 12)]);
        gdi(&ctx, &mut memory, "Polygon", &[hdc, 0x1000, 4]);
        gdi(&ctx, &mut memory, "EndPath", &[hdc]);
        assert_eq!(gdi(&ctx, &mut memory, "FillPath", &[hdc]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[hdc, 5, 5]), 0);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[hdc, 13, 5]), 0xFFFFFF);
        // No path is left to fill.
        assert_eq!(gdi(&ctx, &mut memory, "FillPath", &[hdc]), 0);
    }

    // The points below are those of Wine's GDI_Bezier (worked out with a
    // line-for-line copy of its C, integer division and all).

    #[test]
    fn a_bezier_is_split_in_halves_until_flat_within_a_pixel() {
        // An S: the two halves' halves differ, as the midpoints round
        // half up in sixteenths.
        assert_eq!(bezier_lines([(10, 10), (20, 10), (10, 20), (20, 20)]), vec![(10, 10), (13, 11), (14, 12), (15, 15), (16, 18), (20, 20)]);
        // An arch: nine lines, not symmetric either.
        assert_eq!(
            bezier_lines([(0, 0), (0, 40), (40, 40), (40, 0)]),
            vec![(0, 0), (2, 13), (6, 23), (13, 28), (20, 30), (27, 28), (31, 26), (34, 23), (38, 13), (40, 0)]
        );
        // A quarter turn.
        assert_eq!(bezier_lines([(0, 0), (10, 0), (20, 10), (20, 20)]), vec![(0, 0), (7, 2), (11, 4), (14, 6), (18, 13), (20, 20)]);
        // A straight one is one line.
        assert_eq!(bezier_lines([(0, 0), (3, 0), (6, 0), (9, 0)]), vec![(0, 0), (9, 0)]);
    }

    #[test]
    fn flatten_path_turns_beziers_into_gdis_lines() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Info);
        gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
        put_points(&mut memory, 0x1000, &[(0, 0), (0, 40), (40, 40), (40, 0)]);
        gdi(&ctx, &mut memory, "PolyBezier", &[hdc, 0x1000, 4]);
        gdi(&ctx, &mut memory, "EndPath", &[hdc]);
        assert_eq!(gdi(&ctx, &mut memory, "FlattenPath", &[hdc]), 1);
        // The lines Windows' FlattenPath makes, in sixteenths (#1102:
        // `fixed::flatten_bezier`, 300 measured paths in `shape_tests`),
        // which GetPath rounds; not Wine's ten of `bezier_lines`.
        let mut lines = vec![(0, 0)];
        fixed::flatten_bezier([(0.0, 0.0), (0.0, 640.0), (640.0, 640.0), (640.0, 0.0)], &mut lines);
        let n = gdi(&ctx, &mut memory, "GetPath", &[hdc, 0, 0, 0]);
        assert_eq!(n, 9);
        gdi(&ctx, &mut memory, "GetPath", &[hdc, 0x2000, 0x3000, n]);
        let points: Vec<(i32, i32)> = (0..n).map(|i| (memory.read_u32(0x2000 + i * 8).unwrap() as i32, memory.read_u32(0x2004 + i * 8).unwrap() as i32)).collect();
        assert_eq!(points, lines.iter().map(|p| ((p.0 + 8).div_euclid(16), (p.1 + 8).div_euclid(16))).collect::<Vec<_>>());
        assert_eq!((points[0], points[4], points[8]), ((0, 0), (20, 30), (40, 0)));
        let kinds = memory.read_bytes(0x3000, n as usize).unwrap();
        assert_eq!(kinds[0], PT_MOVETO);
        assert!(kinds[1..].iter().all(|&k| k == PT_LINETO));
    }
}

#[cfg(test)]
mod windows_paths;

#[cfg(test)]
mod widen_tests;

#[cfg(test)]
mod shape_tests;

#[cfg(test)]
mod origin_tests;

#[cfg(test)]
mod high_tests;
