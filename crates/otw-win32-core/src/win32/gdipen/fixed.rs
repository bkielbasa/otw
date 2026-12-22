//! Wide lines as Windows builds them (#1032): an outline in 28.4 fixed
//! point (sixteenths of a pixel), filled by the pixel-corner rule.
//!
//! Measured on Windows (scripts/windows-oracle/caps1032.c, the
//! `caps1032` and `caps1032b` rounds): a wide pen draws exactly what
//! FillPath of WidenPath of the same figure fills, and GetPath of the
//! widened path shows the outline in sixteenths:
//!
//! - The pen is a convex, centrally symmetric polygon (its "nib"): a
//!   diamond for one pixel, small measured polygons up to six
//!   ([`tables::NIBS`]), and from seven the ellipse of the pen's radii
//!   as Ellipse puts it in a path and FlattenPath flattens it (half of
//!   it, the rest mirrored; [`nib`]), whatever the radii (caps1081).
//!   Under a world transform that turns, that ellipse is built in the
//!   turned frame ([`turned_nib`], #1256).
//! - A round cap at A for a line in direction d: the nib's vertex L
//!   furthest to the line's left (n = (dy, -dx); of an edge's two ends
//!   the one a search of the half Windows flattens finds first,
//!   [`support`]), R = -L. The outline starts at A + L snapped to the nearest
//!   half pixel (ties away from zero), runs through the nib's vertices
//!   round the back to A + R snapped; the end cap is its mirror at B.
//!   Round a point on a pixel corner each vertex is "pulled" a
//!   sixteenth towards it; round any other point it is not.
//! - A flat cap's side points are where the nib's outline is level
//!   with the line, a point on one of its edges that walks along as the
//!   line turns, put on a half pixel ([`flat_side`]). A square cap is
//!   the flat one moved out by half the pen's width along the line, its
//!   length taken in whole logical units ([`square_shift`]).
//! - Joins: on the inner side of a turn the outline goes in to the
//!   vertex and out again (e, v, s); on the outer side a round join
//!   runs over the nib's vertices between the two sides, a bevel cuts
//!   straight across, a mitre adds the sides' meeting point (rounded)
//!   within the DC's mitre limit. A round join of a pen with flat or
//!   square caps runs from one flat side to the other over the
//!   vertices between them ([`passed`]), and round its inner side too.
//! - Filling: nonzero winding; pixel (X, Y) is in when its top left
//!   corner (16X, 16Y) is, the span on a row from the first crossing
//!   to the next where the winding is 0 again, half-open.
//!
//! - Caps and joins that differ (caps1257, #1257, #1250): a round-capped
//!   pen with mitred or bevelled joins has the flat cap's sides at its
//!   joins and caps, its round caps over the vertices between them; a
//!   square-capped pen with round joins has the round pen's joins and
//!   the flat cap's sides under its square caps ([`Widener::sides`]).
//! - A dashed geometric pen: each dash widened as an open figure of its
//!   own, the pattern counted along each line's length in whole logical
//!   units ([`dashes`], #1192).
//! - A closed figure of two points is widened as any closed one, a turn
//!   straight back at each; one of a single point is a round-capped
//!   pen's dot or nothing ([`Widener::dot`], #1235).
//!
//! With these, all 240 lines of the first round, all 470 polyline
//! corners of `caps1032b-join` and the 864 of `caps1103-turn` to the
//! sixteenth, every round and flat cap of the fans of directions
//! (`caps1032b-fan`, `caps1103-side`), and every cap of caps1081-nib
//! (widths 41 to 300, radii 40 to 330 sixteenths, ellipses) come out as
//! Windows' (tests.rs).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::f64::consts::{FRAC_PI_2, PI};

mod tables;

/// A point in sixteenths of a pixel.
pub type P16 = (i32, i32);

/// How the ends and corners are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    Round,
    Square,
    Flat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    Round,
    Bevel,
    Miter,
}

/// A pen as the widener needs it: its device size in pixels (width,
/// height: they differ under an anisotropic mapping) rounded half up,
/// its half width and height in sixteenths unrounded (a pen of 7.5
/// pixels: 60), a logical unit in pixels across and down (the scale of
/// the world transform and the mapping), caps, join and the DC's mitre
/// limit.
#[derive(Clone, Copy, Debug)]
pub struct Pen {
    pub size: (i32, i32),
    pub radius: (i32, i32),
    pub unit: (f64, f64),
    pub turn: (f64, f64),
    /// Under a world transform that is neither a scale along the axes
    /// nor a turn of an even scale: the half axes U and V of the pen's
    /// circle through it, in sixteenths ([`ellipse_nib`], #1385).
    pub skew: Option<((f64, f64), (f64, f64))>,
    pub cap: Cap,
    pub join: Join,
    pub miter: f32,
}

/// The pen's nib: [`ellipse_nib`] of a skewed pen, [`turned_nib`] of a
/// turned one seven pixels wide or more, else [`nib`].
pub fn pen_nib(pen: &Pen) -> Vec<P16> {
    if let Some((u, v)) = pen.skew {
        return ellipse_nib(u, v);
    }
    turned_nib(pen.size, pen.radius, pen.turn).unwrap_or_else(|| nib(pen.size, pen.radius))
}

fn neg(p: P16) -> P16 {
    (-p.0, -p.1)
}

fn add(a: P16, b: P16) -> P16 {
    (a.0 + b.0, a.1 + b.1)
}

fn dot(a: P16, b: P16) -> i64 {
    a.0 as i64 * b.0 as i64 + a.1 as i64 * b.1 as i64
}

fn cross(a: P16, b: P16) -> i64 {
    a.0 as i64 * b.1 as i64 - a.1 as i64 * b.0 as i64
}

/// A sixteenth towards zero in each coordinate (how a cap's or round
/// join's nib vertices are put in the outline).
fn pull(p: P16) -> P16 {
    (p.0 - p.0.signum(), p.1 - p.1.signum())
}

/// A nib vertex `p` round the point `a` as the outline has it: pulled a
/// sixteenth towards `a` when `a` is a pixel corner (both coordinates
/// whole pixels), as it is (measured, caps1081-nib: a line's end at
/// 139.875 or 139.5 pixels has its cap's vertices unpulled, one at 140
/// pulled).
fn at(a: P16, p: P16) -> P16 {
    let p = if a.0.rem_euclid(16) == 0 && a.1.rem_euclid(16) == 0 { pull(p) } else { p };
    add(a, p)
}

/// To the nearest half pixel (a multiple of 8), ties away from zero.
fn snap(v: i32) -> i32 {
    v.signum() * ((v.abs() + 4) / 8 * 8)
}

fn snap2(p: P16) -> P16 {
    (snap(p.0), snap(p.1))
}

fn angle(p: P16) -> f64 {
    (p.1 as f64).atan2(p.0 as f64)
}

/// The pen's nib, its vertices in sixteenths by increasing angle:
/// `size` the pen's device size in pixels rounded half up, `radius` its
/// half width and height in sixteenths.
///
/// Measured (caps1081-nib, widths 41 to 300, radii of 40 to 330
/// sixteenths and ten ellipses, every one): up to six pixels the nib is
/// the measured polygon of the rounded width ([`tables::NIBS`], 5.5
/// takes 6's); from seven it is the ellipse of the radii as an Ellipse
/// call makes it in 28.4 (four Béziers, [`ellipse_quarter`]) flattened
/// as FlattenPath does ([`flatten_bezier`]), its half from the +x axis
/// round through -y kept and the rest its negation (so the nib stays
/// centrally symmetric where the flattened ellipse is a sixteenth off).
/// The elliptical pens of #1032's anisotropic mappings (2 by 3 and 3 by
/// 2 pixels) are such ellipses too.
pub fn nib(size: (i32, i32), radius: (i32, i32)) -> Vec<P16> {
    let (w, h) = (size.0.max(1), size.1.max(1));
    // A pen of one pixel each way is the diamond whatever its radii
    // (measured, caps1104-pen: 267/256 by 326/256).
    let half: Vec<P16> = if w == h && (radius.0 == radius.1 || w == 1) && w as usize <= tables::NIBS.len() {
        tables::NIBS[w as usize - 1].iter().map(|&(x, y)| (x as i32, y as i32)).collect()
    } else {
        let (rx, ry) = (radius.0.max(1), radius.1.max(1));
        let mut top = vec![(rx, 0)];
        for (from, to) in [(0.0, -FRAC_PI_2), (-FRAC_PI_2, -PI)] {
            flatten_bezier(ellipse_quarter(rx, ry, from, to), &mut top);
        }
        top.retain(|p| p.1 < 0 || (p.1 == 0 && p.0 > 0));
        top
    };
    let mut all: Vec<P16> = half.iter().copied().chain(half.iter().map(|&p| neg(p))).collect();
    all.sort_by(|a, b| angle(*a).partial_cmp(&angle(*b)).unwrap_or(core::cmp::Ordering::Equal));
    all.dedup();
    all
}

/// The nib of a pen seven pixels wide or more under a world transform
/// that turns by `turn` (cos, sin): the pen's ellipse built in its own
/// turned frame, as a turned Ellipse is, then flattened; None where the
/// nib is not such an ellipse (up to six pixels, or no turn).
///
/// Measured (caps1233 `miter1233` and caps1257 `cap1257`, the round caps
/// of mitred and bevelled pens 7 to 12 wide turned 30 and 45 degrees,
/// whose outlines show every vertex, #1256): the half axes are U, the
/// radius along the turned x, and V along the turned up, each component
/// twice the exact value to the nearest sixteenth, then halved upwards
/// before the sign (7 wide turned 30: U = (49, 28) for (48.497, 28), V =
/// (28, -49); 11 wide: (76, 44) for (76.210, 44)). The quarter from U to
/// V and the one from V to -U are Béziers whose control points are the
/// ends plus or minus ceil(k W), W the other axis (the quarter from U
/// has U + ceil(k V) and V + ceil(k U), the next V - ceil(k U) and -U +
/// ceil(k V)), as each whole quarter of a turned Ellipse is built from
/// its own corner; they are flattened ([`flatten_bezier`]) and the other
/// half is their negation, as for the upright nib.
pub fn turned_nib(size: (i32, i32), radius: (i32, i32), turn: (f64, f64)) -> Option<Vec<P16>> {
    let (c, s) = turn;
    if s == 0.0 || size.0 != size.1 || size.0 <= tables::NIBS.len() as i32 {
        return None;
    }
    let (rx, ry) = (f64::from(radius.0.max(1)), f64::from(radius.1.max(1)));
    Some(ellipse_nib((rx * c, rx * s), (ry * s, -ry * c)))
}

/// The nib of an ellipse whose half axes are `u` (where the pen's
/// logical x axis goes) and `v` (where its logical up goes), in
/// sixteenths unrounded, built as [`turned_nib`] builds a turned one:
/// the axes made whole sixteenths, two quarters of Béziers from U to V
/// and on to -U, flattened, the other half their negation, -U last.
/// Under a world transform that is no turn of an even scale (a scale
/// uneven in x and y, turned or not, or a shear) the pen is its logical
/// circle through the transform, so U and V are the transform's columns
/// times the radius (#1385).
pub fn ellipse_nib(u: (f64, f64), v: (f64, f64)) -> Vec<P16> {
    let whole = |v: f64| {
        let m = ((2.0 * v).abs() + 0.5).floor() as i32;
        let m = (m + 1) / 2;
        if v < 0.0 { -m } else { m }
    };
    let u = (whole(u.0), whole(u.1));
    let v = (whole(v.0), whole(v.1));
    const MARGIN: f64 = 1e-9;
    let k = 4.0 / 3.0 * (1.0 - core::f64::consts::FRAC_PI_4.cos()) / core::f64::consts::FRAC_PI_4.sin();
    let ceil = |w: P16| ((k * w.0 as f64 - MARGIN).ceil() as i32, (k * w.1 as f64 - MARGIN).ceil() as i32);
    let sub = |a: P16, b: P16| (a.0 - b.0, a.1 - b.1);
    let f = |p: P16| (p.0 as f64, p.1 as f64);
    let mut half = vec![u];
    for q in [[u, add(u, ceil(v)), add(v, ceil(u)), v], [v, sub(v, ceil(u)), add(neg(u), ceil(v)), neg(u)]] {
        flatten_bezier(q.map(f), &mut half);
    }
    half.pop();
    let mut all: Vec<P16> = half.iter().copied().chain(half.iter().map(|&p| neg(p))).collect();
    all.sort_by(|a, b| angle(*a).partial_cmp(&angle(*b)).unwrap_or(core::cmp::Ordering::Equal));
    all.dedup();
    // -U last, as the upright nib has (-r, 0): where the two halves meet.
    if let Some(i) = all.iter().position(|&p| p == neg(u)) {
        all.rotate_left(i + 1);
    }
    all
}

/// The Bézier of an Ellipse's arc from angle `from` to `to` (a quarter
/// turn at most) round 0 with radii `rx`, `ry` in sixteenths, its points
/// in sixteenths as GDI puts an arc in a path: the ends to the nearest
/// sixteenth, each control point a whole number of sixteenths from its
/// end, away from it across, towards it down (counterclockwise; Wine's
/// PATH_DoArcPart shape, the snapping measured in #1036).
pub fn ellipse_quarter(rx: i32, ry: i32, from: f64, to: f64) -> [(f64, f64); 4] {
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
    // The box is (-rx, -ry) to (rx, ry) sixteenths; a point's place in
    // it in sixteenths, as the pixel computation gives it.
    let at = |i: usize| (-(rx as f64) / 16.0 + 2.0 * rx as f64 / 16.0 * 0.5 * (xs[i] + 1.0), -(ry as f64) / 16.0 + 2.0 * ry as f64 / 16.0 * 0.5 * (ys[i] + 1.0));
    const MARGIN: f64 = 1e-6;
    let nearest = |v: f64| (v * 16.0 + 0.5).floor();
    let whole = |off: f64, away: bool| {
        let m = if away { (off.abs() - MARGIN).ceil() } else { (off.abs() + MARGIN).floor() };
        m.max(0.0) * if off < 0.0 { -1.0 } else { 1.0 }
    };
    let (p0, p3) = (at(0), at(3));
    let e0 = (nearest(p0.0), nearest(p0.1));
    let e3 = (nearest(p3.0), nearest(p3.1));
    let control = |p: (f64, f64), end: (f64, f64)| (end.0 + whole(p.0 * 16.0 - end.0, true), end.1 + whole(p.1 * 16.0 - end.1, false));
    [e0, control(at(1), e0), control(at(2), e3), e3]
}

/// A Bézier in sixteenths as FlattenPath makes it lines, its points after
/// the first appended to `out`: halved (exactly) until a part's second
/// differences are all at most two thirds of a pixel (3|d| <= 32
/// sixteenths), each part's end rounded to the nearest sixteenth.
/// Measured (caps1081-nib "flat", the Ellipses of 1 to 80 pixels, every
/// point): the largest difference kept is 10.5625, the smallest halved
/// 10.671875.
pub fn flatten_bezier(p: [(f64, f64); 4], out: &mut Vec<P16>) {
    fn go(p: [(f64, f64); 4], depth: u32, out: &mut Vec<P16>) {
        let dd = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| (a.0 - 2.0 * b.0 + c.0).abs().max((a.1 - 2.0 * b.1 + c.1).abs());
        if depth == 0 || 3.0 * dd(p[0], p[1], p[2]).max(dd(p[1], p[2], p[3])) <= 32.0 {
            out.push(((p[3].0 + 0.5).floor() as i32, (p[3].1 + 0.5).floor() as i32));
            return;
        }
        let mid = |a: (f64, f64), b: (f64, f64)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let (a01, a12, a23) = (mid(p[0], p[1]), mid(p[1], p[2]), mid(p[2], p[3]));
        let (b, c) = (mid(a01, a12), mid(a12, a23));
        let m = mid(b, c);
        go([p[0], a01, b, m], depth - 1, out);
        go([m, c, a23, p[3]], depth - 1, out);
    }
    go(p, 16, out);
}

/// The nib's vertex furthest along `n`, the left of a line. A line along
/// an edge has both its ends as far; which one it takes is how a search
/// of the half Windows flattens finds them: that half H (from the +x
/// axis round through -y, the nib's first half backwards) is gone
/// through from its start, keeping the first vertex furthest along `n`
/// and the last one furthest against it; the vertex is the first, or
/// the negation of the last when that is as far or further. So of two
/// ends in H the earlier, of two in its mirror the later, and of one in
/// each the mirror's.
///
/// Measured (caps1032 `tie1362`, #1362: round, square and flat-capped
/// round-joined pens 2 to 12 wide, two-line polylines whose first or
/// last line runs exactly along each edge of the nib, all 11880 outlines
/// to the sixteenth): a line along (1,-2) takes (-24,-24) of the pen 4
/// wide, the end with the larger x, but (-16,0) of the pen 2 wide, the
/// one with the larger y, as the first is in H and the second in its
/// mirror. The same search gives the round caps of the fans (lines
/// across, down and at 45 degrees), caps1195-cap's Bézier along the edge
/// 17,51 of a 7.5 by 9 pixel pen's polygon and its mirror images, and
/// the diamond of a pen one pixel wide (caps1192 "tie1192": up and right
/// the cap starts at -8,0, down and left at 0,8).
fn support(nib: &[P16], n: P16) -> P16 {
    let k = nib.len();
    if k < 2 {
        return nib.first().copied().unwrap_or((0, 0));
    }
    let half = nib[..k / 2].iter().rev();
    let (mut far, mut near) = (nib[k / 2 - 1], nib[k / 2 - 1]);
    let (mut most, mut least) = (dot(far, n), dot(near, n));
    for &p in half {
        let v = dot(p, n);
        if v > most {
            (far, most) = (p, v);
        }
        if v <= least {
            (near, least) = (p, v);
        }
    }
    if most > -least { far } else { neg(near) }
}

/// The vertices strictly between `a` and `b`, going round by
/// increasing (`up`) or decreasing angle.
fn sweep(nib: &[P16], a: P16, b: P16, up: bool) -> Vec<P16> {
    let n = nib.len();
    let Some(i) = nib.iter().position(|&p| p == a) else { return Vec::new() };
    let mut out = Vec::new();
    let mut k = i;
    loop {
        k = if up { (k + 1) % n } else { (k + n - 1) % n };
        if nib[k] == b || k == i || out.len() > n {
            break;
        }
        out.push(nib[k]);
    }
    out
}

/// Where a line in direction `d` has the pen's polygon level with it:
/// the vertex `b` whose two edges e1 = b - a and e2 = c - b the
/// direction lies between, d = p e1 + q e2, and how far it has turned
/// from the first to the second, t = q / (p + q) as `turn` over `of`.
#[derive(Clone, Copy, Debug)]
struct Place {
    vertex: usize,
    turn: i64,
    of: i64,
}

impl Place {
    /// Whether the side point is at the vertex or past it (on e2).
    fn past(&self) -> bool {
        2 * self.turn >= self.of
    }
}

/// The [`Place`] of `d`, a line along an edge at the start of the turn
/// round the edge's end.
fn place(nib: &[P16], d: P16) -> Option<Place> {
    let k = nib.len();
    for i in 0..k {
        let (a, b, c) = (nib[i], nib[(i + 1) % k], nib[(i + 2) % k]);
        let (e1, e2) = ((b.0 - a.0, b.1 - a.1), (c.0 - b.0, c.1 - b.1));
        let det = cross(e1, e2);
        if det == 0 {
            continue;
        }
        let (p, q) = (cross(d, e2) * det.signum(), cross(e1, d) * det.signum());
        if p > 0 && q >= 0 {
            return Some(Place { vertex: (i + 1) % k, turn: q, of: p + q });
        }
    }
    None
}

/// The [`Place`] a join counts its vertices from: a line along an edge
/// belongs to the end of it a round pen's side is at ([`support`]),
/// fully turned when that is its start (measured, caps1032 `tie1362`:
/// the flat-capped round joins after lines along each edge, #1362).
fn join_place(nib: &[P16], d: P16) -> Option<Place> {
    let at = place(nib, d)?;
    let before = (at.vertex + nib.len() - 1) % nib.len();
    if at.turn == 0 && support(nib, (d.1, -d.0)) == nib[before] {
        return Some(Place { vertex: before, turn: at.of, of: at.of });
    }
    Some(at)
}

/// A flat cap's side point for a line in direction `d`: where the pen's
/// polygon is level with the line, snapped to a half pixel.
///
/// Measured (caps1032b-fan and caps1103-side: 4860 flat caps of 15
/// widths in 324 directions, 372 more of widths that are not whole, and
/// 360 from points off the pixel grid, every one): the point walks the
/// polygon's outline as the line turns. A line along the edge a-b has it
/// at the edge's middle; a line between the directions of two edges
/// ([`place`]) has it t of e1 past the middle of a-b up to the vertex b
/// (t = 1/2), and from there 1 - t of e2 before the middle of b-c.
///
/// The arithmetic, in sixteenths: the edge's middle, its half rounded
/// up; the step from it a whole number, halves towards the edge's
/// start; the sum to the nearest half pixel, a tie towards the line
/// across and away from it down. Lines going left, and straight down,
/// have the opposite of their reverse's point. Where the half of an
/// edge the point is on ends at a vertex of the polygon's second half
/// (the negation of the half Windows flattens, from the vertex after the
/// one where the halves meet, -U of [`turned_nib`], up to the last), the
/// middle's half rounds down instead. Upright that is only the first
/// half of the edge from the last vertex (the leftmost); turned it is
/// also the edge into it (measured, caps1233 `miter1233` and caps1257
/// `cap1257`, #1256: a line of 11 wide turned 30 degrees going -352,609
/// has its side at 80,40, the point on that edge at 76.09).
fn flat_side(nib: &[P16], d: P16) -> P16 {
    let (d, sign) = if d.0 < 0 || (d.0 == 0 && d.1 > 0) { (neg(d), -1) } else { (d, 1) };
    let Some(at) = place(nib, d) else { return snap2(support(nib, (sign * d.1, -sign * d.0))) };
    let k = nib.len();
    let ceil_div = |a: i64, b: i64| -((-a).div_euclid(b));
    // The edge the point is on, and its place from the edge's middle as
    // num / of of the edge (-1/2 to 1/2).
    let (from, to, num) = if at.past() { (at.vertex, (at.vertex + 1) % k, at.turn - at.of) } else { ((at.vertex + k - 1) % k, at.vertex, at.turn) };
    // A line running exactly along the edge from the last vertex, not
    // reversed, has its point at that edge's middle, which rounds down
    // too (measured, caps1032 `tie1362`, #1362: the pen 7 wide along
    // 16,-39 has its left side at -48,-24, the middle -48,-19.5; along
    // -16,39 at 48,16).
    let seam = at.vertex >= k / 2 || (at.vertex == 0 && at.turn == 0 && sign == 1);
    let (from, to) = (nib[from], nib[to]);
    // Twice the point, then the nearest half pixel.
    let coordinate = |from: i32, to: i32, across: bool| {
        let e = to - from;
        let step = ceil_div(2 * num * e.abs() as i64 - at.of, 2 * at.of);
        let ends = (from + to) as i64;
        let middle = if seam { ends - ends.rem_euclid(2) } else { ends + ends.rem_euclid(2) };
        let twice = middle + 2 * e.signum() as i64 * step;
        let (low, rest) = (8 * twice.div_euclid(16), twice.rem_euclid(16));
        let nearer_zero = if low.abs() < (low + 8).abs() { low } else { low + 8 };
        let v = match rest {
            0..8 => low,
            8 => {
                if across {
                    nearer_zero
                } else {
                    2 * low + 8 - nearer_zero
                }
            }
            _ => low + 8,
        };
        sign * v as i32
    };
    (coordinate(from.0, to.0, true), coordinate(from.1, to.1, false))
}

/// The polygon's vertices a round join of a flat-capped pen goes over,
/// back round the polygon from the place `hi` to the place `lo`: the
/// vertex of `hi` when its side point is at or past it, the vertices
/// between, the vertex of `lo` when its side point is before it; none
/// when both are at the same vertex. On the left side (`left`) the two
/// vertices where the halves of the polygon meet come once more when
/// they are `lo`'s.
fn passed(k: usize, hi: Place, lo: Place, left: bool) -> Vec<usize> {
    let mut out = Vec::new();
    if hi.vertex == lo.vertex {
        return out;
    }
    if hi.past() {
        out.push(hi.vertex);
    }
    let mut i = (hi.vertex + k - 1) % k;
    while i != lo.vertex {
        out.push(i);
        i = (i + k - 1) % k;
    }
    if !lo.past() {
        out.push(lo.vertex);
    }
    if left && is_seam(k, lo.vertex) {
        out.push(lo.vertex);
    }
    out
}

/// The polygon's last vertex and the one opposite, where the half
/// Windows flattens and its mirror meet.
fn is_seam(k: usize, vertex: usize) -> bool {
    vertex == k - 1 || vertex + 1 == k / 2
}

struct Widener<'a> {
    pen: Pen,
    nib: &'a [P16],
}

impl Widener<'_> {
    /// A segment's left side point (as the outline uses it) at a cap
    /// (`at_cap`) or a join, and the nib vertex it comes from.
    ///
    /// The side is the round pen's ([`support`]) where both the cap and
    /// the join are round, and at the joins of a pen with round joins
    /// and square caps; the flat cap's ([`flat_side`]) everywhere else
    /// (measured, caps1257 `cap1257`: a round-capped mitred or bevelled
    /// pen's open polylines have the flat cap's sides at their caps and
    /// joins, a square-capped round-joined pen's the round pen's at its
    /// joins and the flat cap's under its square caps).
    fn sides(&self, d: P16, at_cap: bool) -> (P16, P16) {
        let n = (d.1, -d.0);
        let u = support(self.nib, n);
        let round = self.pen.join == Join::Round && (self.pen.cap == Cap::Round || (!at_cap && self.pen.cap == Cap::Square));
        if round {
            return (snap2(u), u);
        }
        (flat_side(self.nib, d), u)
    }

    /// The cap at `a` (start: from its left side round the back to its
    /// right; end: from the right round the front to the left).
    fn cap(&self, a: P16, d: P16, start: bool) -> Vec<P16> {
        let (ls, lu) = self.sides(d, true);
        let rs = neg(ls);
        match self.pen.cap {
            Cap::Round if self.pen.join != Join::Round => {
                // A round cap of a pen whose joins are not round: from the
                // flat cap's side point round the polygon to the other,
                // over the vertices a turn straight back passes
                // ([`passed`]), as the round join of a flat-capped pen
                // (measured, caps1233 `miter1233` and caps1257 `cap1257`).
                let k = self.nib.len();
                let (Some(p), Some(q)) = (join_place(self.nib, d), join_place(self.nib, neg(d))) else {
                    return if start { vec![add(a, ls), add(a, rs)] } else { vec![add(a, rs), add(a, ls)] };
                };
                let across = |p: Place| Place { vertex: (p.vertex + k / 2) % k, ..p };
                // The vertices where the polygon's halves meet come once,
                // on either side (a round join's left side has them twice).
                let (hi, lo) = if start { (p, q) } else { (across(p), across(q)) };
                let mut out = vec![add(a, if start { ls } else { rs })];
                out.extend(passed(k, hi, lo, false).into_iter().map(|i| at(a, self.nib[i])));
                out.push(add(a, if start { rs } else { ls }));
                out
            }
            Cap::Round => {
                let r = neg(lu);
                let a1 = sweep(self.nib, lu, r, true);
                let a2 = sweep(self.nib, lu, r, false);
                let sum = |arc: &[P16]| arc.iter().map(|&p| dot(p, d)).sum::<i64>();
                let back: Vec<P16> = if sum(&a1) <= sum(&a2) { a1 } else { a2 };
                let mut out = Vec::with_capacity(back.len() + 2);
                if start {
                    out.push(add(a, ls));
                    out.extend(back.iter().map(|&p| at(a, p)));
                    out.push(add(a, rs));
                } else {
                    out.push(add(a, rs));
                    out.extend(back.iter().map(|&p| at(a, neg(p))));
                    out.push(add(a, ls));
                }
                out
            }
            Cap::Flat | Cap::Square => {
                let mut shift = if self.pen.cap == Cap::Square { square_shift(&self.pen, d) } else { (0, 0) };
                if start {
                    shift = neg(shift);
                }
                if start {
                    vec![add(add(a, ls), shift), add(add(a, rs), shift)]
                } else {
                    vec![add(add(a, rs), shift), add(add(a, ls), shift)]
                }
            }
        }
    }

    /// A closed figure whose points are all one point `a`: a dot of two
    /// round caps of a line going right that has no length, for a pen
    /// with round caps; nothing for any other.
    ///
    /// Measured (caps1235 "fold1235", widths 1 to 12, Polygon of two and
    /// three equal points and Rectangle(21,21,22,22)): a round-joined pen's
    /// dot starts at the left side point ([`support`]), runs round the
    /// back over the pulled vertices to the right one and back round the
    /// front, as the two caps of a line. A pen whose joins are not round
    /// has the flat cap's side points ([`flat_side`]) instead, and goes
    /// over each vertex from the first side point's (when that is one)
    /// up to the second's. Flat and square caps have an empty outline.
    fn dot(&self, a: P16) -> Vec<Vec<P16>> {
        if self.pen.cap != Cap::Round {
            return Vec::new();
        }
        let d = (16, 0);
        if self.pen.join == Join::Round {
            let mut out = self.cap(a, d, true);
            out.extend(self.cap(a, d, false));
            return vec![out];
        }
        let ls = flat_side(self.nib, d);
        let n = (d.1, -d.0);
        // From the left side point round the back: the vertices behind
        // the point, and one level with it on the left.
        let mut back: Vec<P16> = self.nib.iter().copied().filter(|&p| dot(p, d) < 0 || (dot(p, d) == 0 && dot(p, n) > 0)).collect();
        let turned = |p: P16| {
            let t = angle(p);
            if t > 0.0 { t - 2.0 * PI } else { t }
        };
        back.sort_by(|p, q| turned(*q).partial_cmp(&turned(*p)).unwrap_or(core::cmp::Ordering::Equal));
        let mut out = vec![add(a, ls)];
        out.extend(back.iter().map(|&p| at(a, p)));
        // The second cap starts where the first ends, the point twice.
        out.extend([add(a, neg(ls)), add(a, neg(ls))]);
        out.extend(back.iter().map(|&p| at(a, neg(p))));
        out.push(add(a, ls));
        vec![out]
    }

    /// A point inside a flattened curve, for a pen whose caps or joins
    /// are not round: the sides are the polygon's vertices as a round
    /// pen's are; the outer side runs over the vertices between them,
    /// the inner one goes in to the point and out, back round those
    /// vertices and in and out again (measured, caps1032b and caps1102:
    /// the mitred, bevelled and square pens' Ellipses).
    fn smooth_join(&self, v: P16, d1: P16, d2: P16, right: bool) -> Vec<P16> {
        let vertex = |d: P16| support(self.nib, (d.1, -d.0));
        let (u1, u2) = (vertex(d1), vertex(d2));
        let c = cross(d1, d2);
        let right_turn = c > 0 || (c == 0 && dot(d1, d2) < 0);
        let (ua, ub, outer) = if right { (neg(u1), neg(u2), c < 0) } else { (u2, u1, right_turn) };
        let (a, b) = (snap2(ua), snap2(ub));
        if ua == ub {
            return vec![add(v, a)];
        }
        // On the left side the vertex an arc ends at comes itself, before
        // its side point, when it is one of the two where the polygon's
        // halves meet, as at a round pen's join; on the way back round
        // the inner side too (measured, caps1032b-shapes and caps1102:
        // the Ellipses and RoundRects of pens that are not round).
        let seam = |u: P16| !right && self.nib.iter().position(|&p| p == u).is_some_and(|i| is_seam(self.nib.len(), i));
        if outer {
            let mut out = vec![add(v, a)];
            out.extend(sweep(self.nib, ua, ub, false).into_iter().map(|p| at(v, p)));
            if seam(ub) {
                out.push(at(v, ub));
            }
            out.push(add(v, b));
            return out;
        }
        let base = [add(v, a), v, add(v, b)];
        let mut out = base.to_vec();
        let back = sweep(self.nib, ub, ua, false);
        let passes = !back.is_empty();
        out.extend(back.into_iter().map(|p| at(v, p)));
        if passes && seam(ua) {
            out.push(at(v, ua));
        }
        out.extend(base);
        out
    }

    /// The corner at `v` between directions `d1` and `d2`, on the right
    /// side (going forward) or the left (going back).
    /// `lines`: the two lines' own directions, which a mitre's sides
    /// run along where `d1` and `d2` are a curve's (measured, caps1102:
    /// the mitre between a Pie's side and its arc is 717,262, where the
    /// arc's first line meets the side, not 710,266 by its tangent).
    fn join(&self, v: P16, d1: P16, d2: P16, lines: (P16, P16), right: bool, smooth: bool) -> Vec<P16> {
        if smooth && (self.pen.cap != Cap::Round || self.pen.join != Join::Round) {
            return self.smooth_join(v, d1, d2, right);
        }
        let (s1, u1) = self.sides(d1, false);
        let (s2, u2) = self.sides(d2, false);
        let c = cross(d1, d2);
        // A turn straight back is a turn to the right, but to the left
        // when it comes from a line going left or down (measured, the
        // WidenPath outlines of #325: "uturn_west" and "uturn_south"
        // have the corner's point on the way back, the other fourteen
        // directions on the way there).
        let back = c == 0 && dot(d1, d2) < 0;
        let back_left = back && ((d1.1 == 0 && d1.0 < 0) || (d1.0 == 0 && d1.1 > 0));
        let right_turn = c > 0 || (back && !back_left);
        let (a, b, ua, ub, outer, da, db) = if right { (neg(s1), neg(s2), neg(u1), neg(u2), c < 0 || back_left, lines.0, lines.1) } else { (s2, s1, u2, u1, right_turn, lines.1, lines.0) };
        if a == b {
            return vec![add(v, a)];
        }
        // A round join of a pen with flat caps: its sides are the flat
        // ones (a square-capped pen's round joins are the round pen's,
        // caps1257), and between them the outline goes over the
        // polygon's vertices the pen passes turning from one line to the
        // other ([`passed`]). The inner side goes in to the corner and
        // out, back over those vertices when the turn passes two of the
        // polygon's vertices (one, on the right side, when the first
        // line's is where the polygon's halves meet), and in and out
        // again (measured, caps1032b-join and caps1103-turn: all 756
        // such corners to the sixteenth).
        if self.pen.join == Join::Round && self.pen.cap == Cap::Flat {
            let k = self.nib.len();
            if let (Some(p1), Some(p2)) = (join_place(self.nib, d1), join_place(self.nib, d2)) {
                let across = |p: Place| Place { vertex: (p.vertex + k / 2) % k, ..p };
                let (pa, pb) = if right { (across(p1), across(p2)) } else { (p2, p1) };
                let vertices = |hi: Place, lo: Place| passed(k, hi, lo, !right).into_iter().map(|i| at(v, self.nib[i]));
                if outer {
                    let mut out = vec![add(v, a)];
                    out.extend(vertices(pa, pb));
                    out.push(add(v, b));
                    return out;
                }
                let base = [add(v, a), v, add(v, b)];
                let mut out = base.to_vec();
                let needs = if right && is_seam(k, pa.vertex) { 1 } else { 2 };
                if (pb.vertex + k - pa.vertex) % k >= needs {
                    out.extend(vertices(pb, pa));
                }
                out.extend(base);
                return out;
            }
        }
        if !outer {
            return vec![add(v, a), v, add(v, b)];
        }
        match self.pen.join {
            Join::Round => {
                let arc = if ua == ub { Vec::new() } else { sweep(self.nib, ua, ub, false) };
                let mut out = vec![add(v, a)];
                out.extend(arc.into_iter().map(|p| at(v, p)));
                // On the left side the vertex the arc ends at comes
                // itself, before its side point, when it is one of the
                // two where the polygon's halves meet (measured,
                // caps1103-turn "turnpen1103": the 21 corners after a
                // line straight up or down).
                let ends_at = self.nib.iter().position(|&p| p == ub);
                if !right && ua != ub && ends_at.is_some_and(|i| is_seam(self.nib.len(), i)) {
                    out.push(at(v, ub));
                }
                out.push(add(v, b));
                out
            }
            Join::Bevel => vec![add(v, a), add(v, b)],
            Join::Miter => match miter(add(v, a), da, add(v, b), db, lines.0, lines.1, self.pen.miter) {
                Some(m) => vec![add(v, a), m, add(v, b)],
                None => vec![add(v, a), add(v, b)],
            },
        }
    }
}

/// A logical unit in pixels across and down, and the length of the line
/// `d` (sixteenths of a pixel) in logical units as the widener counts
/// it: of the line's vector made whole logical units, cut off towards
/// minus infinity where a logical unit is a pixel and to the nearest
/// otherwise (see [`square_shift`]; a dashed pen's dashes are counted
/// along the same length, [`dashes`]).
///
/// Under a world transform that turns, the logical units are along the
/// turned axes: the line's vector turned back, each way to the nearest
/// unit (measured, caps1233 `miter1233`: square caps of polylines turned
/// 30 and 45 degrees are a sixteenth short or long counted along the
/// device's axes, exact counted along the logical ones).
fn whole_length(pen: &Pen, d: P16) -> ((f64, f64), f64) {
    let (sx, sy) = (pen.unit.0.max(1e-9), pen.unit.1.max(1e-9));
    let (c, s) = pen.turn;
    if s != 0.0 {
        let (x, y) = (d.0 as f64 / (16.0 * sx), d.1 as f64 / (16.0 * sy));
        return ((sx, sy), (x * c + y * s).round().hypot((y * c - x * s).round()));
    }
    let pixels = sx == 1.0 && sy == 1.0;
    let whole = |d: i32, s: f64| if pixels { d.div_euclid(16) as f64 } else { (d as f64 / s / 16.0).round() };
    ((sx, sy), whole(d.0, sx).hypot(whole(d.1, sy)))
}

/// How far a square cap is out from a flat one, for a line in direction
/// `d` (sixteenths of a pixel): half the pen's width along the line,
/// where the line's length is taken in whole logical units.
///
/// Measured (caps1195-cap, -arc and -tiny: the 493 outlines of arcs,
/// Béziers and lines, in MM_TEXT, GM_ADVANCED, under world transforms
/// and in a mapping): the cap is r d / |n| out, n the line's vector in
/// logical units made whole numbers, cut off towards minus infinity
/// where a logical unit is a pixel and to the nearest otherwise. A line
/// between whole logical points has its own length, so its cap is r out;
/// an arc's end, whose line is -54,-44 sixteenths, is 3.375 by 2.75
/// pixels, counted as 4 by 3: 5 for the 4.35 it is, and the cap is 0.87
/// r out (the next arc's, 75,36 counted as 4 by 2, 1.16 r). A line
/// shorter than a unit each way (7,6) has no length and its cap is the
/// flat one. A path under a world transform of 1/16, where a logical
/// unit is a sixteenth, has every cap r out.
fn square_shift(pen: &Pen, d: P16) -> P16 {
    let ((sx, sy), len) = whole_length(pen, d);
    if len == 0.0 {
        return (0, 0);
    }
    // Over the length in sixteenths of a pixel each way, so that a half
    // stays one (measured, caps1192: a cap 61.5 sixteenths out, of a pen
    // 3.75 pixels high on a line 82 long counted as 4 units of 1.25
    // pixels, is 62 out).
    ((pen.radius.0 as f64 * d.0 as f64 / (16.0 * len * sx)).round() as i32, (pen.radius.1 as f64 * d.1 as f64 / (16.0 * len * sy)).round() as i32)
}

/// Where the sides through `p1` along `d1` and `p2` along `d2` meet,
/// unless the corner's mitre is longer than `limit` widths: the first
/// side's point and the way from it to the meeting point, rounded with
/// halves away from zero (measured, caps1195-tiny: 6.5 down from the
/// side point is 7, 19.5 along 20, 1.5 back 2).
fn miter(p1: P16, d1: P16, p2: P16, d2: P16, e1: P16, e2: P16, limit: f32) -> Option<P16> {
    let c = cross(d1, d2);
    if c == 0 {
        return None;
    }
    let cos = -(dot(e1, e2) as f64) / ((e1.0 as f64).hypot(e1.1 as f64) * (e2.0 as f64).hypot(e2.1 as f64));
    // sin of half the corner's angle, against 1 / limit.
    let sin_half = ((1.0 - cos.clamp(-1.0, 1.0)) / 2.0).sqrt();
    if sin_half < 1e-9 || 1.0 / sin_half > limit as f64 {
        return None;
    }
    let t = cross((p2.0 - p1.0, p2.1 - p1.1), d2) as f64 / c as f64;
    Some((p1.0 + (t * d1.0 as f64).round() as i32, p1.1 + (t * d1.1 as f64).round() as i32))
}

/// The outline of a widened polyline of points in sixteenths: one
/// figure for an open one, two (right side, left side) for a closed
/// one. None when it has no length (no direction to widen across).
pub fn outline(pen: Pen, points: &[P16], closed: bool) -> Option<Vec<Vec<P16>>> {
    outline_trace(pen, &Trace { points: points.to_vec(), closed, ..Trace::default() })
}

/// A polyline to widen: its points in sixteenths and, for each line
/// from a point to the next, the direction the pen takes it in when
/// that is not the line's own.
///
/// Measured (caps1102 "shape1102", all 16 lines of a flattened Ellipse
/// and every arc and Bézier): the first line of a flattened curve is
/// widened as if it ran the way the curve starts (towards its first
/// control point) and the last the way it ends, the lines between by
/// their own direction. So the two lines that meet at the top of an
/// ellipse both count as level, and the outline has one point there.
///
/// The points inside a flattened curve (`smooth`) are not corners of
/// the pen's join: whatever its caps and joins, the outline goes round
/// the pen's polygon there, from the vertex of one line to the next
/// one's (measured: a mitred, flat-capped pen's Ellipse has the round
/// pen's points everywhere but at the four places its Béziers meet).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trace {
    pub points: Vec<P16>,
    pub dirs: Vec<Option<P16>>,
    pub smooth: Vec<bool>,
    pub closed: bool,
    /// For each line, the line it is a part of when it is a dash's piece
    /// of a longer one: a mitre's sides and a square cap's length are
    /// that line's ([`dashes`]).
    pub lines: Vec<Option<P16>>,
    /// The point whose left side the outline of an open trace starts at
    /// when it is not the first: where a closed figure's last dash goes
    /// on into its first ([`dashes`]).
    pub first: usize,
}

/// The directions a Bézier starts and ends in (None for one without
/// length).
pub fn bezier_tangents(p: [P16; 4]) -> (Option<P16>, Option<P16>) {
    let sub = |a: P16, b: P16| (a.0 - b.0, a.1 - b.1);
    let first = |v: [P16; 3]| v.into_iter().find(|&d| d != (0, 0));
    (first([sub(p[1], p[0]), sub(p[2], p[0]), sub(p[3], p[0])]), first([sub(p[3], p[2]), sub(p[3], p[1]), sub(p[3], p[0])]))
}

/// [`outline`] of a [`Trace`].
pub fn outline_trace(pen: Pen, trace: &Trace) -> Option<Vec<Vec<P16>>> {
    let closed = trace.closed;
    // Repeated points go; a line keeps its direction.
    let mut pts: Vec<P16> = Vec::with_capacity(trace.points.len());
    let mut given: Vec<Option<P16>> = Vec::with_capacity(trace.points.len());
    let mut smooth: Vec<bool> = Vec::with_capacity(trace.points.len());
    let mut whole: Vec<Option<P16>> = Vec::with_capacity(trace.points.len());
    let mut first = 0;
    for (i, &p) in trace.points.iter().enumerate() {
        // A dash's piece of a line keeps its place without length too.
        let part = i > 0 && trace.lines.get(i - 1).copied().flatten().is_some_and(|d| d != (0, 0));
        if pts.last() != Some(&p) || part {
            if !pts.is_empty() {
                given.push(trace.dirs.get(i - 1).copied().flatten());
                whole.push(trace.lines.get(i - 1).copied().flatten());
            }
            pts.push(p);
            smooth.push(trace.smooth.get(i).copied().unwrap_or(false));
        }
        if i == trace.first {
            first = pts.len() - 1;
        }
    }
    if closed && pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    } else {
        given.push(None);
        whole.push(None);
    }
    let nib = pen_nib(&pen);
    if closed && pts.len() == 1 {
        return Some(Widener { pen, nib: &nib }.dot(pts[0]));
    }
    // A closed figure has no caps, but its sides are a round pen's
    // ([`support`]) when its joins are round and its caps not flat, and
    // the flat cap's ([`flat_side`]) otherwise (measured, caps1235
    // "fold1235": a pen with square caps and round joins widens a
    // closed figure as one with round caps does, a pen with round caps
    // and mitred joins as one with flat caps).
    let pen = if closed {
        Pen { cap: if pen.join == Join::Round && pen.cap != Cap::Flat { Cap::Round } else { Cap::Flat }, ..pen }
    } else {
        pen
    };
    let w = Widener { pen, nib: &nib };
    if pts.len() < 2 {
        return None;
    }
    let n = pts.len();
    let line = |i: usize| {
        if let Some(l) = whole.get(i % n).copied().flatten() {
            return l;
        }
        let (a, b) = (pts[i % n], pts[(i + 1) % n]);
        (b.0 - a.0, b.1 - a.1)
    };
    let dir = |i: usize| given.get(i % n).copied().flatten().unwrap_or(line(i));
    if !closed {
        let mut out = w.cap(pts[0], dir(0), true);
        for i in 1..n - 1 {
            out.extend(w.join(pts[i], dir(i - 1), dir(i), (line(i - 1), line(i)), true, smooth[i]));
        }
        out.extend(w.cap(pts[n - 1], dir(n - 2), false));
        let mut start = 0;
        for i in (1..n - 1).rev() {
            if i == first {
                start = out.len();
            }
            out.extend(w.join(pts[i], dir(i - 1), dir(i), (line(i - 1), line(i)), false, smooth[i]));
        }
        out.rotate_left(start);
        return Some(vec![out]);
    }
    let prev = |k: usize| dir((k + n - 1) % n);
    let lines = |k: usize| (line((k + n - 1) % n), line(k));
    let mut right = Vec::new();
    for k in (1..n).chain(core::iter::once(0)) {
        right.extend(w.join(pts[k], prev(k), dir(k), lines(k), true, smooth[k]));
    }
    let mut left = Vec::new();
    for k in core::iter::once(0).chain((1..n).rev()) {
        left.extend(w.join(pts[k], prev(k), dir(k), lines(k), false, smooth[k]));
    }
    Some(vec![right, left])
}

/// The dashes of a dashed geometric pen along `trace`: each an open
/// trace of its own for [`outline_trace`]. `pattern` is the pen's dashes
/// and gaps in logical units, a dash first (an odd count goes round
/// twice, dashes and gaps swapped).
///
/// Measured (caps1192 "dash1192", 880 outlines of pens 1 to 13 wide, and
/// the 18 of caps1102, every one to the sixteenth):
///
/// - The pattern starts with each figure and goes on round its corners
///   and through its curves' lines. Along a line it is counted by the
///   line's length in whole logical units ([`whole_length`], the length
///   a square cap has): a line of 32 by -89 sixteenths counts as 2 by -6
///   pixels, 6.32 for the 5.91 it is, so a dash is shorter there, and
///   longer along a line going right and down. (A line that counts as
///   nothing is taken to use none of the pattern.)
/// - A dash starts or ends at the pattern's share of the line's own
///   vector from its start, to the nearest sixteenth. Its piece of the
///   line keeps the line's direction (and its length, for a square cap
///   and a mitre), without length too: a dash that starts within a
///   sixteenth of the line's end has its cap across that line and a join
///   to the next one, and a dash without length (a dot of a pen with
///   round or square caps) is its two caps.
/// - Where the pattern turns exactly at a corner, the dash that ends
///   there ends with the line before, and the one that starts there is
///   on the line after. Nothing starts at the end of an open figure.
/// - A closed figure's last dash goes on into its first, one open trace
///   whose outline starts at the figure's first point ([`Trace::first`]);
///   one that ends exactly where the figure does stays apart.
/// - A gap without length parts two dashes, each with its caps.
pub fn dashes(pen: Pen, trace: &Trace, pattern: &[u32]) -> Vec<Trace> {
    const MOST_DASHES: usize = 1 << 16;
    let mut pts: Vec<P16> = Vec::with_capacity(trace.points.len());
    let mut given: Vec<Option<P16>> = Vec::with_capacity(trace.points.len());
    let mut smooth: Vec<bool> = Vec::with_capacity(trace.points.len());
    for (i, &p) in trace.points.iter().enumerate() {
        if pts.last() != Some(&p) {
            if !pts.is_empty() {
                given.push(trace.dirs.get(i - 1).copied().flatten());
            }
            pts.push(p);
            smooth.push(trace.smooth.get(i).copied().unwrap_or(false));
        }
    }
    let closed = trace.closed;
    if closed && pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
        smooth.pop();
    } else {
        given.push(None);
    }
    let n = pts.len();
    if n < 2 || pattern.is_empty() || pattern.iter().all(|&d| d == 0) {
        return Vec::new();
    }
    let lines = if closed { n } else { n - 1 };
    let mut out: Vec<Trace> = Vec::new();
    let start = |p: P16| Trace { points: vec![p], smooth: vec![false], ..Trace::default() };
    let (mut index, mut left) = (0, pattern[0] as f64);
    let mut dash = Some(start(pts[0]));
    for i in 0..lines {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let d = (b.0 - a.0, b.1 - a.1);
        let len = whole_length(&pen, d).1;
        let dir = given.get(i).copied().flatten();
        let mut pos = 0.0;
        while len > 0.0 && left < len - pos {
            // A pattern far finer than the figure is long (a transform
            // that all but flattens the page) is cut short.
            if out.len() >= MOST_DASHES {
                return out;
            }
            pos += left;
            let t = pos / len;
            let p = (a.0 + (t * d.0 as f64 + 0.5).floor() as i32, a.1 + (t * d.1 as f64 + 0.5).floor() as i32);
            match dash.take() {
                Some(mut piece) => {
                    // A dash that ends where the line starts ended with
                    // the line before; one that starts there too is a
                    // dot on this line.
                    if pos > 0.0 || piece.points.len() == 1 {
                        piece.points.push(p);
                        piece.dirs.push(dir);
                        piece.lines.push(Some(d));
                        piece.smooth.push(false);
                    } else if let Some(s) = piece.smooth.last_mut() {
                        *s = false;
                    }
                    out.push(piece);
                }
                None => dash = Some(start(p)),
            }
            index = (index + 1) % pattern.len();
            left = pattern[index] as f64;
        }
        left -= len - pos;
        if let Some(piece) = &mut dash {
            piece.points.push(b);
            piece.dirs.push(dir);
            piece.lines.push(Some(d));
            piece.smooth.push(smooth[(i + 1) % n]);
        }
    }
    if let Some(mut last) = dash {
        if closed && left == 0.0 {
            // It ends where the figure does.
            if let Some(s) = last.smooth.last_mut() {
                *s = false;
            }
            out.push(last);
        } else if closed && !out.is_empty() {
            // The last dash goes on into the first.
            let head = out.remove(0);
            last.first = last.points.len() - 1;
            last.points.extend_from_slice(&head.points[1..]);
            last.dirs.extend(head.dirs);
            last.lines.extend(head.lines);
            last.smooth.extend_from_slice(&head.smooth[1..]);
            out.insert(0, last);
        } else if closed {
            // One dash all the way round.
            return vec![trace.clone()];
        } else {
            if let Some(s) = last.smooth.last_mut() {
                *s = false;
            }
            out.push(last);
        }
    }
    out
}

/// [`outline_trace`] of each of a dashed pen's dashes along `trace`
/// ([`dashes`]).
pub fn outline_dashed(pen: Pen, trace: &Trace, pattern: &[u32]) -> Vec<Vec<P16>> {
    dashes(pen, trace, pattern).iter().filter_map(|dash| outline_trace(pen, dash)).flatten().collect()
}

/// The pixels of a one-pixel line through points in sixteenths, in the
/// order they are drawn, as Windows draws a cosmetic pen (#1079, #1104):
/// a pixel is lit when a segment touches its diamond, the points within
/// half a pixel of its centre by |dx| + |dy|, and ends outside it. The
/// diamond is open but for its right and bottom corners; for a line
/// going exactly diagonally it has instead the whole edge the line can
/// run along below its centre (the bottom left edge with its two corners
/// for a line going down and right or up and left, the bottom right one
/// for the other diagonal), and no other edge or corner.
///
/// So a line that passes exactly between two pixels lights the upper or
/// the left one, a line ending on a pixel's right or bottom corner does
/// not light it, and one starting there does.
///
/// Measured: caps1081-world `line1081` (nine lines and a polyline under
/// four scales and 24 fractional translations, 960) and caps1104-line
/// `six1104` (from each of the 256 places in a pixel along 20
/// directions, 5120) and `whole1104` (361 lines between whole pixels),
/// every one.
pub fn thin_pixels(points: &[P16]) -> Vec<(i32, i32)> {
    let mut out: Vec<(i32, i32)> = Vec::new();
    let mut seen = alloc::collections::BTreeSet::new();
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a == b {
            continue;
        }
        // Along the longer axis (m), a pixel a step; across it (o) the
        // pixels within a pixel of the line there.
        let steep = (b.1 as i64 - a.1 as i64).abs() > (b.0 as i64 - a.0 as i64).abs();
        let turn = |p: P16| if steep { (p.1, p.0) } else { p };
        let ((am, ao), (bm, bo)) = (turn(a), turn(b));
        let (dm, d_o) = (bm as i64 - am as i64, bo as i64 - ao as i64);
        let (first, last) = ((am.min(bm) - 8).div_euclid(16), (am.max(bm) + 8).div_euclid(16));
        let count = (last as i64 - first as i64 + 1).min(1 << 22) as i32;
        for i in 0..count {
            let m = if dm > 0 { first + i } else { last - i };
            let at = (16 * m as i64).clamp(am.min(bm) as i64, am.max(bm) as i64);
            let o = (ao as i64 + ((at - am as i64) * d_o * dm.signum()).div_euclid(dm.abs())).div_euclid(16) as i32;
            for j in 0..4 {
                let n = if d_o >= 0 { o - 1 + j } else { o + 2 - j };
                let (x, y) = if steep { (n, m) } else { (m, n) };
                if leaves_diamond(a, b, (16 * x, 16 * y)) && seen.insert((x, y)) {
                    out.push((x, y));
                }
            }
        }
    }
    out
}

/// Whether `p`, from a diamond's centre, is in the diamond a line in
/// the direction `d` has (see [`thin_pixels`]).
fn in_diamond(p: (i64, i64), d: (i64, i64)) -> bool {
    let far = p.0.abs() + p.1.abs();
    if far != 8 {
        return far < 8;
    }
    if d.0 == d.1 {
        p.0 <= 0 && p.1 >= 0
    } else if d.0 == -d.1 {
        p.0 >= 0 && p.1 >= 0
    } else {
        p == (8, 0) || p == (0, 8)
    }
}

/// Whether the segment from `a` to `b` touches the diamond round `c`
/// and ends outside it (see [`thin_pixels`]).
fn leaves_diamond(a: P16, b: P16, c: P16) -> bool {
    let from = |p: P16| (p.0 as i64 - c.0 as i64, p.1 as i64 - c.1 as i64);
    let (a, b) = (from(a), from(b));
    let d = (b.0 - a.0, b.1 - a.1);
    if in_diamond(b, d) {
        return false;
    }
    if in_diamond(a, d) {
        return true;
    }
    // Through the open diamond: the part of the segment (t from 0 to 1,
    // as fractions over positive denominators) inside all four edges.
    let lt = |p: (i64, i64), q: (i64, i64)| p.0 * q.1 < q.0 * p.1;
    let (mut lo, mut hi, mut open) = ((0, 1), (1, 1), true);
    for (sx, sy) in [(1i64, 1i64), (1, -1), (-1, 1), (-1, -1)] {
        let base = sx * a.0 + sy * a.1;
        let slope = sx * d.0 + sy * d.1;
        if slope == 0 {
            open &= base < 8;
        } else if slope > 0 {
            if lt((8 - base, slope), hi) {
                hi = (8 - base, slope);
            }
        } else if lt(lo, (base - 8, -slope)) {
            lo = (base - 8, -slope);
        }
    }
    if open && lt(lo, hi) {
        return true;
    }
    // Over one of the corners that are in.
    let corners = if d.0 == d.1 { [(-8, 0), (0, 8)] } else { [(8, 0), (0, 8)] };
    corners.iter().any(|p| {
        let (px, py) = (p.0 - a.0, p.1 - a.1);
        let along = px * d.0 + py * d.1;
        px * d.1 - py * d.0 == 0 && along >= 0 && along <= d.0 * d.0 + d.1 * d.1
    })
}

/// The pixels of figures in sixteenths, nonzero winding, a pixel in
/// when its top left corner is: spans `(y, x0, x1)`, each row's in
/// order.
pub fn fill(figures: &[Vec<P16>]) -> Vec<(i32, i32, i32)> {
    fill_rule(figures, true)
}

/// [`fill`] by the DC's polygon fill mode: nonzero winding (`winding`)
/// or even-odd (ALTERNATE), where a point crossed an even number of
/// times is out.
pub fn fill_rule(figures: &[Vec<P16>], winding: bool) -> Vec<(i32, i32, i32)> {
    let all = figures.iter().flatten();
    let (Some(y0), Some(y1)) = (all.clone().map(|p| p.1).min(), all.map(|p| p.1).max()) else { return Vec::new() };
    let ceil_div = |a: i64, b: i64| -((-a).div_euclid(b));
    let mut spans: Vec<(i32, i32, i32)> = Vec::new();
    let mut crossings: Vec<(i32, i32)> = Vec::new();
    for y in ceil_div(y0 as i64, 16) as i32..=y1.div_euclid(16) {
        let sy = y as i64 * 16;
        crossings.clear();
        for fig in figures {
            let k = fig.len();
            for i in 0..k {
                let (a, b) = (fig[i], fig[(i + 1) % k]);
                if a.1 == b.1 {
                    continue;
                }
                let (lo, hi, dir) = if a.1 < b.1 { (a, b, 1) } else { (b, a, -1) };
                if (lo.1 as i64) <= sy && sy < hi.1 as i64 {
                    let dy = (hi.1 - lo.1) as i64;
                    let num = lo.0 as i64 * dy + (hi.0 - lo.0) as i64 * (sy - lo.1 as i64);
                    crossings.push((ceil_div(num, dy * 16) as i32, if winding { dir } else { 1 }));
                }
            }
        }
        crossings.sort_unstable();
        let mut count = 0;
        let mut start = 0;
        for &(x, d) in &crossings {
            let next = if winding { count + d } else { (count + d) & 1 };
            if count == 0 && next != 0 {
                start = x;
            } else if count != 0 && next == 0 && x > start {
                match spans.last_mut() {
                    Some((ly, _, lx1)) if *ly == y && *lx1 >= start => *lx1 = (*lx1).max(x),
                    _ => spans.push((y, start, x)),
                }
            }
            count = next;
        }
    }
    spans
}

#[cfg(test)]
mod tests;
