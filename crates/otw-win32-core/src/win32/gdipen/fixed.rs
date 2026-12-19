//! Wide lines as Windows builds them (#1032): an outline in 28.4 fixed
//! point (sixteenths of a pixel), filled by the pixel-corner rule.
//!
//! Measured on Windows (scripts/windows-oracle/caps1032.c, the
//! `caps1032` and `caps1032b` rounds): a wide pen draws exactly what
//! FillPath of WidenPath of the same figure fills, and GetPath of the
//! widened path shows the outline in sixteenths:
//!
//! - The pen is a convex, centrally symmetric polygon (its "nib"): a
//!   diamond for one pixel, small measured polygons up to six, a
//!   circle-like polygon of 8 or 16 vertices from seven. They are kept in
//!   [`tables`]; wider pens and elliptical ones get a polygon of the same
//!   kind made here.
//! - A round cap at A for a line in direction d: the nib's vertex L
//!   furthest to the line's left (n = (dy, -dx); ties to the largest x,
//!   then y), R = -L. The outline starts at A + L snapped to the nearest
//!   half pixel (ties away from zero), runs through the nib's vertices
//!   round the back, each "pulled" a sixteenth towards A, to A + R
//!   snapped; the end cap is its mirror at B.
//! - A flat cap's side points are half-pixel points on a staircase that
//!   follows the direction; they are measured for the widths
//!   [`tables::FLAT_SIDES`] has, and taken where the normal leaves the
//!   nib for others. A square cap is the flat one moved out by
//!   round(r * d / |d|).
//! - Joins: on the inner side of a turn the outline goes in to the
//!   vertex and out again (e, v, s); on the outer side a round join
//!   runs over the nib's vertices between the two sides (pulled), a
//!   bevel cuts straight across, a mitre adds the sides' meeting point
//!   (rounded) within the DC's mitre limit.
//! - Filling: nonzero winding; pixel (X, Y) is in when its top left
//!   corner (16X, 16Y) is, the span on a row from the first crossing
//!   to the next where the winding is 0 again, half-open.
//!
//! With these, all 240 lines of the first round, every polyline join
//! of `caps1032b-join` (pen, mitre, bevel and square; flat caps with
//! round joins differ in where their inner arc goes, which the pixels
//! do not show in 81 of 84), and every round and flat cap of the fan
//! of directions come out as Windows' (tests.rs).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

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
/// height: they differ under an anisotropic mapping), caps, join and
/// the DC's mitre limit.
#[derive(Clone, Copy, Debug)]
pub struct Pen {
    pub size: (i32, i32),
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

/// The pen's nib, its vertices in sixteenths by increasing angle.
pub fn nib(size: (i32, i32)) -> Vec<P16> {
    let (w, h) = (size.0.max(1), size.1.max(1));
    let half: Vec<P16> = if w == h && w as usize <= tables::NIBS.len() {
        tables::NIBS[w as usize - 1].iter().map(|&(x, y)| (x as i32, y as i32)).collect()
    } else if (w, h) == (2, 3) {
        vec![(16, 0), (11, -17), (0, -24), (-11, -17)]
    } else if (w, h) == (3, 2) {
        vec![(24, 0), (0, -16)]
    } else {
        // A wider or elliptical pen: 16 vertices round the ellipse of
        // its radii, as the measured circles from 12 pixels are made.
        let (rx, ry) = (8.0 * w as f64, 8.0 * h as f64);
        (0..8)
            .map(|k| {
                let a = -(k as f64) * core::f64::consts::PI / 8.0;
                ((rx * a.cos()).round() as i32, (ry * a.sin()).round() as i32)
            })
            .collect()
    };
    let mut all: Vec<P16> = half.iter().copied().chain(half.iter().map(|&p| neg(p))).collect();
    all.sort_by(|a, b| angle(*a).partial_cmp(&angle(*b)).unwrap_or(core::cmp::Ordering::Equal));
    all.dedup();
    all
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
                let back: Vec<P16> = if sum(&a1) <= sum(&a2) { a1 } else { a2 }.into_iter().map(pull).collect();
                let mut out = Vec::with_capacity(back.len() + 2);
                if start {
                    out.push(add(a, ls));
                    out.extend(back.iter().map(|&p| add(a, p)));
                    out.push(add(a, rs));
                } else {
                    out.push(add(a, rs));
                    out.extend(back.iter().map(|&p| add(a, neg(p))));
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

    /// The corner at `v` between directions `d1` and `d2`, on the right
    /// side (going forward) or the left (going back).
    fn join(&self, v: P16, d1: P16, d2: P16, right: bool) -> Vec<P16> {
        let (s1, u1) = self.sides(d1);
        let (s2, u2) = self.sides(d2);
        let c = cross(d1, d2);
        let right_turn = c > 0 || (c == 0 && dot(d1, d2) < 0);
        let (a, b, ua, ub, outer, da, db) = if right { (neg(s1), neg(s2), neg(u1), neg(u2), c < 0, d1, d2) } else { (s2, s1, u2, u1, right_turn, d2, d1) };
        if a == b {
            return vec![add(v, a)];
        }
        if !outer {
            return vec![add(v, a), v, add(v, b)];
        }
        match self.pen.join {
            Join::Round => {
                let arc = if ua == ub { Vec::new() } else { sweep(self.nib, ua, ub, false) };
                let mut out = vec![add(v, a)];
                out.extend(arc.into_iter().map(|p| add(v, pull(p))));
                out.push(add(v, b));
                out
            }
            Join::Bevel => vec![add(v, a), add(v, b)],
            Join::Miter => match miter(add(v, a), da, add(v, b), db, d1, d2, self.pen.miter) {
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
    let mut pts: Vec<P16> = Vec::with_capacity(points.len());
    for &p in points {
        if pts.last() != Some(&p) {
            pts.push(p);
        }
    }
    if closed && pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    }
    if pts.len() < 2 || (closed && pts.len() < 3) {
        return None;
    }
    let nib = nib(pen.size);
    let w = Widener { pen, nib: &nib };
    let n = pts.len();
    let dir = |i: usize| {
        let (a, b) = (pts[i % n], pts[(i + 1) % n]);
        (b.0 - a.0, b.1 - a.1)
    };
    if !closed {
        let mut out = w.cap(pts[0], dir(0), true);
        for i in 1..n - 1 {
            out.extend(w.join(pts[i], dir(i - 1), dir(i), true));
        }
        out.extend(w.cap(pts[n - 1], dir(n - 2), false));
        for i in (1..n - 1).rev() {
            out.extend(w.join(pts[i], dir(i - 1), dir(i), false));
        }
        return Some(vec![out]);
    }
    let prev = |k: usize| dir((k + n - 1) % n);
    let mut right = Vec::new();
    for k in (1..n).chain(core::iter::once(0)) {
        right.extend(w.join(pts[k], prev(k), dir(k), true));
    }
    let mut left = Vec::new();
    for k in core::iter::once(0).chain((1..n).rev()) {
        left.extend(w.join(pts[k], prev(k), dir(k), false));
    }
    Some(vec![right, left])
}

/// The pixels of figures in sixteenths, nonzero winding, a pixel in
/// when its top left corner is: spans `(y, x0, x1)`, each row's in
/// order.
pub fn fill(figures: &[Vec<P16>]) -> Vec<(i32, i32, i32)> {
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
                    crossings.push((ceil_div(num, dy * 16) as i32, dir));
                }
            }
        }
        crossings.sort_unstable();
        let mut winding = 0;
        let mut start = 0;
        for &(x, d) in &crossings {
            let next = winding + d;
            if winding == 0 && next != 0 {
                start = x;
            } else if winding != 0 && next == 0 && x > start {
                match spans.last_mut() {
                    Some((ly, _, lx1)) if *ly == y && *lx1 >= start => *lx1 = (*lx1).max(x),
                    _ => spans.push((y, start, x)),
                }
            }
            winding = next;
        }
    }
    spans
}

#[cfg(test)]
mod tests;
