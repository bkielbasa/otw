//! CFF contours as the rest of the font code takes outlines: points with
//! an on-curve flag, the off-curve ones the control points of quadratic
//! Béziers, clockwise where a TrueType outline is. Each cubic is cut into
//! as many quadratics as keep them within a twentieth of a font unit of
//! it. And a glyph's box: the extremes of its curves, not of their
//! control points.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{Contour, Point, Segment};

/// How far a quadratic may lie from the cubic it stands for, font units.
const TOLERANCE: f32 = 0.05;

fn mid(a: Point, b: Point, t: f32) -> Point {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

/// The part of the cubic from `t0` to `t1`.
fn part(c: [Point; 4], t0: f32, t1: f32) -> [Point; 4] {
    // The cubic's point and its derivative's third at `t`.
    let at = |t: f32| {
        let (ab, bc, cd) = (mid(c[0], c[1], t), mid(c[1], c[2], t), mid(c[2], c[3], t));
        let (abc, bcd) = (mid(ab, bc, t), mid(bc, cd, t));
        (mid(abc, bcd, t), (bcd.0 - abc.0, bcd.1 - abc.1))
    };
    let ((p0, d0), (p3, d3)) = (at(t0), at(t1));
    let h = t1 - t0;
    [p0, (p0.0 + d0.0 * h, p0.1 + d0.1 * h), (p3.0 - d3.0 * h, p3.1 - d3.1 * h), p3]
}

/// The contours as points with on-curve flags, each turned the other way
/// round (a CFF outline is filled to the left of its outer contours, a
/// TrueType one to the right).
pub(super) fn quadratic(contours: &[Contour]) -> Vec<Vec<(f32, f32, bool)>> {
    let mut out = Vec::with_capacity(contours.len());
    for contour in contours {
        let mut points = vec![(contour.start.0, contour.start.1, true)];
        let mut from = contour.start;
        for segment in &contour.segments {
            match *segment {
                Segment::Line(p) => {
                    if p != from {
                        points.push((p.0, p.1, true));
                    }
                    from = p;
                }
                Segment::Cubic(a, b, p) => {
                    // A quadratic with the control point (3(a + b) - from - p) / 4
                    // is furthest from its cubic by √3/36 of this, and a
                    // cubic cut in n by that over n cubed.
                    let (ex, ey) = (p.0 - 3.0 * b.0 + 3.0 * a.0 - from.0, p.1 - 3.0 * b.1 + 3.0 * a.1 - from.1);
                    let error = (ex * ex + ey * ey).sqrt() * 0.0481;
                    let mut pieces = 1usize;
                    while pieces < 16 && error > TOLERANCE * (pieces * pieces * pieces) as f32 {
                        pieces += 1;
                    }
                    for i in 0..pieces {
                        let c = if pieces == 1 { [from, a, b, p] } else { part([from, a, b, p], i as f32 / pieces as f32, (i + 1) as f32 / pieces as f32) };
                        let end = if i + 1 == pieces { p } else { c[3] };
                        points.push(((3.0 * (c[1].0 + c[2].0) - c[0].0 - end.0) / 4.0, (3.0 * (c[1].1 + c[2].1) - c[0].1 - end.1) / 4.0, false));
                        points.push((end.0, end.1, true));
                    }
                    from = p;
                }
            }
        }
        // The contour closes itself: its start is not said twice.
        if points.len() > 1 && points.last().is_some_and(|l| l.2 && (l.0, l.1) == contour.start) {
            points.pop();
        }
        if points.len() > 1 {
            points.reverse();
            out.push(points);
        }
    }
    out
}

/// The box of the contours' lines and curves (x min, y min, x max, y
/// max); None for no contours.
pub(super) fn bounds(contours: &[Contour]) -> Option<(f32, f32, f32, f32)> {
    let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    let mut add = |p: Point| b = (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1));
    for contour in contours {
        add(contour.start);
        let mut from = contour.start;
        for segment in &contour.segments {
            match *segment {
                Segment::Line(p) => {
                    add(p);
                    from = p;
                }
                Segment::Cubic(c1, c2, p) => {
                    add(p);
                    // Where the curve turns back along x or y: the roots
                    // of its derivative, a t² + b t + c, between the ends.
                    for axis in 0..2 {
                        let v = |q: Point| if axis == 0 { q.0 } else { q.1 };
                        let (d1, d2, d3) = (v(c1) - v(from), v(c2) - v(c1), v(p) - v(c2));
                        let (a, b, c) = (d1 - 2.0 * d2 + d3, 2.0 * (d2 - d1), d1);
                        let mut roots = [f32::NAN; 2];
                        if a.abs() < 1e-6 {
                            if b.abs() > 1e-6 {
                                roots[0] = -c / b;
                            }
                        } else {
                            let disc = b * b - 4.0 * a * c;
                            if disc >= 0.0 {
                                let root = disc.sqrt();
                                roots = [(-b + root) / (2.0 * a), (-b - root) / (2.0 * a)];
                            }
                        }
                        for t in roots {
                            if t > 0.0 && t < 1.0 {
                                add(part([from, c1, c2, p], 0.0, t)[3]);
                            }
                        }
                    }
                    from = p;
                }
            }
        }
    }
    (b.0 <= b.2).then_some(b)
}
