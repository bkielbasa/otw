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
        dwrite::{outline_figures, Segment},
        gdi::{self, DcAttrs, GdiObject, IDENTITY},
        gdipen,
        gfx::{self, Region},
        ApiContext, ApiOutcome, GuestMemory,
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

    /// Béziers replaced by lines.
    fn flattened(&self) -> Path {
        let mut path = Path { open: self.open, points: Vec::new(), new_stroke: self.new_stroke, pos: self.pos };
        for (polygon, closed) in self.polygons() {
            for (k, p) in polygon.iter().enumerate() {
                path.points.push((p.0, p.1, if k == 0 { PT_MOVETO } else { PT_LINETO }));
            }
            if closed {
                path.close();
            }
        }
        path
    }
}

// ── WidenPath (#315) ─────────────────────────────────────────────────────

/// A pen as WidenPath sees it: its whole style, its width (the width it
/// was made with: logical units, not scaled to the device) and the DC's
/// mitre limit.
#[derive(Clone, Copy, Debug)]
pub struct WidenPen {
    pub style: u32,
    pub width: i32,
    pub miter: f32,
}

/// Half away from zero (Wine's `round` in path.c).
fn round_away(v: f64) -> i32 {
    v.round() as i32
}

/// How a curve's points become whole device points.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Snap {
    /// To the nearest, halves up (Wine's `PATH_ScaleNormalizedPoint`).
    Nearest,
    /// As Windows' paths show (#339): first to a sixteenth of a pixel
    /// (GDI's 28.4 fixed point), down or (`x_up`, `y_up`) up, then to the
    /// nearest pixel, halves up. Which way each axis goes depends on the
    /// shape and the arc direction: see `Snap::ellipse` and `Snap::arc`.
    Sixteenths { x_up: bool, y_up: bool },
}

impl Snap {
    /// Ellipse and RoundRect: x down; y up counterclockwise, down
    /// clockwise. All 325 Ellipse points in Wine's tables taken on
    /// Windows come out right this way, where rounding each point once to
    /// the nearest missed 6 (y = 24.477 is 25 on Windows in the
    /// counterclockwise Ellipse(20,20,40,40) of GM_ADVANCED, and 24 in
    /// the clockwise one).
    fn ellipse(clockwise: bool) -> Snap {
        Snap::Sixteenths { x_up: false, y_up: !clockwise }
    }

    /// Arc, ArcTo, Chord and Pie: the other way from an ellipse
    /// on both axes, as if Windows built them turned through 180 degrees
    /// (ArcTo(200,200,400,300,...) starts at (229,215) from y = 214.498,
    /// and its next quarter has x = 354.45 at 355).
    fn arc(clockwise: bool) -> Snap {
        Snap::Sixteenths { x_up: true, y_up: clockwise }
    }

    fn apply(self, v: f64, up: bool) -> i32 {
        match self {
            Snap::Nearest => (v + 0.5).floor() as i32,
            Snap::Sixteenths { .. } => {
                // A margin for the error of cos and sin, so a point that
                // is on a sixteenth stays there.
                let f = if up { (v * 16.0 - 1e-6).ceil() } else { (v * 16.0 + 1e-6).floor() } as i32;
                (f + 8) >> 4
            }
        }
    }

    fn point(self, x: f64, y: f64) -> (i32, i32) {
        match self {
            Snap::Nearest => (self.apply(x, false), self.apply(y, false)),
            Snap::Sixteenths { x_up, y_up } => (self.apply(x, x_up), self.apply(y, y_up)),
        }
    }
}

/// A Bézier's points for part of an arc in the box `corners` from angle
/// `from` to `to` (a quarter turn at most), with its start if `with_start`
/// (Wine's `PATH_DoArcPart`), made whole pixels by `snap`.
fn arc_part(out: &mut Vec<(i32, i32)>, corners: [(f64, f64); 2], from: f64, to: f64, with_start: bool, snap: Snap) {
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
    let scale = |x: f64, y: f64| {
        let gx = corners[0].0 + (corners[1].0 - corners[0].0) * 0.5 * (x + 1.0);
        let gy = corners[0].1 + (corners[1].1 - corners[0].1) * 0.5 * (y + 1.0);
        snap.point(gx, gy)
    };
    for i in usize::from(!with_start)..4 {
        out.push(scale(xs[i], ys[i]));
    }
}

/// The outline a pen would paint along a flattened path's figures
/// (device points with PT_* types), as WidenPath makes it: for each
/// figure, one side (its start cap, the outer or inner corner points of
/// each vertex and its end cap) then the other side back; a closed
/// figure is two figures, its outer and inner sides. None if the path
/// is not made of figures that each start with a move.
///
/// This is Wine's `PATH_WidenPath` (dlls/win32u/path.c), but for one
/// thing: Wine puts a square cap's corners ahead of the line's end
/// (at 45 degrees either side of the line's direction), so a square cap
/// came out shorter than a flat one; they are behind it here, half the
/// pen's width out, as the cap is drawn. Like Wine, the corners' and
/// round caps' Bézier points become points of lines, every point but a
/// figure's first is a PT_LINETO, and the pen's dashes are not followed.
pub fn widen(points: &[(i32, i32, u8)], pen: WidenPen) -> Option<Vec<(i32, i32, u8)>> {
    use core::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, SQRT_2};
    let endcap = pen.style & gdipen::PS_ENDCAP_MASK;
    let join = pen.style & gdipen::PS_JOIN_MASK;
    let width_in = pen.width / 2;
    let width_out = pen.width - width_in;
    let (inw, outw) = (width_in as f64, width_out as f64);
    // The figures.
    let mut strokes: Vec<Vec<(i32, i32, u8)>> = Vec::new();
    for (i, &p) in points.iter().enumerate() {
        if (i == 0 || points[i - 1].2 & PT_CLOSEFIGURE != 0) && p.2 != PT_MOVETO {
            return None;
        }
        match p.2 {
            PT_MOVETO => strokes.push(vec![p]),
            PT_LINETO | 3 => strokes.last_mut()?.push(p),
            _ => return None,
        }
    }
    let mut out = Vec::new();
    for stroke in strokes.iter().filter(|s| s.len() >= 2) {
        let n = stroke.len();
        let closed = stroke[n - 1].2 & PT_CLOSEFIGURE != 0;
        let pt = |i: usize| (stroke[i].0 as f64, stroke[i].1 as f64);
        let (mut up, mut down): (Vec<(i32, i32)>, Vec<(i32, i32)>) = (Vec::new(), Vec::new());
        for j in 0..n {
            if !closed && (j == 0 || j == n - 1) {
                let ((xo, yo), (xa, ya)) = if j == 0 { (pt(0), pt(1)) } else { (pt(j), pt(j - 1)) };
                let theta = (ya - yo).atan2(xa - xo);
                let at = |r: f64, angle: f64| (xo as i32 + round_away(r * angle.cos()), yo as i32 + round_away(r * angle.sin()));
                match endcap {
                    gdipen::PS_ENDCAP_SQUARE => {
                        up.push(at(SQRT_2 * outw, theta + 3.0 * FRAC_PI_4));
                        up.push(at(SQRT_2 * inw, theta - 3.0 * FRAC_PI_4));
                    }
                    gdipen::PS_ENDCAP_FLAT => {
                        up.push(at(outw, theta + FRAC_PI_2));
                        up.push((xo as i32 - round_away(inw * (theta + FRAC_PI_2).cos()), yo as i32 - round_away(inw * (theta + FRAC_PI_2).sin())));
                    }
                    _ => {
                        let corners = [(xo - inw, yo - inw), (xo + outw, yo + outw)];
                        arc_part(&mut up, corners, theta + FRAC_PI_2, theta + 3.0 * FRAC_PI_4, j == 0, Snap::Nearest);
                        arc_part(&mut up, corners, theta + 3.0 * FRAC_PI_4, theta + PI, false, Snap::Nearest);
                        arc_part(&mut up, corners, theta + PI, theta + 5.0 * FRAC_PI_4, false, Snap::Nearest);
                        arc_part(&mut up, corners, theta + 5.0 * FRAC_PI_4, theta + 3.0 * FRAC_PI_2, false, Snap::Nearest);
                    }
                }
                continue;
            }
            // A vertex: the points of the corner, the inner side's and the
            // outer side's.
            let (previous, next) = if j > 0 && j < n - 1 {
                (j - 1, j + 1)
            } else if j == 0 {
                (n - 1, 1)
            } else {
                (j - 1, 0)
            };
            let ((xo, yo), (xa, ya), (xb, yb)) = (pt(j), pt(previous), pt(next));
            let theta = (yo - ya).atan2(xo - xa);
            let mut alpha = (yb - yo).atan2(xb - xo) - theta;
            if alpha > 0.0 {
                alpha -= PI;
            } else {
                alpha += PI;
            }
            let mut joint = join;
            if joint == gdipen::PS_JOIN_MITER && (pen.miter as f64) < (1.0 / (alpha / 2.0).sin()).abs() {
                joint = gdipen::PS_JOIN_BEVEL;
            }
            if alpha == 0.0 {
                continue;
            }
            let (o, s) = (xo as i32, yo as i32);
            // +1 where Wine adds, -1 where it takes away, for alpha > 0.
            let k = if alpha > 0.0 { 1 } else { -1 };
            let off = |r: f64, angle: f64| (round_away(r * angle.cos()), round_away(r * angle.sin()));
            let (inside, outside) = if alpha > 0.0 { (&mut up, &mut down) } else { (&mut down, &mut up) };
            let a = off(inw, theta + FRAC_PI_2);
            inside.push((o - k * a.0, s - k * a.1));
            let b = off(inw, FRAC_PI_2 + alpha + theta);
            inside.push((o + k * b.0, s + k * b.1));
            match joint {
                gdipen::PS_JOIN_MITER => {
                    let miter_width = (outw / (FRAC_PI_2 - alpha.abs() / 2.0).cos()).abs();
                    let m = off(miter_width, theta + alpha / 2.0);
                    outside.push((o + m.0, s + m.1));
                }
                _ => {
                    let a = off(outw, theta + FRAC_PI_2);
                    let b = off(outw, FRAC_PI_2 + alpha + theta);
                    outside.push((o + k * a.0, s + k * a.1));
                    if joint != gdipen::PS_JOIN_BEVEL {
                        let m = off(outw, theta + alpha / 2.0);
                        outside.push((o + m.0, s + m.1));
                    }
                    outside.push((o - k * b.0, s - k * b.1));
                }
            }
        }
        for (i, p) in up.iter().enumerate() {
            out.push((p.0, p.1, if i == 0 { PT_MOVETO } else { PT_LINETO }));
        }
        for (i, p) in down.iter().rev().enumerate() {
            out.push((p.0, p.1, if i == 0 && closed { PT_MOVETO } else { PT_LINETO }));
        }
    }
    Some(out)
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
/// its figures (Béziers flattened, each closed) as polygons of whole
/// device points, filled as one by Windows' polygon region rule
/// (`gfx::polypolygon_spans`), even-odd or (`winding`) nonzero. Windows
/// and Wine (`path_to_region`) hand a path's points to the region code
/// CreatePolyPolygonRgn uses, so a path fills the pixels a Polygon of the
/// same points does, not those whose centres it covers (#326).
pub fn fill_spans(path: &Path, shift: (i32, i32), winding: bool) -> Vec<(i32, i32, i32)> {
    let polygons: Vec<Vec<(i32, i32)>> = path
        .polygons()
        .into_iter()
        .map(|(points, _)| points.iter().map(|&(x, y)| (gdi_round(x as f64) + shift.0, gdi_round(y as f64) + shift.1)).collect::<Vec<_>>())
        .filter(|p| p.len() >= 2)
        .collect();
    if polygons.is_empty() {
        return Vec::new();
    }
    let polygons: Vec<&[(i32, i32)]> = polygons.iter().map(Vec::as_slice).collect();
    gfx::polypolygon_spans(&polygons, winding)
}

// ── Shapes in a path (#324) ──────────────────────────────────────────────
//
// As Windows records them, after Wine's path driver (dlls/win32u/path.c),
// whose output Wine's gdi32 path tests check against points taken on
// Windows: the corners in device units, the curves as Bézier quarter arcs.

/// A rectangle's corners in device units, top-left and bottom-right, less
/// the right and bottom edges in GM_COMPATIBLE; None for an empty one in
/// GM_COMPATIBLE (Wine's `PATH_CheckCorners`).
fn corners(attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32) -> Option<[(i32, i32); 2]> {
    let (a, b) = (device_point(attrs, x1, y1), device_point(attrs, x2, y2));
    let (c0, mut c1) = ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)));
    if !attrs.advanced {
        if c0.0 == c1.0 || c0.1 == c1.1 {
            return None;
        }
        c1 = (c1.0 - 1, c1.1 - 1);
    }
    Some([c0, c1])
}

/// Rectangle: four lines from the top-right corner, counterclockwise on
/// the screen (clockwise with AD_CLOCKWISE), closed.
fn add_rectangle(path: &mut Path, attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32) {
    let Some([c0, c1]) = corners(attrs, x1, y1, x2, y2) else { return };
    let mut points = [(c1.0, c0.1), c0, (c0.0, c1.1), c1];
    if attrs.arc_direction == 2 {
        points.reverse();
    }
    for (i, &p) in points.iter().enumerate() {
        path.push(p, if i == 0 { PT_MOVETO } else { PT_LINETO });
    }
    path.close();
}

/// The quarter turns of an ellipse, counterclockwise on the screen from
/// the right (y grows down, so the angles go down from 0).
const QUARTERS: [(f64, f64); 4] = {
    use core::f64::consts::{FRAC_PI_2, PI};
    [(0.0, -FRAC_PI_2), (-FRAC_PI_2, -PI), (-PI, -3.0 * FRAC_PI_2), (-3.0 * FRAC_PI_2, -2.0 * PI)]
};

/// Adds `points` with their types, reversed for AD_CLOCKWISE, and closes
/// the figure.
fn push_closed(path: &mut Path, attrs: &DcAttrs, mut points: Vec<(i32, i32)>, kind: impl Fn(usize) -> u8) {
    if attrs.arc_direction == 2 {
        points.reverse();
    }
    for (i, &p) in points.iter().enumerate() {
        path.push(p, kind(i));
    }
    path.close();
}

/// Ellipse: four quarter-turn Béziers from the middle of the right side,
/// round the way the arc direction says, closed. Each point is the
/// rounded point of the ellipse in the box (as an arc's are), not an
/// offset from a side: so the last point is the first, where Wine's
/// offsets from the bottom left a box of odd height a pixel short
/// (Windows: (39,30) both ends for Ellipse(20,20,40,40)).
fn add_ellipse(path: &mut Path, attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32) {
    let Some([c0, c1]) = corners(attrs, x1, y1, x2, y2) else { return };
    let corners = [(c0.0 as f64, c0.1 as f64), (c1.0 as f64, c1.1 as f64)];
    let mut points = Vec::with_capacity(13);
    for (i, &(from, to)) in QUARTERS.iter().enumerate() {
        arc_part(&mut points, corners, from, to, i == 0, Snap::ellipse(attrs.arc_direction == 2));
    }
    push_closed(path, attrs, points, |i| if i == 0 { PT_MOVETO } else { PT_BEZIERTO });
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
fn add_round_rect(path: &mut Path, attrs: &DcAttrs, x1: i32, y1: i32, x2: i32, y2: i32, ew: i32, eh: i32) {
    if ew == 0 || eh == 0 {
        return add_rectangle(path, attrs, x1, y1, x2, y2);
    }
    let Some([c0, c1]) = corners(attrs, x1, y1, x2, y2) else { return };
    // The whole rectangle: one more each way in GM_COMPATIBLE.
    let grow = if attrs.advanced { 0 } else { 1 };
    let (l, t, r, b) = (c0.0 as f64, c0.1 as f64, (c1.0 + grow) as f64, (c1.1 + grow) as f64);
    let (o, e) = (device_point(attrs, 0, 0), device_point(attrs, ew, eh));
    let (mut ew, mut eh) = (((e.0 - o.0).abs() as f64).min(r - l), ((e.1 - o.1).abs() as f64).min(b - t));
    if ew == 0.0 || eh == 0.0 {
        (ew, eh) = (0.0, 0.0);
    }
    // Into the rectangle less its edges.
    let (sx, sy) = if grow == 1 { ((r - l - 1.0) / (r - l), (b - t - 1.0) / (b - t)) } else { (1.0, 1.0) };
    let squeeze = |(x, y): (f64, f64)| (l + (x - l) * sx, t + (y - t) * sy);
    // Top right, top left, bottom left, bottom right.
    let boxes = [[(r - ew, t), (r, t + eh)], [(l, t), (l + ew, t + eh)], [(l, b - eh), (l + ew, b)], [(r - ew, b - eh), (r, b)]];
    let mut points = Vec::with_capacity(16);
    for (corner, &(from, to)) in boxes.iter().zip(QUARTERS.iter()) {
        arc_part(&mut points, corner.map(squeeze), from, to, true, Snap::ellipse(attrs.arc_direction == 2));
    }
    push_closed(path, attrs, points, |i| match i {
        0 => PT_MOVETO,
        4 | 8 | 12 => PT_LINETO,
        _ => PT_BEZIERTO,
    });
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

/// Arc, ArcTo, Chord, Pie and AngleArc (Wine's `PATH_Arc`): the ellipse in
/// the logical rectangle from the ray through `start` to the ray through
/// `end`, `clockwise` or not, as one Bézier per quadrant it crosses. The
/// first starts the figure (a line to it for ArcTo); a quadrant boundary
/// the end lies on still gets a Bézier of no length after it, as on
/// Windows.
#[allow(clippy::too_many_arguments)]
fn add_arc(path: &mut Path, attrs: &DcAttrs, rect: [i32; 4], start: (i32, i32), end: (i32, i32), clockwise: bool, kind: ArcEnd, shrink: bool) {
    use core::f64::consts::{FRAC_PI_2, PI};
    if rect[0] == rect[2] || rect[1] == rect[3] {
        return;
    }
    let f = |x: i32, y: i32| to_device64(attrs, x as f64, y as f64);
    let mut c = [f(rect[0], rect[1]), f(rect[2], rect[3])];
    // Wine swaps through an INT, which cuts the fraction off the corner
    // that moves to the bottom right.
    if c[0].0 > c[1].0 {
        let t = c[0].0.trunc();
        c[0].0 = c[1].0;
        c[1].0 = t;
    }
    if c[0].1 > c[1].1 {
        let t = c[0].1.trunc();
        c[0].1 = c[1].1;
        c[1].1 = t;
    }
    let angle = |p: (i32, i32)| {
        let p = f(p.0, p.1);
        let x = (p.0 - c[0].0) / (c[1].0 - c[0].0) * 2.0 - 1.0;
        let y = (p.1 - c[0].1) / (c[1].1 - c[0].1) * 2.0 - 1.0;
        y.atan2(x)
    };
    let from = angle(start);
    let mut to = angle(end);
    if clockwise {
        if to <= from {
            to += 2.0 * PI;
        }
    } else if to >= from {
        to -= 2.0 * PI;
    }
    // A Pie's centre is the whole box's, cut to whole pixels (Windows:
    // (58,61) for Pie(52,54,65,68); Wine took it from the box less its
    // right and bottom edges, (58,60)).
    let centre = (((c[0].0 + c[1].0) / 2.0) as i32, ((c[0].1 + c[1].1) / 2.0) as i32);
    // GM_COMPATIBLE leaves out the right and bottom edges, but not for
    // AngleArc, whose circle Windows keeps whole (its 100-pixel circle
    // round (300,300) starts at (371,229), not (370,229)).
    if !attrs.advanced && shrink {
        c[1] = (c[1].0 - 1.0, c[1].1 - 1.0);
    }
    if kind == ArcEnd::To {
        path.start_stroke();
    }
    // AngleArc, whose circle is not shrunk, keeps x down as an ellipse
    // does: the second AngleArc of Wine's table has x = 271.469 at 271,
    // which the arcs' x up would make 272.
    let snap = if shrink { Snap::arc(clockwise) } else { Snap::Sixteenths { x_up: false, y_up: clockwise } };
    let mut first = true;
    let mut quadrant_end = 0.0;
    loop {
        let quadrant_start = if first {
            quadrant_end = if clockwise { ((from / FRAC_PI_2).floor() + 1.0) * FRAC_PI_2 } else { ((from / FRAC_PI_2).ceil() - 1.0) * FRAC_PI_2 };
            from
        } else {
            let s = quadrant_end;
            quadrant_end += if clockwise { FRAC_PI_2 } else { -FRAC_PI_2 };
            s
        };
        let last = (clockwise && to < quadrant_end) || (!clockwise && to > quadrant_end);
        if last {
            quadrant_end = to;
        }
        let mut points = Vec::with_capacity(4);
        arc_part(&mut points, c, quadrant_start, quadrant_end, first, snap);
        for (i, &p) in points.iter().enumerate() {
            let kind = match (first, i) {
                (true, 0) if kind == ArcEnd::To => PT_LINETO,
                (true, 0) => PT_MOVETO,
                _ => PT_BEZIERTO,
            };
            path.push(p, kind);
        }
        first = false;
        if last {
            break;
        }
    }
    match kind {
        ArcEnd::To => path.update_pos(),
        ArcEnd::Arc => {}
        ArcEnd::Chord => path.close(),
        ArcEnd::Pie => {
            path.push(centre, PT_LINETO | PT_CLOSEFIGURE);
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

/// A logical point in device units (relative to the DC), unrounded.
fn to_device64(attrs: &DcAttrs, x: f64, y: f64) -> (f64, f64) {
    let w = attrs.world.map(f64::from);
    page_to_device(attrs, x * w[0] + y * w[2] + w[4], x * w[1] + y * w[3] + w[5])
}

/// A logical point in device units (relative to the DC), unrounded.
pub fn to_device(attrs: &DcAttrs, x: f32, y: f32) -> (f32, f32) {
    let (x, y) = to_device64(attrs, x as f64, y as f64);
    (x as f32, y as f32)
}

/// A logical point in device units, rounded as a path keeps it (Wine's
/// `lp_to_dp`: GDI_ROUND, halves up).
fn device_point(attrs: &DcAttrs, x: i32, y: i32) -> (i32, i32) {
    let (x, y) = to_device64(attrs, x as f64, y as f64);
    (gdi_round(x), gdi_round(y))
}

/// GDI_ROUND: to the nearest, halves up.
fn gdi_round(v: f64) -> i32 {
    (v + 0.5).floor() as i32
}

/// The linear part of logical to device units, as (xx, yx, xy, yy): a
/// logical vector (x, y) is (xx·x + xy·y, yx·x + yy·y) on the device.
pub fn linear(attrs: &DcAttrs) -> [f32; 4] {
    let o = to_device(attrs, 0.0, 0.0);
    let x = to_device(attrs, 1.0, 0.0);
    let y = to_device(attrs, 0.0, 1.0);
    [x.0 - o.0, x.1 - o.1, y.0 - o.0, y.1 - o.1]
}

fn read_xform<M: GuestMemory + ?Sized>(memory: &mut M, va: u32) -> Option<[f32; 6]> {
    if va == 0 {
        return None;
    }
    let bytes = memory.read_bytes(va, 24)?;
    let mut xform = [0.0; 6];
    for (i, value) in xform.iter_mut().enumerate() {
        *value = f32::from_le_bytes([bytes[i * 4], bytes[i * 4 + 1], bytes[i * 4 + 2], bytes[i * 4 + 3]]);
    }
    Some(xform)
}

fn write_xform<M: GuestMemory + ?Sized>(memory: &mut M, va: u32, xform: &[f32; 6]) -> bool {
    let bytes: Vec<u8> = xform.iter().flat_map(|v| v.to_le_bytes()).collect();
    va != 0 && memory.write_bytes(va, &bytes).is_some()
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

pub fn dispatch<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let hdc = args[0];
    let value = match name {
        "BeginPath" => {
            if attrs(ctx, hdc).is_none() {
                return Some(ApiOutcome::new(0, count));
            }
            // The path's current position starts at the DC's.
            let pos = attrs(ctx, hdc).map_or((0, 0), |a| device_point(&a, a.pos.0, a.pos.1));
            ctx.shared.borrow_mut().gdipath.paths.insert(hdc, Path::opened((pos.0 as f32, pos.1 as f32)));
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
                let cosmetic_ext = pen.ext.is_some() && pen.style & gdipen::PS_TYPE_MASK != gdipen::PS_GEOMETRIC;
                (!cosmetic_ext).then_some(WidenPen { style: pen.style, width: pen.width, miter: dc.attrs.miter_limit })
            });
            let widened = match (shared.gdipath.paths.get(&hdc), pen) {
                (Some(path), Some(Some(pen))) if !path.open => {
                    let flat: Vec<(i32, i32, u8)> = path.flattened().points.iter().map(|&(x, y, t)| (x.round() as i32, y.round() as i32, t)).collect();
                    widen(&flat, pen).map(|points| Path { points: points.into_iter().map(|(x, y, t)| (x as f32, y as f32, t)).collect(), ..path.clone() })
                }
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
            gdi::with_dc(ctx, memory, hdc, |target, dctx| {
                let (ox, oy) = dctx.origin;
                if fill && !dctx.fill.is_null() {
                    let spans = fill_spans(&path, dctx.origin, dctx.attrs.poly_fill == 2);
                    target.fill_spans(&spans, &dctx.fill, dctx.attrs.rop2, dctx.brush_origin(), dctx.mono);
                }
                if stroke && !dctx.pen.null {
                    for (polygon, closed) in &polygons {
                        let points: Vec<(i32, i32)> = polygon.iter().map(|&(x, y)| (gdi_round(x as f64) + ox, gdi_round(y as f64) + oy)).collect();
                        // A filled figure is closed; a stroked one only if
                        // CloseFigure closed it. Each figure is a polyline
                        // of the pen's, joined and capped (#304).
                        gdi::stroke_polyline(target, dctx, &points, (*closed || fill) && points.len() > 2);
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
            let (apt, aj, wanted) = (args[1], args[2], args[3]);
            if wanted == 0 {
                points.len() as u32
            } else if (wanted as usize) < points.len() {
                u32::MAX
            } else {
                for (i, &(x, y, kind)) in points.iter().enumerate() {
                    let (lx, ly) = attrs.dp_to_lp(x.round() as i32, y.round() as i32);
                    let _ = memory.write_u32(apt + i as u32 * 8, lx as u32);
                    let _ = memory.write_u32(apt + i as u32 * 8 + 4, ly as u32);
                    let _ = memory.write_bytes(aj + i as u32, &[kind]);
                }
                points.len() as u32
            }
        }
        "GetGraphicsMode" => attrs(ctx, hdc).map_or(0, |a| if a.advanced { 2 } else { 1 }),
        "SetWorldTransform" | "ModifyWorldTransform" => {
            let xform = read_xform(memory, args[1]);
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
                        1
                    }
                    _ => 0,
                }
            }
        }
        "GetWorldTransform" => match attrs(ctx, hdc) {
            Some(a) => u32::from(write_xform(memory, args[1], &a.world)),
            None => 0,
        },
        "CombineTransform" => match (read_xform(memory, args[1]), read_xform(memory, args[2])) {
            (Some(a), Some(b)) => u32::from(write_xform(memory, args[0], &combine(&a, &b))),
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
pub fn intercept<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> Option<ApiOutcome> {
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
    let dev = |p: (i32, i32)| {
        let (x, y) = device_point(&attrs, p.0, p.1);
        (x as f32, y as f32)
    };
    let read_logical = |memory: &mut M, va: u32, n: u32| -> Vec<(i32, i32)> {
        let bytes = memory.read_bytes(va, n.min(1 << 16) as usize * 8).unwrap_or_default();
        bytes.chunks_exact(8).map(|c| (i32::from_le_bytes([c[0], c[1], c[2], c[3]]), i32::from_le_bytes([c[4], c[5], c[6], c[7]]))).collect()
    };
    let read_counts = |memory: &mut M, va: u32, n: u32| -> Vec<u32> {
        memory.read_bytes(va, n.min(1 << 14) as usize * 4).unwrap_or_default().chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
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
            let (options, text_va, length, dx_va) = if name.starts_with("TextOut") { (0, args[3], args[4], 0) } else { (args[3], args[5], args[6], args[7]) };
            let length = length.min(8192);
            let units: Vec<u16> = if wide {
                memory.read_bytes(text_va, length as usize * 2).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
            } else {
                crate::win32::unicode::ansi_to_wide(&memory.read_bytes(text_va, length as usize).unwrap_or_default())
            };
            let pdy = options & crate::win32::ttfont::ETO_PDY != 0;
            let dx: Option<Vec<i32>> = (dx_va != 0).then(|| {
                let n = length as usize * if pdy { 2 } else { 1 };
                memory.read_bytes(dx_va, n * 4).unwrap_or_default().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
            });
            let run = crate::win32::ttfont::run_contours(ctx, hdc, &attrs, a(1), a(2), &units, options & crate::win32::ttfont::ETO_GLYPH_INDEX != 0, dx.as_deref(), pdy);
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
            angle_arc = Some((sweep, gdi::angle_arc_points((a(1), a(2)), args[3], start, sweep)));
        }
        _ => {}
    }
    let mut added = Path::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        let path = shared.gdipath.paths.get_mut(&hdc)?;
        std::mem::swap(path, &mut added);
    }
    let path = &mut added;
    match name {
        "MoveToEx" => {
            if args[3] != 0 {
                let _ = memory.write_u32(args[3], attrs.pos.0 as u32);
                let _ = memory.write_u32(args[3] + 4, attrs.pos.1 as u32);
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
            let counts = if one { vec![args[2]] } else { read_counts(memory, args[2], args[3]) };
            ok = !counts.is_empty() && counts.iter().all(|&n| n >= 2);
            if ok {
                let all = read_logical(memory, args[1], counts.iter().fold(0u32, |s, &n| s.saturating_add(n)));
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
                let p: Vec<(f32, f32)> = read_logical(memory, args[1], n).into_iter().map(dev).collect();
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
                let logical = read_logical(memory, args[1], n);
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
            let logical = read_logical(memory, args[1], args[3]);
            let kinds = memory.read_bytes(args[2], logical.len()).unwrap_or_default();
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
        "Rectangle" => add_rectangle(path, &attrs, a(1), a(2), a(3), a(4)),
        "Ellipse" => add_ellipse(path, &attrs, a(1), a(2), a(3), a(4)),
        "RoundRect" => add_round_rect(path, &attrs, a(1), a(2), a(3), a(4), a(5), a(6)),
        "Arc" | "ArcTo" | "Chord" | "Pie" => {
            let kind = match name {
                "Arc" => ArcEnd::Arc,
                "ArcTo" => ArcEnd::To,
                "Chord" => ArcEnd::Chord,
                _ => ArcEnd::Pie,
            };
            let rect = [a(1), a(2), a(3), a(4)];
            add_arc(path, &attrs, rect, (a(5), a(6)), (a(7), a(8)), attrs.arc_direction == 2, kind, true);
            if kind == ArcEnd::To {
                new_pos = gdi::arc_end(rect[0], rect[1], rect[2], rect[3], (a(7), a(8)));
            }
        }
        "AngleArc" => {
            // An ArcTo of the circle, counterclockwise for a sweep that is
            // not negative (Wine's pathdrv_AngleArc).
            let (sweep, (from, to)) = angle_arc.expect("worked out above");
            let (x, y, r) = (a(1), a(2), args[3] as i32);
            let rect = [x.wrapping_sub(r), y.wrapping_sub(r), x.wrapping_add(r), y.wrapping_add(r)];
            add_arc(path, &attrs, rect, from, to, sweep < 0.0, ArcEnd::To, false);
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

    #[test]
    fn widen_path_outlines_a_corner_with_its_mitre_and_flat_ends() {
        // Width 4: 2 each side.
        let path = widened(gdipen::PS_ENDCAP_FLAT | gdipen::PS_JOIN_MITER, 4, &[(10, 10), (20, 10), (20, 20)]);
        // One side: the start's (10,12) (10,8), the outer corner's mitre
        // 2/cos(45°) out at -45° (22,8), the end's (22,20) (18,20); then
        // the inner side back: the second line's offset (18,10), the
        // first's (20,12). Wine's PATH_WidenPath gives the same points.
        let (m, l) = (PT_MOVETO, PT_LINETO);
        assert_eq!(path, [(10, 12, m), (10, 8, l), (22, 8, l), (22, 20, l), (18, 20, l), (18, 10, l), (20, 12, l)]);
    }

    #[test]
    fn widen_path_puts_a_square_cap_behind_the_end() {
        let path = widened(gdipen::PS_ENDCAP_SQUARE, 4, &[(10, 10), (20, 10)]);
        let (m, l) = (PT_MOVETO, PT_LINETO);
        // Half the width (2) past each end: 2√2 at 135° and -135° from
        // the line's direction.
        assert_eq!(path, [(8, 12, m), (8, 8, l), (22, 8, l), (22, 12, l)]);
        // A round cap is four quarter-turn Béziers each end, their points
        // kept as lines: 13 for the first (with its start), 12 for the
        // second; it starts a half width out on the left.
        let path = widened(0, 4, &[(10, 10), (20, 10)]);
        assert_eq!(path.len(), 25);
        assert_eq!(path[0], (10, 12, m));
        assert!(path[1..].iter().all(|p| p.2 == l));
        assert!(path.iter().all(|p| (8..=22).contains(&p.0) && (8..=12).contains(&p.1)), "{path:?}");
    }

    // #325: WidenPath's points, worked out by hand from Wine's
    // PATH_WidenPath. Wine's own test only asks for more than six points;
    // none of these has been checked on Windows yet.

    #[test]
    fn widen_path_has_more_points_than_its_polyline_for_any_width() {
        // Wine's test_widenpath: a six-point polyline with a 10-pixel and
        // a 1-pixel CreatePen pen.
        let polyline = [(100, 0), (200, 0), (300, 100), (300, 200), (200, 300), (100, 300)];
        assert!(widened(0, 10, &polyline).len() > 6);
        assert!(widened(0, 1, &polyline).len() > 6);
    }

    #[test]
    fn widen_path_bevels_and_rounds_a_corner() {
        let l = [(10, 10), (20, 10), (20, 20)];
        let (m, t) = (PT_MOVETO, PT_LINETO);
        // The outer corner: the first line's offset (20,8), then the
        // second's (22,10); a round join puts 2 out along the bisector,
        // (21.4,8.6) rounded, between them.
        let bevel = widened(gdipen::PS_ENDCAP_FLAT | gdipen::PS_JOIN_BEVEL, 4, &l);
        assert_eq!(bevel, [(10, 12, m), (10, 8, t), (20, 8, t), (22, 10, t), (22, 20, t), (18, 20, t), (18, 10, t), (20, 12, t)]);
        let round = widened(gdipen::PS_ENDCAP_FLAT | gdipen::PS_JOIN_ROUND, 4, &l);
        assert_eq!(round, [(10, 12, m), (10, 8, t), (20, 8, t), (21, 9, t), (22, 10, t), (22, 20, t), (18, 20, t), (18, 10, t), (20, 12, t)]);
        // A mitre longer than the DC's limit (10) is a bevel: the corner
        // of a 170-degree turn.
        let sharp = widened(gdipen::PS_ENDCAP_FLAT | gdipen::PS_JOIN_MITER, 4, &[(10, 10), (100, 10), (10, 18)]);
        let bevelled = widened(gdipen::PS_ENDCAP_FLAT | gdipen::PS_JOIN_BEVEL, 4, &[(10, 10), (100, 10), (10, 18)]);
        assert_eq!(sharp, bevelled);
    }

    #[test]
    fn widen_path_makes_a_closed_figure_two_outlines() {
        // A closed square, 4 wide with mitred corners: the outer outline is
        // the square 2 bigger each way, its corners the mitres; the inner
        // one each corner's two offsets, 2 inside. Each starts with a move
        // and neither is closed (Wine's PATH_WidenPath).
        let square = [(10, 10), (20, 10), (20, 20), (10, 20)];
        let path = widened_by("Polygon", gdipen::PS_ENDCAP_FLAT | gdipen::PS_JOIN_MITER, 4, &square, 1);
        let moves: Vec<usize> = path.iter().enumerate().filter(|p| p.1 .2 == PT_MOVETO).map(|p| p.0).collect();
        assert_eq!(moves, [0, 4]);
        assert!(path.iter().all(|p| p.2 & PT_CLOSEFIGURE == 0));
        let mut outer: Vec<(i32, i32)> = path[..4].iter().map(|p| (p.0, p.1)).collect();
        outer.sort();
        assert_eq!(outer, [(8, 8), (8, 22), (22, 8), (22, 22)]);
        let inner: Vec<(i32, i32)> = path[4..].iter().map(|p| (p.0, p.1)).collect();
        assert_eq!(inner.len(), 8);
        assert!(inner.iter().all(|&(x, y)| (10..=20).contains(&x) && (10..=20).contains(&y) && (x == 12 || x == 18 || y == 12 || y == 18)), "{inner:?}");
    }

    #[test]
    fn widen_path_ignores_dashes_and_keeps_the_pens_logical_width() {
        let l = [(10, 10), (20, 10), (20, 20)];
        let style = gdipen::PS_ENDCAP_FLAT | gdipen::PS_JOIN_MITER;
        // A dashed pen widens to the solid one's outline.
        assert_eq!(widened(style | 1, 4, &l), widened(style, 4, &l));
        // Two device pixels a unit: the points are doubled but the width
        // stays 4 pixels (Wine uses the pen's width as it was made).
        let scaled = widened_by("Polyline", style, 4, &l, 2);
        let (m, t) = (PT_MOVETO, PT_LINETO);
        assert_eq!(scaled, [(20, 22, m), (20, 18, t), (42, 18, t), (42, 40, t), (38, 40, t), (38, 20, t), (40, 22, t)]);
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
        let n = gdi(&ctx, &mut memory, "GetPath", &[hdc, 0, 0, 0]);
        assert_eq!(n, 10);
        gdi(&ctx, &mut memory, "GetPath", &[hdc, 0x2000, 0x3000, n]);
        let points: Vec<(i32, i32)> = (0..n).map(|i| (memory.read_u32(0x2000 + i * 8).unwrap() as i32, memory.read_u32(0x2004 + i * 8).unwrap() as i32)).collect();
        assert_eq!(points, vec![(0, 0), (2, 13), (6, 23), (13, 28), (20, 30), (27, 28), (31, 26), (34, 23), (38, 13), (40, 0)]);
        let kinds = memory.read_bytes(0x3000, n as usize).unwrap();
        assert_eq!(kinds[0], PT_MOVETO);
        assert!(kinds[1..].iter().all(|&k| k == PT_LINETO));
    }
}

#[cfg(test)]
mod windows_paths;
