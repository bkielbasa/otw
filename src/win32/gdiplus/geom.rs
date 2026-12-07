//! GDI+'s geometry: matrices, paths as GDI+ keeps them (points and point
//! types: lines and cubic Béziers, figures closed or open), the shapes the
//! flat API adds to them (arcs and ellipses as Béziers the way GDI+ makes
//! them, cardinal splines, pies, rectangles), flattening into polygons,
//! and widening a path by a pen (widths, joins, caps, dashes) into the
//! polygons that fill as its stroke.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub type Pt = (f32, f32);

/// PathPointType.
pub const START: u8 = 0;
pub const LINE: u8 = 1;
pub const BEZIER: u8 = 3;
pub const TYPE_MASK: u8 = 7;
pub const DASH_MODE: u8 = 0x10;
pub const MARKER: u8 = 0x20;
pub const CLOSE: u8 = 0x80;

/// A GDI+ matrix: x' = x·m11 + y·m21 + dx, y' = x·m12 + y·m22 + dy, as
/// [m11, m12, m21, m22, dx, dy].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f32; 6]);

pub const IDENTITY: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

impl Default for Matrix {
    fn default() -> Self {
        IDENTITY
    }
}

impl Matrix {
    pub fn translate(dx: f32, dy: f32) -> Matrix {
        Matrix([1.0, 0.0, 0.0, 1.0, dx, dy])
    }

    pub fn scale(sx: f32, sy: f32) -> Matrix {
        Matrix([sx, 0.0, 0.0, sy, 0.0, 0.0])
    }

    /// Clockwise by `degrees` (y down), as GDI+ rotates.
    pub fn rotate(degrees: f32) -> Matrix {
        let (sin, cos) = degrees.to_radians().sin_cos();
        Matrix([cos, sin, -sin, cos, 0.0, 0.0])
    }

    pub fn shear(sx: f32, sy: f32) -> Matrix {
        Matrix([1.0, sy, sx, 1.0, 0.0, 0.0])
    }

    /// `self` applied first, then `next`.
    pub fn then(&self, next: &Matrix) -> Matrix {
        let [a, b, c, d, e, f] = self.0;
        let [p, q, r, s, t, u] = next.0;
        Matrix([a * p + b * r, a * q + b * s, c * p + d * r, c * q + d * s, e * p + f * r + t, e * q + f * s + u])
    }

    /// GDI+'s MatrixOrder: Prepend (0) puts `op` before this matrix,
    /// Append (1) after it.
    pub fn combine(&self, op: &Matrix, append: bool) -> Matrix {
        if append {
            self.then(op)
        } else {
            op.then(self)
        }
    }

    pub fn apply(&self, (x, y): Pt) -> Pt {
        let [a, b, c, d, e, f] = self.0;
        (x * a + y * c + e, x * b + y * d + f)
    }

    pub fn apply_vector(&self, (x, y): Pt) -> Pt {
        let [a, b, c, d, _, _] = self.0;
        (x * a + y * c, x * b + y * d)
    }

    pub fn determinant(&self) -> f32 {
        self.0[0] * self.0[3] - self.0[1] * self.0[2]
    }

    pub fn invert(&self) -> Option<Matrix> {
        let det = self.determinant();
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let [a, b, c, d, e, f] = self.0;
        let (ia, ib, ic, id) = (d / det, -b / det, -c / det, a / det);
        Some(Matrix([ia, ib, ic, id, -(e * ia + f * ic), -(e * ib + f * id)]))
    }

    pub fn is_identity(&self) -> bool {
        self.0 == IDENTITY.0
    }

    /// Only scales and translates (rectangles stay rectangles).
    pub fn is_axis_aligned(&self) -> bool {
        self.0[1] == 0.0 && self.0[2] == 0.0
    }

    /// How much lengths grow, on average.
    pub fn scale_factor(&self) -> f32 {
        self.determinant().abs().sqrt()
    }
}

/// A rectangle as GDI+ gives one: x, y, width, height.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> RectF {
        RectF { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn is_empty(&self) -> bool {
        !(self.w > 0.0 && self.h > 0.0)
    }

    pub fn corners(&self) -> [Pt; 4] {
        [(self.x, self.y), (self.right(), self.y), (self.right(), self.bottom()), (self.x, self.bottom())]
    }

    /// The bounds of points (empty for none).
    pub fn bounding(points: impl IntoIterator<Item = Pt>) -> RectF {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (x, y) in points {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        if x0 > x1 {
            RectF::default()
        } else {
            RectF::new(x0, y0, x1 - x0, y1 - y0)
        }
    }

    pub fn intersect(&self, other: &RectF) -> RectF {
        let (x0, y0) = (self.x.max(other.x), self.y.max(other.y));
        let (x1, y1) = (self.right().min(other.right()), self.bottom().min(other.bottom()));
        if x1 <= x0 || y1 <= y0 {
            RectF::default()
        } else {
            RectF::new(x0, y0, x1 - x0, y1 - y0)
        }
    }

    pub fn union(&self, other: &RectF) -> RectF {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        RectF::bounding(self.corners().into_iter().chain(other.corners()))
    }
}

/// A path: GDI+'s points and their types, and its fill mode.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub points: Vec<Pt>,
    pub types: Vec<u8>,
    pub winding: bool,
    /// The next point starts a figure (StartFigure, a closed figure).
    pub new_figure: bool,
}

/// The arc's angle on the ellipse for `angle` measured on the screen (as
/// GDI+ takes arc angles): the parameter of the point in that direction.
fn unstretch_angle(angle: f32, rx: f32, ry: f32) -> f32 {
    let radians = angle.to_radians();
    if radians.cos().abs() < 0.00001 || radians.sin().abs() < 0.00001 {
        return radians;
    }
    let tau = core::f32::consts::TAU;
    let mut stretched = (radians.sin() / ry.abs()).atan2(radians.cos() / rx.abs());
    let turns = (radians / tau).round() - (stretched / tau).round();
    stretched += turns * tau;
    stretched
}

/// The Bézier points (start point first) of an arc of the ellipse in
/// `rect` from `start` sweeping `sweep` degrees (clockwise on the screen),
/// in quarter turns at most.
pub fn arc_beziers(rect: RectF, start: f32, sweep: f32) -> Vec<Pt> {
    let (rx, ry) = (rect.w / 2.0, rect.h / 2.0);
    let (cx, cy) = (rect.x + rx, rect.y + ry);
    let sweep = sweep.clamp(-360.0, 360.0);
    let end_angle = start + sweep;
    let a0 = unstretch_angle(start, rx, ry);
    let mut a1 = unstretch_angle(end_angle, rx, ry);
    // A whole turn stays one.
    if sweep.abs() >= 360.0 {
        a1 = a0 + sweep.signum() * core::f32::consts::TAU;
    }
    let total = a1 - a0;
    let segments = ((total.abs() / core::f32::consts::FRAC_PI_2) - 0.001).ceil().max(1.0) as usize;
    let step = total / segments as f32;
    let at = |t: f32| (cx + rx * t.cos(), cy + ry * t.sin());
    let mut points = vec![at(a0)];
    for i in 0..segments {
        let (t0, t1) = (a0 + step * i as f32, a0 + step * (i + 1) as f32);
        let k = 4.0 / 3.0 * ((t1 - t0) / 4.0).tan();
        let (p0, p3) = (at(t0), at(t1));
        let d0 = (-rx * t0.sin(), ry * t0.cos());
        let d1 = (-rx * t1.sin(), ry * t1.cos());
        points.push((p0.0 + k * d0.0, p0.1 + k * d0.1));
        points.push((p3.0 - k * d1.0, p3.1 - k * d1.1));
        points.push(p3);
    }
    points
}

/// Cardinal spline through `points` as Bézier points (start point first),
/// with GDI+'s tension (0.5 by default).
pub fn curve_beziers(points: &[Pt], tension: f32, closed: bool) -> Vec<Pt> {
    let n = points.len();
    if n < 2 {
        return points.to_vec();
    }
    let t = tension / 3.0;
    let tangent = |i: usize| -> Pt {
        let (prev, next) = if closed {
            (points[(i + n - 1) % n], points[(i + 1) % n])
        } else {
            (points[i.saturating_sub(1)], points[(i + 1).min(n - 1)])
        };
        ((next.0 - prev.0) * t, (next.1 - prev.1) * t)
    };
    let mut out = vec![points[0]];
    let segments = if closed { n } else { n - 1 };
    for i in 0..segments {
        let (a, b) = (points[i], points[(i + 1) % n]);
        let (ta, tb) = (tangent(i), tangent((i + 1) % n));
        // The open curve's ends use the end points' own tangent, halved.
        let (ta, tb) = if closed {
            (ta, tb)
        } else {
            (if i == 0 { ((b.0 - a.0) * t, (b.1 - a.1) * t) } else { ta }, if i + 1 == n - 1 { ((b.0 - a.0) * t, (b.1 - a.1) * t) } else { tb })
        };
        out.push((a.0 + ta.0, a.1 + ta.1));
        out.push((b.0 - tb.0, b.1 - tb.1));
        out.push(b);
    }
    out
}

impl Path {
    pub fn new(winding: bool) -> Path {
        Path { winding, new_figure: true, ..Path::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn start_figure(&mut self) {
        self.new_figure = true;
    }

    pub fn close_figure(&mut self) {
        if let Some(last) = self.types.last_mut() {
            *last |= CLOSE;
        }
        self.new_figure = true;
    }

    pub fn close_all(&mut self) {
        for i in 0..self.types.len() {
            if i + 1 == self.types.len() || self.types[i + 1] & TYPE_MASK == START {
                self.types[i] |= CLOSE;
            }
        }
        self.new_figure = true;
    }

    /// The first point of a run: a figure's start, or a line on from the
    /// open figure's last point.
    fn begin(&mut self, point: Pt) {
        if self.new_figure || self.points.is_empty() {
            self.points.push(point);
            self.types.push(START);
            self.new_figure = false;
        } else if self.points.last() != Some(&point) {
            self.points.push(point);
            self.types.push(LINE);
        }
    }

    pub fn add_lines(&mut self, points: &[Pt]) {
        let Some((&first, rest)) = points.split_first() else { return };
        self.begin(first);
        for &p in rest {
            self.points.push(p);
            self.types.push(LINE);
        }
    }

    /// Béziers: a start point and three points each.
    pub fn add_beziers(&mut self, points: &[Pt]) {
        if points.len() < 4 {
            return;
        }
        self.begin(points[0]);
        for &p in &points[1..1 + (points.len() - 1) / 3 * 3] {
            self.points.push(p);
            self.types.push(BEZIER);
        }
    }

    pub fn add_arc(&mut self, rect: RectF, start: f32, sweep: f32) {
        self.add_beziers(&arc_beziers(rect, start, sweep));
    }

    pub fn add_polygon(&mut self, points: &[Pt]) {
        if points.len() < 2 {
            return;
        }
        self.new_figure = true;
        self.add_lines(points);
        self.close_figure();
    }

    pub fn add_rectangle(&mut self, rect: RectF) {
        if rect.w == 0.0 || rect.h == 0.0 {
            return;
        }
        self.add_polygon(&rect.corners());
    }

    pub fn add_ellipse(&mut self, rect: RectF) {
        self.new_figure = true;
        self.add_beziers(&arc_beziers(rect, 0.0, 360.0));
        self.close_figure();
    }

    pub fn add_pie(&mut self, rect: RectF, start: f32, sweep: f32) {
        self.new_figure = true;
        let center = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
        self.begin(center);
        let arc = arc_beziers(rect, start, sweep);
        self.points.push(arc[0]);
        self.types.push(LINE);
        for &p in &arc[1..] {
            self.points.push(p);
            self.types.push(BEZIER);
        }
        self.close_figure();
    }

    pub fn add_curve(&mut self, points: &[Pt], tension: f32) {
        if points.len() < 2 {
            return;
        }
        self.add_beziers(&curve_beziers(points, tension, false));
    }

    pub fn add_closed_curve(&mut self, points: &[Pt], tension: f32) {
        if points.len() < 2 {
            return;
        }
        self.new_figure = true;
        self.add_beziers(&curve_beziers(points, tension, true));
        self.close_figure();
    }

    /// Another path's figures; with `connect`, its first figure goes on
    /// from this one's open figure.
    pub fn add_path(&mut self, other: &Path, connect: bool) {
        if other.is_empty() {
            return;
        }
        let join = connect && !self.new_figure && !self.points.is_empty();
        for (i, (&p, &t)) in other.points.iter().zip(&other.types).enumerate() {
            let t = if i == 0 && join { LINE | (t & !TYPE_MASK) } else { t };
            self.points.push(p);
            self.types.push(t);
        }
        self.new_figure = other.new_figure || other.types.last().is_some_and(|t| t & CLOSE != 0);
    }

    pub fn transform(&mut self, matrix: &Matrix) {
        for p in &mut self.points {
            *p = matrix.apply(*p);
        }
    }

    pub fn reverse(&mut self) {
        // Figure by figure: the points backwards, the types' kinds kept
        // with the segment they end.
        let figures = self.figures();
        let mut points = Vec::with_capacity(self.points.len());
        let mut types = Vec::with_capacity(self.types.len());
        for (start, end) in figures.into_iter().rev() {
            let closed = self.types[end - 1] & CLOSE != 0;
            for i in (start..end).rev() {
                points.push(self.points[i]);
                let kind = if i == end - 1 { START } else { self.types[i + 1] & TYPE_MASK };
                types.push(kind);
            }
            if closed {
                *types.last_mut().unwrap() |= CLOSE;
            }
        }
        self.points = points;
        self.types = types;
    }

    /// The figures, as [start, end) index ranges.
    pub fn figures(&self) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut start = 0;
        for i in 1..=self.types.len() {
            if i == self.types.len() || self.types[i] & TYPE_MASK == START {
                if i > start {
                    out.push((start, i));
                }
                start = i;
            }
        }
        out
    }

    /// The figures as polygons through `matrix`, Béziers flattened to
    /// within `tolerance` (in the matrix's units), with whether each is
    /// closed.
    pub fn flatten(&self, matrix: &Matrix, tolerance: f32) -> Vec<(Vec<Pt>, bool)> {
        let mut out = Vec::new();
        for (start, end) in self.figures() {
            let mut poly: Vec<Pt> = vec![matrix.apply(self.points[start])];
            let mut i = start + 1;
            while i < end {
                if self.types[i] & TYPE_MASK == BEZIER && i + 2 < end {
                    let p0 = *poly.last().unwrap();
                    let (p1, p2, p3) = (matrix.apply(self.points[i]), matrix.apply(self.points[i + 1]), matrix.apply(self.points[i + 2]));
                    flatten_cubic(p0, p1, p2, p3, tolerance, &mut poly);
                    i += 3;
                } else {
                    poly.push(matrix.apply(self.points[i]));
                    i += 1;
                }
            }
            let closed = self.types[end - 1] & CLOSE != 0;
            out.push((poly, closed));
        }
        out
    }

    /// The figures as polygons (Béziers flattened to within `tolerance`),
    /// each point with where it lies among the path's own points: an
    /// index, fractional between them (a path gradient's surround colours
    /// go by it).
    pub fn flatten_tagged(&self, tolerance: f32) -> Vec<Vec<(Pt, f32)>> {
        let mut out = Vec::new();
        for (start, end) in self.figures() {
            let mut poly = vec![(self.points[start], start as f32)];
            let mut i = start + 1;
            while i < end {
                if self.types[i] & TYPE_MASK == BEZIER && i + 2 < end {
                    let mut curve = vec![poly.last().unwrap().0];
                    flatten_cubic(curve[0], self.points[i], self.points[i + 1], self.points[i + 2], tolerance, &mut curve);
                    let n = (curve.len() - 1).max(1) as f32;
                    poly.extend(curve.into_iter().enumerate().skip(1).map(|(k, p)| (p, (i - 1) as f32 + 3.0 * k as f32 / n)));
                    i += 3;
                } else {
                    poly.push((self.points[i], i as f32));
                    i += 1;
                }
            }
            out.push(poly);
        }
        out
    }

    /// The path with its Béziers made lines (FlattenPath).
    pub fn flattened(&self, matrix: &Matrix, tolerance: f32) -> Path {
        let mut path = Path::new(self.winding);
        for (poly, closed) in self.flatten(matrix, tolerance) {
            path.new_figure = true;
            path.add_lines(&poly);
            if closed {
                path.close_figure();
            }
        }
        path
    }

    /// The bounds of the points through `matrix` (control points too, as
    /// GDI+'s bounds without a pen are the flattened path's).
    pub fn bounds(&self, matrix: &Matrix) -> RectF {
        RectF::bounding(self.flatten(matrix, 0.25).into_iter().flat_map(|(p, _)| p))
    }
}

/// Append the cubic Bézier p0..p3 (p0 already in `out`) as lines.
pub fn flatten_cubic(p0: Pt, p1: Pt, p2: Pt, p3: Pt, tolerance: f32, out: &mut Vec<Pt>) {
    let dd = |a: Pt, b: Pt, c: Pt| ((a.0 - 2.0 * b.0 + c.0).powi(2) + (a.1 - 2.0 * b.1 + c.1).powi(2)).sqrt();
    let d = dd(p0, p1, p2).max(dd(p1, p2, p3));
    let n = ((6.0 * d / (8.0 * tolerance.max(0.01))).sqrt().ceil() as usize).clamp(1, 500);
    for i in 1..=n {
        let t = i as f32 / n as f32;
        let u = 1.0 - t;
        let (a, b, c, e) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        out.push((a * p0.0 + b * p1.0 + c * p2.0 + e * p3.0, a * p0.1 + b * p1.1 + c * p2.1 + e * p3.1));
    }
}

/// Is `point` inside polygons under the fill rule?
pub fn polygons_contain(polys: &[Vec<Pt>], winding: bool, (x, y): Pt) -> bool {
    let mut count = 0i32;
    for poly in polys {
        let n = poly.len();
        for i in 0..n {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            if (a.1 <= y) != (b.1 <= y) {
                let cx = a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0);
                if cx > x {
                    count += if b.1 > a.1 { 1 } else { -1 };
                }
            }
        }
    }
    if winding {
        count != 0
    } else {
        count % 2 != 0
    }
}

// ── Pens ─────────────────────────────────────────────────────────────────

/// LineCap.
pub const CAP_FLAT: u32 = 0;
pub const CAP_SQUARE: u32 = 1;
pub const CAP_ROUND: u32 = 2;
pub const CAP_TRIANGLE: u32 = 3;
pub const CAP_NO_ANCHOR: u32 = 0x10;
pub const CAP_SQUARE_ANCHOR: u32 = 0x11;
pub const CAP_ROUND_ANCHOR: u32 = 0x12;
pub const CAP_DIAMOND_ANCHOR: u32 = 0x13;
pub const CAP_ARROW_ANCHOR: u32 = 0x14;
pub const CAP_CUSTOM: u32 = 0xFF;

/// LineJoin.
pub const JOIN_MITER: u32 = 0;
pub const JOIN_BEVEL: u32 = 1;
pub const JOIN_ROUND: u32 = 2;
pub const JOIN_MITER_CLIPPED: u32 = 3;

/// DashStyle.
pub const DASH_SOLID: u32 = 0;
pub const DASH_DASH: u32 = 1;
pub const DASH_DOT: u32 = 2;
pub const DASH_DASH_DOT: u32 = 3;
pub const DASH_DASH_DOT_DOT: u32 = 4;
pub const DASH_CUSTOM: u32 = 5;

/// PenAlignment.
pub const ALIGN_CENTER: u32 = 0;
pub const ALIGN_INSET: u32 = 1;

/// CustomLineCapType.
pub const CUSTOM_CAP_DEFAULT: u32 = 0;
pub const CUSTOM_CAP_ARROW: u32 = 1;

/// An AdjustableArrowCap's settings, in pen widths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arrow {
    pub height: f32,
    pub width: f32,
    pub middle_inset: f32,
    pub filled: bool,
}

/// A CustomLineCap: a shape in pen widths, its y axis pointing out of the
/// line's end and its origin on it, filled or stroked; the line ends
/// `base_inset` pen widths short of it.
#[derive(Clone, Debug, PartialEq)]
pub struct CustomCap {
    pub fill: Option<Path>,
    pub stroke: Option<Path>,
    pub base_cap: u32,
    pub base_inset: f32,
    pub width_scale: f32,
    pub stroke_start: u32,
    pub stroke_end: u32,
    pub stroke_join: u32,
    pub arrow: Option<Arrow>,
}

impl CustomCap {
    pub fn new(fill: Option<Path>, stroke: Option<Path>, base_cap: u32, base_inset: f32) -> CustomCap {
        CustomCap { fill, stroke, base_cap, base_inset, width_scale: 1.0, stroke_start: CAP_FLAT, stroke_end: CAP_FLAT, stroke_join: JOIN_MITER, arrow: None }
    }

    /// An AdjustableArrowCap `height` long and `width` across (pen widths).
    pub fn arrow(height: f32, width: f32, filled: bool) -> CustomCap {
        let mut cap = CustomCap::new(None, None, CAP_TRIANGLE, 0.0);
        cap.arrow = Some(Arrow { height, width, middle_inset: 0.0, filled });
        cap.update_arrow();
        cap
    }

    /// An arrow's shape and base inset from its settings, as GDI+ makes
    /// them: the tip on the line's end, the base inset height / width.
    pub fn update_arrow(&mut self) {
        let Some(a) = self.arrow else { return };
        let (h, w) = (a.height, a.width);
        let mut path = Path::new(false);
        if a.filled {
            path.add_polygon(&[(-w / 2.0, -h), (0.0, 0.0), (w / 2.0, -h), (0.0, -h + a.middle_inset)]);
            self.fill = Some(path);
            self.stroke = None;
        } else {
            path.add_lines(&[(-w / 2.0, -h), (0.0, 0.0), (w / 2.0, -h)]);
            self.stroke = Some(path);
            self.fill = None;
        }
        self.base_inset = if w == 0.0 { 0.0 } else { h / w };
    }

    /// CustomLineCapType.
    pub fn kind(&self) -> u32 {
        if self.arrow.is_some() {
            CUSTOM_CAP_ARROW
        } else {
            CUSTOM_CAP_DEFAULT
        }
    }
}

/// What widening needs of a pen.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub start_cap: u32,
    pub end_cap: u32,
    pub dash_cap: u32,
    pub join: u32,
    pub miter_limit: f32,
    pub dash_style: u32,
    /// Dash and gap lengths, in pen widths.
    pub dashes: Vec<f32>,
    pub dash_offset: f32,
    /// PenAlignment: centred on the path, or inside closed figures.
    pub alignment: u32,
    /// Compound lines: pairs of positions across the pen (0 to 1), each
    /// pair a band drawn.
    pub compound: Vec<f32>,
    /// The custom caps of CAP_CUSTOM ends.
    pub custom_start: Option<CustomCap>,
    pub custom_end: Option<CustomCap>,
}

impl Default for Stroke {
    fn default() -> Self {
        Stroke {
            width: 1.0,
            start_cap: CAP_FLAT,
            end_cap: CAP_FLAT,
            dash_cap: CAP_FLAT,
            join: JOIN_MITER,
            miter_limit: 10.0,
            dash_style: DASH_SOLID,
            dashes: Vec::new(),
            dash_offset: 0.0,
            alignment: ALIGN_CENTER,
            compound: Vec::new(),
            custom_start: None,
            custom_end: None,
        }
    }
}

/// The dash pattern of a style, in pen widths.
pub fn dash_pattern(style: u32) -> &'static [f32] {
    match style {
        DASH_DASH => &[3.0, 1.0],
        DASH_DOT => &[1.0, 1.0],
        DASH_DASH_DOT => &[3.0, 1.0, 1.0, 1.0],
        DASH_DASH_DOT_DOT => &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        _ => &[],
    }
}

fn sub(a: Pt, b: Pt) -> Pt {
    (a.0 - b.0, a.1 - b.1)
}

fn len(v: Pt) -> f32 {
    (v.0 * v.0 + v.1 * v.1).sqrt()
}

fn unit(v: Pt) -> Pt {
    let l = len(v);
    if l == 0.0 {
        (0.0, 0.0)
    } else {
        (v.0 / l, v.1 / l)
    }
}

/// p + v·k.
fn along(p: Pt, v: Pt, k: f32) -> Pt {
    (p.0 + v.0 * k, p.1 + v.1 * k)
}

/// The normal offsets across a pen are measured along: down for a line
/// going right (y down).
fn normal(d: Pt) -> Pt {
    (-d.1, d.0)
}

/// The signed area (positive: clockwise on a y-down screen).
pub fn area(poly: &[Pt]) -> f32 {
    let n = poly.len();
    (0..n).map(|i| poly[i].0 * poly[(i + 1) % n].1 - poly[(i + 1) % n].0 * poly[i].1).sum::<f32>() / 2.0
}

/// Make every polygon turn the same way, so they fill as one under the
/// nonzero rule.
fn oriented(mut poly: Vec<Pt>) -> Vec<Pt> {
    if area(&poly) < 0.0 {
        poly.reverse();
    }
    poly
}

/// A circle as a polygon.
pub fn circle(c: Pt, r: f32) -> Vec<Pt> {
    let n = ((r * 2.0).ceil() as usize).clamp(8, 128);
    (0..n)
        .map(|i| {
            let (s, co) = (i as f32 / n as f32 * core::f32::consts::TAU).sin_cos();
            (c.0 + r * co, c.1 + r * s)
        })
        .collect()
}

/// Split a polyline into its dashes.
fn dashed(points: &[Pt], closed: bool, pattern: &[f32], offset: f32) -> Vec<Vec<Pt>> {
    let total: f32 = pattern.iter().sum();
    if pattern.is_empty() || total <= 0.0 {
        return vec![points.to_vec()];
    }
    let mut pts = points.to_vec();
    if closed && pts.len() > 1 {
        pts.push(pts[0]);
    }
    // Where in the pattern the line starts.
    let mut index = 0;
    let mut left = pattern[0];
    let mut skip = offset.rem_euclid(total);
    while skip > 0.0 {
        if skip >= left {
            skip -= left;
            index = (index + 1) % pattern.len();
            left = pattern[index];
        } else {
            left -= skip;
            skip = 0.0;
        }
    }
    let mut out: Vec<Vec<Pt>> = Vec::new();
    let mut current: Vec<Pt> = if index % 2 == 0 { vec![pts[0]] } else { Vec::new() };
    for w in pts.windows(2) {
        let (mut a, b) = (w[0], w[1]);
        let mut seg = len(sub(b, a));
        let dir = unit(sub(b, a));
        while seg > 0.0 {
            if left >= seg {
                left -= seg;
                if index % 2 == 0 {
                    current.push(b);
                }
                seg = 0.0;
            } else {
                a = (a.0 + dir.0 * left, a.1 + dir.1 * left);
                seg -= left;
                if index % 2 == 0 {
                    current.push(a);
                    out.push(core::mem::take(&mut current));
                } else {
                    current = vec![a];
                }
                index = (index + 1) % pattern.len();
                left = pattern[index];
            }
        }
    }
    if index % 2 == 0 && current.len() > 1 {
        out.push(current);
    }
    out
}

/// A polyline with `amount` of its length taken off its start.
fn trim_start(points: &[Pt], mut amount: f32) -> Vec<Pt> {
    if amount <= 0.0 {
        return points.to_vec();
    }
    for i in 0..points.len().saturating_sub(1) {
        let l = len(sub(points[i + 1], points[i]));
        if amount < l {
            let t = amount / l;
            let p = (points[i].0 + (points[i + 1].0 - points[i].0) * t, points[i].1 + (points[i + 1].1 - points[i].1) * t);
            let mut out = vec![p];
            out.extend_from_slice(&points[i + 1..]);
            return out;
        }
        amount -= l;
    }
    Vec::new()
}

/// A line cap's polygon at `end`, the line arriving along `dir` (unit),
/// for a band `half` wide each side of `end`. Anchor and custom caps are
/// shapes of their own (`anchor`); under them the line ends flat.
fn cap(polys: &mut Vec<Vec<Pt>>, kind: u32, end: Pt, dir: Pt, half: f32) {
    let n = (-dir.1 * half, dir.0 * half);
    let fwd = (dir.0 * half, dir.1 * half);
    match kind {
        CAP_SQUARE => polys.push(vec![(end.0 + n.0, end.1 + n.1), (end.0 + n.0 + fwd.0, end.1 + n.1 + fwd.1), (end.0 - n.0 + fwd.0, end.1 - n.1 + fwd.1), (end.0 - n.0, end.1 - n.1)]),
        CAP_ROUND => polys.push(circle(end, half)),
        CAP_TRIANGLE => polys.push(vec![(end.0 + n.0, end.1 + n.1), (end.0 + fwd.0, end.1 + fwd.1), (end.0 - n.0, end.1 - n.1)]),
        _ => {}
    }
}

/// How much shorter the line is drawn under an end's cap: under an arrow
/// anchor a pen width, under a custom cap its base inset.
fn cap_trim(kind: u32, custom: Option<&CustomCap>, width: f32) -> f32 {
    match kind {
        CAP_ARROW_ANCHOR => width,
        CAP_CUSTOM => custom.map_or(0.0, |c| c.base_inset * width),
        _ => 0.0,
    }
}

/// An anchor or custom cap's polygons at `end`, the line arriving along
/// `dir` (unit); `size` is the pen width, at least 2 (GDI+ draws anchors
/// that big even for thin pens). The sizes are Windows' (the shapes
/// GdipWidenPath gives, as Wine's tests recorded them): a square √2
/// widths across, a circle and a diamond of radius one width, and an
/// equilateral arrow two widths across with its tip on the end.
fn anchor(polys: &mut Vec<Vec<Pt>>, kind: u32, custom: Option<&CustomCap>, end: Pt, dir: Pt, size: f32) {
    let n = normal(dir);
    match kind {
        CAP_SQUARE_ANCHOR => {
            let s = size / core::f32::consts::SQRT_2;
            polys.push(vec![along(along(end, dir, s), n, s), along(along(end, dir, s), n, -s), along(along(end, dir, -s), n, -s), along(along(end, dir, -s), n, s)]);
        }
        CAP_ROUND_ANCHOR => polys.push(circle(end, size)),
        CAP_DIAMOND_ANCHOR => polys.push(vec![along(end, dir, size), along(end, n, size), along(end, dir, -size), along(end, n, -size)]),
        CAP_ARROW_ANCHOR => {
            let back = along(end, dir, -size * 3f32.sqrt());
            polys.push(vec![end, along(back, n, size), along(back, n, -size)]);
        }
        CAP_CUSTOM => {
            let Some(c) = custom else { return };
            // The cap's y axis points out of the line, its x axis across;
            // its unit is the pen width times the width scale.
            let w = size * c.width_scale;
            let (sin, cos) = (-dir.0 * w, dir.1 * w);
            let m = Matrix([cos, sin, -sin, cos, end.0, end.1]);
            if let Some(fill) = &c.fill {
                polys.extend(fill.flatten(&m, 0.05).into_iter().map(|(p, _)| p).filter(|p| p.len() > 2));
            }
            if let Some(stroke) = &c.stroke {
                let figures = stroke.flatten(&m, 0.05);
                let pen = Stroke { width: size, start_cap: c.stroke_start, end_cap: c.stroke_end, join: c.stroke_join, ..Stroke::default() };
                polys.extend(widen(&figures, &pen));
            }
        }
        _ => {}
    }
}

/// The outline of a join's outer side at distance 1 from the vertex,
/// from the first segment's normal `n0` to the second's `n1` (unit, both
/// pointing to the outer side).
fn join_outline(stroke: &Stroke, n0: Pt, n1: Pt, steps: usize) -> Vec<Pt> {
    if stroke.join == JOIN_ROUND {
        let angle = (n0.0 * n1.1 - n0.1 * n1.0).atan2(n0.0 * n1.0 + n0.1 * n1.1);
        return (0..=steps)
            .map(|i| {
                let (s, c) = (angle * i as f32 / steps as f32).sin_cos();
                (n0.0 * c - n0.1 * s, n0.0 * s + n0.1 * c)
            })
            .collect();
    }
    if stroke.join == JOIN_MITER || stroke.join == JOIN_MITER_CLIPPED {
        let bis = unit((n0.0 + n1.0, n0.1 + n1.1));
        let cos_half = bis.0 * n0.0 + bis.1 * n0.1;
        if cos_half > 1e-4 {
            // The miter's tip: where the two outer edges meet.
            let miter = 1.0 / cos_half;
            let limit = stroke.miter_limit.max(1.0);
            let tip = along((0.0, 0.0), bis, miter);
            if miter <= limit {
                return vec![n0, tip, n1];
            }
            if stroke.join == JOIN_MITER_CLIPPED {
                // Cut off at the limit.
                let from = n0.0 * bis.0 + n0.1 * bis.1;
                let t = (limit - from) / (miter - from).max(1e-6);
                let ca = (n0.0 + (tip.0 - n0.0) * t, n0.1 + (tip.1 - n0.1) * t);
                let cb = (n1.0 + (tip.0 - n1.0) * t, n1.1 + (tip.1 - n1.1) * t);
                return vec![n0, ca, cb, n1];
            }
        }
    }
    vec![n0, n1]
}

/// A join's polygon at `v` between a segment along `d0` and one along
/// `d1`, for the band between offsets `a` and `b` across the pen: what
/// the band's two quads leave open on the turn's outer side.
fn join(polys: &mut Vec<Vec<Pt>>, stroke: &Stroke, v: Pt, d0: Pt, d1: Pt, a: f32, b: f32) {
    let cross = d0.0 * d1.1 - d0.1 * d1.0;
    if cross.abs() < 1e-6 && d0.0 * d1.0 + d0.1 * d1.1 > 0.0 {
        return;
    }
    // The outer side, as the sign of the offsets on it.
    let side = if cross > 0.0 { -1.0 } else { 1.0 };
    let (r0, r1) = ((a * side).min(b * side).max(0.0), (a * side).max(b * side).max(0.0));
    if r1 <= r0 {
        return;
    }
    let n0 = (normal(d0).0 * side, normal(d0).1 * side);
    let n1 = (normal(d1).0 * side, normal(d1).1 * side);
    let steps = ((r1 * 2.0).ceil() as usize).clamp(4, 64);
    let outline = join_outline(stroke, n0, n1, steps);
    let mut poly: Vec<Pt> = outline.iter().map(|&p| along(v, p, r1)).collect();
    if r0 > 0.0 {
        poly.extend(outline.iter().rev().map(|&p| along(v, p, r0)));
    } else {
        poly.push(v);
    }
    polys.push(poly);
}

/// The bands a pen draws, as offsets across the path: [lo, hi], cut up
/// by the compound array's pairs (0 at `lo`).
fn bands(lo: f32, hi: f32, compound: &[f32]) -> Vec<(f32, f32)> {
    if compound.len() < 2 {
        return vec![(lo, hi)];
    }
    compound.chunks_exact(2).map(|p| (lo + p[0] * (hi - lo), lo + p[1] * (hi - lo))).filter(|b| b.1 > b.0).collect()
}

/// The polygons that fill as the stroke of `figures` (polylines, closed
/// or not), all turning the same way: fill them with the nonzero rule.
pub fn widen(figures: &[(Vec<Pt>, bool)], stroke: &Stroke) -> Vec<Vec<Pt>> {
    let width = stroke.width;
    let half = width / 2.0;
    let mut polys: Vec<Vec<Pt>> = Vec::new();
    if half <= 0.0 {
        return polys;
    }
    let pattern: Vec<f32> = if stroke.dash_style == DASH_CUSTOM {
        stroke.dashes.iter().map(|d| d * width).collect()
    } else {
        dash_pattern(stroke.dash_style).iter().map(|d| d * width).collect()
    };
    let anchor_size = width.max(2.0);
    for (points, closed) in figures {
        // Repeated points say nothing.
        let mut pts: Vec<Pt> = Vec::with_capacity(points.len());
        for &p in points {
            if pts.last().is_none_or(|&q| len(sub(p, q)) > 1e-4) {
                pts.push(p);
            }
        }
        if *closed && pts.len() > 2 && len(sub(pts[0], *pts.last().unwrap())) <= 1e-4 {
            pts.pop();
        }
        if pts.len() < 2 {
            continue;
        }
        // Across the pen: centred on the path, or inside a closed figure
        // (inset).
        let (lo, hi) = if stroke.alignment == ALIGN_INSET && *closed && pts.len() > 2 {
            if area(&pts) >= 0.0 {
                (0.0, width)
            } else {
                (-width, 0.0)
            }
        } else {
            (-half, half)
        };
        let bands = bands(lo, hi, &stroke.compound);
        let (middle, extent) = ((lo + hi) / 2.0, (hi - lo) / 2.0);
        // Anchors and custom caps are shapes at the figure's ends, the
        // line drawn shorter under some of them.
        let mut line = pts.clone();
        if !*closed {
            let n = pts.len();
            anchor(&mut polys, stroke.start_cap, stroke.custom_start.as_ref(), pts[0], unit(sub(pts[0], pts[1])), anchor_size);
            anchor(&mut polys, stroke.end_cap, stroke.custom_end.as_ref(), pts[n - 1], unit(sub(pts[n - 1], pts[n - 2])), anchor_size);
            line = trim_start(&line, cap_trim(stroke.start_cap, stroke.custom_start.as_ref(), width));
            line.reverse();
            line = trim_start(&line, cap_trim(stroke.end_cap, stroke.custom_end.as_ref(), width));
            line.reverse();
            if line.len() < 2 {
                continue;
            }
        }
        let pieces = if pattern.is_empty() { vec![line] } else { dashed(&line, *closed, &pattern, stroke.dash_offset * width) };
        let solid_closed = *closed && pattern.is_empty();
        let count = pieces.len();
        for (index, piece) in pieces.into_iter().enumerate() {
            if piece.len() < 2 {
                continue;
            }
            let n = piece.len();
            for &(a, b) in &bands {
                let closing = if solid_closed { Some((piece[n - 1], piece[0])) } else { None };
                for (p, q) in piece.windows(2).map(|w| (w[0], w[1])).chain(closing) {
                    let nv = normal(unit(sub(q, p)));
                    polys.push(vec![along(p, nv, a), along(q, nv, a), along(q, nv, b), along(p, nv, b)]);
                }
                for i in 1..n - 1 {
                    join(&mut polys, stroke, piece[i], unit(sub(piece[i], piece[i - 1])), unit(sub(piece[i + 1], piece[i])), a, b);
                }
                if solid_closed {
                    join(&mut polys, stroke, piece[n - 1], unit(sub(piece[n - 1], piece[n - 2])), unit(sub(piece[0], piece[n - 1])), a, b);
                    join(&mut polys, stroke, piece[0], unit(sub(piece[0], piece[n - 1])), unit(sub(piece[1], piece[0])), a, b);
                }
            }
            if !solid_closed {
                // Dashes inside the line end in the dash cap; the line's
                // own ends in its start and end caps, on the middle of the
                // pen's band.
                let first_cap = if index == 0 && !*closed { stroke.start_cap } else { stroke.dash_cap };
                let last_cap = if index + 1 == count && !*closed { stroke.end_cap } else { stroke.dash_cap };
                let (d0, d1) = (unit(sub(piece[0], piece[1])), unit(sub(piece[n - 1], piece[n - 2])));
                cap(&mut polys, first_cap, along(piece[0], normal(d0), -middle), d0, extent);
                cap(&mut polys, last_cap, along(piece[n - 1], normal(d1), middle), d1, extent);
            }
        }
    }
    polys.into_iter().filter(|p| p.len() > 2).map(oriented).collect()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    fn near(a: Pt, b: Pt) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    #[test]
    fn matrices_compose_in_gdiplus_order() {
        // Prepend (the default) puts the new operation first.
        let m = Matrix::translate(10.0, 0.0).combine(&Matrix::scale(2.0, 2.0), false);
        assert!(near(m.apply((1.0, 1.0)), (12.0, 2.0)), "scale, then translate");
        let m = Matrix::translate(10.0, 0.0).combine(&Matrix::scale(2.0, 2.0), true);
        assert!(near(m.apply((1.0, 1.0)), (22.0, 2.0)), "translate, then scale");
        // Rotation is clockwise on the screen.
        assert!(near(Matrix::rotate(90.0).apply((1.0, 0.0)), (0.0, 1.0)));
        let m = Matrix([2.0, 1.0, -1.0, 3.0, 5.0, 7.0]);
        let back = m.then(&m.invert().unwrap());
        assert!(near(back.apply((3.0, 4.0)), (3.0, 4.0)));
        assert!(Matrix::scale(0.0, 1.0).invert().is_none());
    }

    #[test]
    fn an_ellipse_is_four_beziers_from_the_right() {
        let mut path = Path::new(false);
        path.add_ellipse(RectF::new(0.0, 0.0, 100.0, 50.0));
        assert_eq!(path.points.len(), 13);
        assert_eq!(path.types[0], START);
        assert!(path.types[1..12].iter().all(|&t| t == BEZIER));
        assert_eq!(path.types[12], BEZIER | CLOSE);
        assert!(near(path.points[0], (100.0, 25.0)));
        assert!(near(path.points[3], (50.0, 50.0)), "clockwise: the bottom next");
        // The curve keeps to the ellipse.
        let poly = &path.flatten(&IDENTITY, 0.1)[0].0;
        for &(x, y) in poly {
            let e = ((x - 50.0) / 50.0).powi(2) + ((y - 25.0) / 25.0).powi(2);
            assert!((e - 1.0).abs() < 0.01, "{x},{y}: {e}");
        }
    }

    #[test]
    fn arc_angles_are_measured_on_the_screen() {
        // 45° on a wide ellipse: the point in that direction, not the
        // parameter.
        let points = arc_beziers(RectF::new(-100.0, -50.0, 200.0, 100.0), 45.0, 45.0);
        let start = points[0];
        assert!((start.1 / start.0 - 1.0).abs() < 1e-3, "{start:?}");
        assert!(near(*points.last().unwrap(), (0.0, 50.0)));
    }

    #[test]
    fn figures_close_and_lines_go_on_from_open_ones() {
        let mut path = Path::new(false);
        path.add_lines(&[(0.0, 0.0), (10.0, 0.0)]);
        path.add_lines(&[(10.0, 10.0), (0.0, 10.0)]);
        assert_eq!(path.types, [START, LINE, LINE, LINE]);
        path.close_figure();
        path.add_rectangle(RectF::new(0.0, 0.0, 5.0, 5.0));
        assert_eq!(path.types[3], LINE | CLOSE);
        assert_eq!(&path.types[4..], [START, LINE, LINE, LINE | CLOSE]);
        assert_eq!(path.figures(), vec![(0, 4), (4, 8)]);
        let mut reversed = path.clone();
        reversed.reverse();
        assert_eq!(reversed.points[0], (0.0, 5.0));
        assert_eq!(reversed.points.len(), 8);
    }

    #[test]
    fn a_cardinal_spline_goes_through_its_points() {
        let pts = [(0.0, 0.0), (50.0, 50.0), (100.0, 0.0)];
        let bez = curve_beziers(&pts, 0.5, false);
        assert_eq!(bez.len(), 7);
        assert!(near(bez[3], (50.0, 50.0)));
        assert!(near(bez[6], (100.0, 0.0)));
        // A smooth peak: the tangent at the middle point is level.
        assert!((bez[2].1 - bez[4].1).abs() < 1e-3);
    }

    #[test]
    fn widening_makes_a_band_with_joins_and_caps() {
        let line = vec![(vec![(0.0, 0.0), (10.0, 0.0)], false)];
        let polys = widen(&line, &Stroke { width: 2.0, ..Stroke::default() });
        assert_eq!(polys.len(), 1);
        assert!(polygons_contain(&polys, true, (5.0, 0.9)));
        assert!(!polygons_contain(&polys, true, (5.0, 1.1)));
        assert!(!polygons_contain(&polys, true, (-0.5, 0.0)), "flat cap");
        let square = widen(&line, &Stroke { width: 2.0, start_cap: CAP_SQUARE, ..Stroke::default() });
        assert!(polygons_contain(&square, true, (-0.5, 0.0)), "square cap");
        // A right angle mitred: the corner's outside is filled.
        let corner = vec![(vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], false)];
        let miter = widen(&corner, &Stroke { width: 4.0, ..Stroke::default() });
        assert!(polygons_contain(&miter, true, (11.8, -1.8)));
        let bevel = widen(&corner, &Stroke { width: 4.0, join: JOIN_BEVEL, ..Stroke::default() });
        assert!(!polygons_contain(&bevel, true, (11.8, -1.8)));
        let round = widen(&corner, &Stroke { width: 4.0, join: JOIN_ROUND, ..Stroke::default() });
        assert!(!polygons_contain(&round, true, (11.8, -1.8)));
        assert!(polygons_contain(&round, true, (11.2, -1.2)));
    }

    #[test]
    fn dashes_follow_the_pattern_in_pen_widths() {
        let line = vec![(vec![(0.0, 0.0), (40.0, 0.0)], false)];
        let polys = widen(&line, &Stroke { width: 2.0, dash_style: DASH_DASH, ..Stroke::default() });
        // Dash 6, gap 2: [0,6) [8,14) [16,22) [24,30) [32,38).
        assert_eq!(polys.len(), 5);
        for x in [1.0, 9.0, 33.0] {
            assert!(polygons_contain(&polys, true, (x, 0.0)), "{x}");
        }
        for x in [7.0, 15.0, 39.0] {
            assert!(!polygons_contain(&polys, true, (x, 0.0)), "{x}");
        }
        let dots = widen(&line, &Stroke { width: 2.0, dash_style: DASH_DOT, ..Stroke::default() });
        assert_eq!(dots.len(), 10);
    }

    #[test]
    fn fill_rules_decide_holes() {
        let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let inner = vec![(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 8.0)];
        let both = [outer, inner];
        assert!(!polygons_contain(&both, false, (5.0, 5.0)), "alternate: a hole");
        assert!(polygons_contain(&both, true, (5.0, 5.0)), "winding: same direction, filled");
        assert!(polygons_contain(&both, false, (1.0, 5.0)));
    }

    /// GdipWidenPath's line from (5, 10) to (50, 10), 10 wide, with
    /// `start` and `end` caps: Wine's tests' case, whose shapes Windows
    /// gave.
    fn capped(start: u32, end: u32, width: f32) -> Vec<Vec<Pt>> {
        let line = vec![(vec![(5.0, 10.0), (50.0, 10.0)], false)];
        widen(&line, &Stroke { width, start_cap: start, end_cap: end, ..Stroke::default() })
    }

    fn inside(polys: &[Vec<Pt>], points: &[Pt]) {
        for &p in points {
            assert!(polygons_contain(polys, true, p), "{p:?} should be inside");
        }
    }

    fn outside(polys: &[Vec<Pt>], points: &[Pt]) {
        for &p in points {
            assert!(!polygons_contain(polys, true, p), "{p:?} should be outside");
        }
    }

    #[test]
    fn anchor_caps_have_the_sizes_windows_gives_them() {
        // A square √2 widths across, about the end: x from -2.07 to 12.07.
        let square = capped(CAP_SQUARE_ANCHOR, CAP_SQUARE_ANCHOR, 10.0);
        inside(&square, &[(-2.0, 10.0), (12.0, 3.0), (-2.0, 17.0), (57.0, 17.0)]);
        outside(&square, &[(-2.2, 10.0), (5.0, 2.8), (57.2, 10.0), (5.0, 17.2)]);
        // A circle of radius one width.
        let round = capped(CAP_ROUND_ANCHOR, CAP_ROUND_ANCHOR, 10.0);
        inside(&round, &[(-4.9, 10.0), (5.0, 0.2), (59.9, 10.0)]);
        outside(&round, &[(-5.2, 10.0), (5.0, -0.2), (-2.0, 2.0)]);
        // A diamond: corners one width along and across.
        let diamond = capped(CAP_DIAMOND_ANCHOR, CAP_DIAMOND_ANCHOR, 10.0);
        inside(&diamond, &[(-4.9, 10.0), (5.0, 0.2), (2.0, 5.5)]);
        outside(&diamond, &[(-5.1, 10.0), (0.0, 4.0), (60.1, 10.0)]);
        // An arrow: tip on the end, base 10√3 back and two widths across;
        // the line starts a width in, at 15.
        let arrow = capped(CAP_ARROW_ANCHOR, CAP_ARROW_ANCHOR, 10.0);
        inside(&arrow, &[(5.2, 10.0), (22.0, 0.3), (22.0, 19.7), (49.8, 10.0)]);
        outside(&arrow, &[(4.8, 10.0), (22.6, 0.5), (10.0, 6.0), (50.2, 10.0)]);
        // Thin pens get anchors two widths' size: a square 2√2 across.
        let thin = capped(CAP_SQUARE_ANCHOR, CAP_FLAT, 0.5);
        inside(&thin, &[(6.3, 11.3), (3.7, 8.7)]);
        outside(&thin, &[(6.5, 11.0), (5.0, 11.5)]);
    }

    #[test]
    fn compound_pens_draw_bands_across_the_width() {
        // 10 wide about y = 0: bands at 0-30% and 70-100% across, from the
        // top (y -5 to -2 and 2 to 5).
        let line = vec![(vec![(0.0, 0.0), (20.0, 0.0)], false)];
        let polys = widen(&line, &Stroke { width: 10.0, compound: vec![0.0, 0.3, 0.7, 1.0], ..Stroke::default() });
        inside(&polys, &[(10.0, -4.9), (10.0, -2.1), (10.0, 2.1), (10.0, 4.9)]);
        outside(&polys, &[(10.0, 0.0), (10.0, -1.9), (10.0, 1.9), (10.0, 5.1), (10.0, -5.1)]);
        // Around a corner each band keeps its own miter.
        let corner = vec![(vec![(0.0, 0.0), (20.0, 0.0), (20.0, 20.0)], false)];
        let polys = widen(&corner, &Stroke { width: 10.0, compound: vec![0.0, 0.3, 0.7, 1.0], ..Stroke::default() });
        inside(&polys, &[(24.0, -4.0), (23.5, -3.5), (19.0, 4.5), (16.0, 19.0)]);
        outside(&polys, &[(20.0, 0.0), (21.0, -1.0), (21.0, 4.5)]);
    }

    #[test]
    fn inset_pens_stroke_inside_closed_figures() {
        let square = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)];
        for points in [square.to_vec(), square.iter().rev().copied().collect()] {
            let polys = widen(&[(points, true)], &Stroke { width: 4.0, alignment: ALIGN_INSET, ..Stroke::default() });
            inside(&polys, &[(10.0, 0.1), (10.0, 3.9), (0.1, 10.0), (19.9, 10.0), (1.0, 1.0), (19.0, 19.0)]);
            outside(&polys, &[(10.0, -0.1), (10.0, 4.1), (-0.1, 10.0), (10.0, 10.0), (-1.0, -1.0)]);
        }
        // An open figure stays centred.
        let line = vec![(vec![(0.0, 0.0), (20.0, 0.0)], false)];
        let polys = widen(&line, &Stroke { width: 4.0, alignment: ALIGN_INSET, ..Stroke::default() });
        inside(&polys, &[(10.0, -1.9), (10.0, 1.9)]);
    }

    #[test]
    fn custom_caps_are_shapes_in_pen_widths_with_the_line_inset() {
        // Wine's test of Windows: AdjustableArrowCap(4, 4, filled), middle
        // inset 1, both ends of a 1-wide line from (5, 10) to (25, 10). The
        // arrow is drawn two widths a unit (anchors' least size): tip
        // (5, 10), back corners (13, 6) and (13, 14), notch (11, 10); the
        // line from 6 to 24 (inset h / w = 1 width).
        let mut arrow = CustomCap::arrow(4.0, 4.0, true);
        assert_eq!(arrow.base_inset, 1.0);
        arrow.arrow.as_mut().unwrap().middle_inset = 1.0;
        arrow.update_arrow();
        let line = vec![(vec![(5.0, 10.0), (25.0, 10.0)], false)];
        let stroke = Stroke { width: 1.0, start_cap: CAP_CUSTOM, end_cap: CAP_CUSTOM, custom_start: Some(arrow.clone()), custom_end: Some(arrow), ..Stroke::default() };
        let polys = widen(&line, &stroke);
        inside(&polys, &[(5.2, 10.0), (12.7, 6.4), (12.7, 13.6), (12.0, 7.5), (24.8, 10.0), (17.3, 6.4)]);
        outside(&polys, &[(4.8, 10.0), (13.1, 11.0), (12.0, 9.0), (5.8, 10.45), (14.0, 6.0)]);
        // Unfilled: the arrow's two strokes, the pen's width; the line ends
        // a width short and shows between them.
        let open = CustomCap::arrow(4.0, 4.0, false);
        let stroke = Stroke { width: 1.0, end_cap: CAP_CUSTOM, custom_end: Some(open), ..Stroke::default() };
        let polys = widen(&line, &stroke);
        inside(&polys, &[(23.9, 10.0), (24.9, 10.0), (21.0, 8.0)]);
        outside(&polys, &[(27.5, 10.0), (19.0, 8.5)]);
        // A cap from a fill path, scaled by the width scale.
        let mut fill = Path::new(false);
        fill.add_polygon(&[(-1.0, 0.0), (1.0, 0.0), (1.0, 1.0), (-1.0, 1.0)]);
        let mut cap = CustomCap::new(Some(fill), None, CAP_FLAT, 0.0);
        cap.width_scale = 2.0;
        let stroke = Stroke { width: 2.0, end_cap: CAP_CUSTOM, custom_end: Some(cap), ..Stroke::default() };
        let polys = widen(&line, &stroke);
        // A 2x1 box, 4 units a width unit: 8 across, 4 out past the end.
        inside(&polys, &[(28.9, 13.9), (28.9, 6.1)]);
        outside(&polys, &[(29.1, 10.0), (26.0, 14.1)]);
    }

    #[test]
    fn tagged_flattening_places_points_among_the_paths_own() {
        let mut path = Path::new(false);
        path.add_ellipse(RectF::new(0.0, 0.0, 100.0, 50.0));
        let figures = path.flatten_tagged(0.25);
        assert_eq!(figures.len(), 1);
        let poly = &figures[0];
        assert_eq!(poly[0].1, 0.0);
        assert!((poly.last().unwrap().1 - 12.0).abs() < 1e-4);
        assert!(poly.windows(2).all(|w| w[1].1 > w[0].1));
        assert!(poly.iter().any(|&((x, y), t)| (t - 3.0).abs() < 1e-4 && (x - 50.0).abs() < 1e-3 && (y - 50.0).abs() < 1e-3));
    }
}
