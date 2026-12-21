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
//! - A round cap at A for a line in direction d: the nib's vertex L
//!   furthest to the line's left (n = (dy, -dx); ties to the largest x,
//!   then y), R = -L. The outline starts at A + L snapped to the nearest
//!   half pixel (ties away from zero), runs through the nib's vertices
//!   round the back to A + R snapped; the end cap is its mirror at B.
//!   Round a point on a pixel corner each vertex is "pulled" a
//!   sixteenth towards it; round any other point it is not.
//! - A flat cap's side points are half-pixel points on a staircase that
//!   follows the direction; they are measured for the widths
//!   [`tables::FLAT_SIDES`] has, and taken where the normal leaves the
//!   nib for others. A square cap is the flat one moved out by
//!   round(r * d / |d|).
//! - Joins: on the inner side of a turn the outline goes in to the
//!   vertex and out again (e, v, s); on the outer side a round join
//!   runs over the nib's vertices between the two sides, a bevel cuts
//!   straight across, a mitre adds the sides' meeting point (rounded)
//!   within the DC's mitre limit. A round join of a pen with flat or
//!   square caps goes by angle between its sides, and round its inner
//!   side too.
//! - Filling: nonzero winding; pixel (X, Y) is in when its top left
//!   corner (16X, 16Y) is, the span on a row from the first crossing
//!   to the next where the winding is 0 again, half-open.
//!
//! With these, all 240 lines of the first round, 432 of 470 polyline
//! corners of `caps1032b-join` to the sixteenth (all but 7 by their
//! pixels), every round and flat cap of the fan of directions, and every
//! round cap of caps1081-nib (widths 41 to 300, radii 40 to 330
//! sixteenths, ellipses) come out as Windows' (tests.rs).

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
/// pixels: 60), caps, join and the DC's mitre limit.
#[derive(Clone, Copy, Debug)]
pub struct Pen {
    pub size: (i32, i32),
    pub radius: (i32, i32),
    pub cap: Cap,
    pub join: Join,
    pub miter: f32,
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

/// Halves to even, as the measured shifts and mitres round.
fn round_even(v: f64) -> i32 {
    let r = v.round();
    if (v - v.trunc()).abs() == 0.5 {
        (2.0 * (v / 2.0).round()) as i32
    } else {
        r as i32
    }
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
    let half: Vec<P16> = if w == h && radius.0 == radius.1 && w as usize <= tables::NIBS.len() {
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

/// The nib's vertex furthest along `n`, ties to the largest x, then y.
fn support(nib: &[P16], n: P16) -> P16 {
    let mut best = nib[0];
    for &p in nib {
        let (a, b) = (dot(p, n), dot(best, n));
        if a > b || (a == b && p > best) {
            best = p;
        }
    }
    best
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

/// The nib's vertices strictly between the directions `from` and `to`,
/// going round by decreasing angle (none on either direction).
fn between(nib: &[P16], from: P16, to: P16) -> Vec<P16> {
    let tau = 2.0 * PI;
    let (a, b) = (angle(from), angle(to));
    let span = (a - b).rem_euclid(tau);
    let on = |p: P16, d: P16| cross(p, d) == 0 && dot(p, d) > 0;
    let mut arc: Vec<(f64, P16)> = nib
        .iter()
        .filter(|&&p| !on(p, from) && !on(p, to))
        .map(|&p| ((a - angle(p)).rem_euclid(tau), p))
        .filter(|&(t, _)| t > 0.0 && t < span)
        .collect();
    arc.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(core::cmp::Ordering::Equal));
    arc.into_iter().map(|(_, p)| p).collect()
}

/// A flat side point measured for width `w` (pixels) and direction
/// `d`, if the table has the width.
fn flat_measured(w: i32, d: P16) -> Option<P16> {
    let row = tables::FLAT_WIDTHS.iter().position(|&x| x == w)?;
    // Fold the direction into the first quadrant: the sides turn with it
    // and mirror (measured: a line's reverse has the opposite sides, its
    // mirror in y the mirrored sides on the other hand).
    let (mut dx, mut dy, mut sign) = (d.0, d.1, 1);
    if dx < 0 || (dx == 0 && dy < 0) {
        dx = -dx;
        dy = -dy;
        sign = -1;
    }
    let mirror = dy < 0;
    dy = dy.abs();
    let a = (dy as f64).atan2(dx as f64);
    let mut best = 0usize;
    let mut best_err = f64::MAX;
    for j in 0..81 {
        let (sx, sy) = if j <= 40 { (40, j as i32) } else { (80 - j as i32, 40) };
        let e = ((sy as f64).atan2(sx as f64) - a).abs();
        if e < best_err {
            best_err = e;
            best = j;
        }
    }
    let (x, y) = tables::FLAT_SIDES[row][best];
    let (mut x, y) = (x as i32 * 8, y as i32 * 8);
    if mirror {
        x = -x;
    }
    Some((sign * x, sign * y))
}

/// Where the normal `n` leaves the nib, snapped to half pixels.
fn flat_from_nib(nib: &[P16], n: P16) -> P16 {
    let len = (n.0 as f64).hypot(n.1 as f64);
    let (ux, uy) = (n.0 as f64 / len, n.1 as f64 / len);
    let k = nib.len();
    for i in 0..k {
        let (a, b) = (nib[i], nib[(i + 1) % k]);
        let (ex, ey) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
        let det = -ux * ey + uy * ex;
        if det.abs() < 1e-12 {
            continue;
        }
        let t = (-(a.0 as f64) * ey + a.1 as f64 * ex) / det;
        let s = (ux * a.1 as f64 - uy * a.0 as f64) / det;
        if t > 0.0 && (-1e-9..=1.0 + 1e-9).contains(&s) {
            let snapf = |v: f64| v.signum() * (((v.abs() + 4.0) / 8.0).floor() * 8.0);
            return (snapf(t * ux) as i32, snapf(t * uy) as i32);
        }
    }
    snap2(support(nib, n))
}

struct Widener<'a> {
    pen: Pen,
    nib: &'a [P16],
}

impl Widener<'_> {
    /// A segment's left side point (as the outline uses it) and the nib
    /// vertex it comes from.
    fn sides(&self, d: P16) -> (P16, P16) {
        let n = (d.1, -d.0);
        let u = support(self.nib, n);
        if self.pen.cap == Cap::Round {
            return (snap2(u), u);
        }
        let flat = if self.pen.size.0 == self.pen.size.1 { flat_measured(self.pen.size.0, d) } else { None };
        (flat.unwrap_or_else(|| flat_from_nib(self.nib, n)), u)
    }

    /// The cap at `a` (start: from its left side round the back to its
    /// right; end: from the right round the front to the left).
    fn cap(&self, a: P16, d: P16, start: bool) -> Vec<P16> {
        let (ls, lu) = self.sides(d);
        let rs = neg(ls);
        match self.pen.cap {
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
                let mut shift = (0, 0);
                if self.pen.cap == Cap::Square {
                    let len = (d.0 as f64).hypot(d.1 as f64);
                    let (rx, ry) = (8.0 * self.pen.size.0 as f64, 8.0 * self.pen.size.1 as f64);
                    shift = (round_even(rx * d.0 as f64 / len), round_even(ry * d.1 as f64 / len));
                    if start {
                        shift = neg(shift);
                    }
                }
                if start {
                    vec![add(add(a, ls), shift), add(add(a, rs), shift)]
                } else {
                    vec![add(add(a, rs), shift), add(add(a, ls), shift)]
                }
            }
        }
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
        if outer {
            let mut out = vec![add(v, a)];
            out.extend(sweep(self.nib, ua, ub, false).into_iter().map(|p| at(v, p)));
            out.push(add(v, b));
            return out;
        }
        let base = [add(v, a), v, add(v, b)];
        let mut out = base.to_vec();
        out.extend(sweep(self.nib, ub, ua, false).into_iter().map(|p| at(v, p)));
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
        let (s1, u1) = self.sides(d1);
        let (s2, u2) = self.sides(d2);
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
        // A round join of a pen whose caps are not round: its sides are
        // the flat ones, not nib vertices, and the arcs go by angle
        // between them (measured, caps1032b-join: 55 more of its corners
        // come out as Windows'). The outer arc: the nib's vertices
        // strictly after the side point a, by decreasing angle, up to the
        // second segment's normal; the inner side goes in to the vertex
        // and out, then back round the vertices strictly between b and a
        // and in and out again.
        if self.pen.join == Join::Round && self.pen.cap != Cap::Round {
            let (n1, n2) = ((d1.1, -d1.0), (d2.1, -d2.0));
            let nb = if right { neg(n2) } else { n1 };
            if outer {
                let mut out = vec![add(v, a)];
                out.extend(between(self.nib, a, nb).into_iter().map(|p| at(v, p)));
                out.push(add(v, b));
                return out;
            }
            let base = [add(v, a), v, add(v, b)];
            let mut out = base.to_vec();
            out.extend(between(self.nib, b, a).into_iter().map(|p| at(v, p)));
            out.extend(base);
            return out;
        }
        if !outer {
            return vec![add(v, a), v, add(v, b)];
        }
        match self.pen.join {
            Join::Round => {
                let arc = if ua == ub { Vec::new() } else { sweep(self.nib, ua, ub, false) };
                let mut out = vec![add(v, a)];
                out.extend(arc.into_iter().map(|p| at(v, p)));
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

/// Where the sides through `p1` along `d1` and `p2` along `d2` meet,
/// rounded, unless the corner's mitre is longer than `limit` widths.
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
    Some((round_even(p1.0 as f64 + t * d1.0 as f64), round_even(p1.1 as f64 + t * d1.1 as f64)))
}

/// The outline of a widened polyline of points in sixteenths: one
/// figure for an open one, two (right side, left side) for a closed
/// one. None when it has no length (no direction to widen across).
pub fn outline(pen: Pen, points: &[P16], closed: bool) -> Option<Vec<Vec<P16>>> {
    outline_trace(pen, &Trace { points: points.to_vec(), dirs: Vec::new(), smooth: Vec::new(), closed })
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
    for (i, &p) in trace.points.iter().enumerate() {
        if pts.last() != Some(&p) {
            if !pts.is_empty() {
                given.push(trace.dirs.get(i - 1).copied().flatten());
            }
            pts.push(p);
            smooth.push(trace.smooth.get(i).copied().unwrap_or(false));
        }
    }
    if closed && pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    } else {
        given.push(None);
    }
    if pts.len() < 2 || (closed && pts.len() < 3) {
        return None;
    }
    let nib = nib(pen.size, pen.radius);
    let w = Widener { pen, nib: &nib };
    let n = pts.len();
    let line = |i: usize| {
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
        for i in (1..n - 1).rev() {
            out.extend(w.join(pts[i], dir(i - 1), dir(i), (line(i - 1), line(i)), false, smooth[i]));
        }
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

/// The pixels of a one-pixel line through points in sixteenths whose
/// ends are not all whole pixels, as Windows draws a cosmetic pen there
/// (#1079): a pixel is lit when a segment leaves its diamond, the
/// points within half a pixel of its centre by |dx| + |dy|, after the
/// segment's start (or from its start on the diamond's right or bottom
/// corner) and no later than its end. The diamond's edges are in but
/// its top left one; a segment running along its top right edge is out.
/// Measured (caps1081-world "line1081", nine lines and a polyline under
/// four scales and 24 fractional translations): 959 of 960 as Windows.
pub fn thin_pixels(points: &[P16]) -> Vec<(i32, i32)> {
    let mut out: Vec<(i32, i32)> = Vec::new();
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a == b {
            continue;
        }
        let (x0, x1) = (a.0.min(b.0).div_euclid(16) - 1, a.0.max(b.0).div_euclid(16) + 2);
        let (y0, y1) = (a.1.min(b.1).div_euclid(16) - 1, a.1.max(b.1).div_euclid(16) + 2);
        for y in y0..=y1 {
            for x in x0..=x1 {
                if leaves_diamond(a, b, (16 * x, 16 * y)) && !out.contains(&(x, y)) {
                    out.push((x, y));
                }
            }
        }
    }
    out
}

/// Whether the segment from `a` to `b` leaves the diamond round `c`
/// (see [`thin_pixels`]).
fn leaves_diamond(a: P16, b: P16, c: P16) -> bool {
    // t as a fraction (numerator, positive denominator).
    let lt = |p: (i64, i64), q: (i64, i64)| p.0 * q.1 < q.0 * p.1;
    let (dx, dy) = ((b.0 - a.0) as i64, (b.1 - a.1) as i64);
    let mut lo: Option<((i64, i64), bool)> = None;
    let mut hi: Option<((i64, i64), bool)> = None;
    for (k, (sx, sy)) in [(1i64, 1i64), (1, -1), (-1, 1), (-1, -1)].into_iter().enumerate() {
        // sx (x - cx) + sy (y - cy) <= 8, the top left edge (k = 3)
        // strictly; along the top right one (k = 1) out.
        let strict = k == 3;
        let base = sx * (a.0 - c.0) as i64 + sy * (a.1 - c.1) as i64;
        let slope = sx * dx + sy * dy;
        if slope == 0 {
            if base > 8 || (base == 8 && (strict || k == 1)) {
                return false;
            }
            continue;
        }
        let t = if slope > 0 { (8 - base, slope) } else { (base - 8, -slope) };
        if slope > 0 {
            if hi.is_none_or(|(h, _)| lt(t, h) || (!lt(h, t) && strict)) {
                hi = Some((t, strict));
            }
        } else if lo.is_none_or(|(l, _)| lt(l, t) || (!lt(t, l) && strict)) {
            lo = Some((t, strict));
        }
    }
    let (Some((h, h_open)), Some((l, l_open))) = (hi, lo) else { return false };
    if lt(h, l) || (!lt(l, h) && (l_open || h_open)) {
        return false;
    }
    let (zero, one) = ((0, 1), (1, 1));
    let corner = (a.0 - c.0, a.1 - c.1) == (8, 0) || (a.0 - c.0, a.1 - c.1) == (0, 8);
    // Leaves after the start (at it from the right or bottom corner),
    // enters before the end and has left by it.
    (lt(zero, h) || (!lt(h, zero) && corner)) && lt(l, one) && !lt(one, h)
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
