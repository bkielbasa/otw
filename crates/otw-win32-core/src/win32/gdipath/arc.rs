//! How Windows builds the Béziers of an arc (#1193), as measured on
//! Windows (`caps1032.c` round `arc1193`, run 50862794174, Server 2025
//! and 2022 the same; kept as testdata/caps1193-arc-windows.txt): Arc of
//! circles and 2:1 ellipses 16, 256 and 4000 pixels in radius between
//! radials at many angles, and AngleArc of the same circles. The large
//! radii show Windows' numbers to five digits, and they are not exact
//! trigonometry:
//!
//! - A radial's angle is an arctangent from a table: the radial's
//!   quadrant from the signs of its coordinates (a zero counts as
//!   positive), and inside it the angle of the smaller coordinate over
//!   the larger from 32 equal steps of the arctangent on [0, 1], read
//!   linearly between them (reflected for angles past the diagonal).
//! - A point at an angle is read from a table of the unit circle at 32
//!   equal steps a quadrant, linearly between them: it lies on the chord,
//!   up to 3e-4 of the radius inside the ellipse.
//! - The arc is one Bézier per quadrant it crosses. Each Bézier's control
//!   points lie on the lines from its ends to the point X where the lines
//!   `X · p0 = 1` and `X · p3 = 1` cross (the tangents, for points on the
//!   circle), at k = 4/3 · c / (1 + c) of the way, c the cosine of half
//!   its sweep from the same table.
//! - An arc sweeping less than 3 degrees has its points from exact
//!   cosines and sines.
//! - Angles run counterclockwise in a frame whose y axis points up for an
//!   arc drawn counterclockwise on the screen and down for one drawn
//!   clockwise; a radial on an axis is placed by the signs rule, so an
//!   arc starting straight up (counterclockwise) or ending straight right
//!   or down begins or ends with a Bézier of no length.
//! - AngleArc takes its angles as they are (no arctangent): a sweep under
//!   a quarter turn is one Bézier, a longer one a Bézier per quadrant.
//!
//! The quarters strictly inside an arc have an Ellipse's control points
//! (`Snap::Fixed`); the other parts every point to the nearest sixteenth.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::f64::consts::{FRAC_PI_2, PI};

/// The tables' step: 32 to a quadrant.
const STEPS: f64 = 32.0;
const STEP: f64 = FRAC_PI_2 / STEPS;
/// Arcs sweeping less than this have exact points (measured between 2.89
/// and 3.03 degrees).
const SMALL: f64 = 3.0 * PI / 180.0;

type U = (f64, f64);

/// The arctangent of `t` in [0, 1] from Windows' table.
fn atan_table(t: f64) -> f64 {
    let j = ((t * STEPS) as i64).clamp(0, STEPS as i64 - 1) as f64;
    let s = t * STEPS - j;
    (1.0 - s) * (j / STEPS).atan() + s * ((j + 1.0) / STEPS).atan()
}

/// A radial's quadrant and angle in [0, 2pi) (counterclockwise, y up).
fn radial_angle(x: f64, y: f64) -> (i64, f64) {
    let (q, u, v) = match (x >= 0.0, y >= 0.0) {
        (true, true) => (0, x, y),
        (false, true) => (1, y, -x),
        (false, false) => (2, -x, -y),
        (true, false) => (3, -y, x),
    };
    let r = if u == 0.0 && v == 0.0 {
        0.0
    } else if v <= u {
        atan_table(v / u)
    } else {
        FRAC_PI_2 - atan_table(u / v)
    };
    (q, q as f64 * FRAC_PI_2 + r)
}

/// The unit circle's point at angle `a`: from the table, or exact.
fn unit(a: f64, table: bool) -> U {
    if !table {
        return (a.cos(), a.sin());
    }
    let i = (a / STEP).floor();
    let f = a / STEP - i;
    let (a0, a1) = (i * STEP, (i + 1.0) * STEP);
    ((1.0 - f) * a0.cos() + f * a1.cos(), (1.0 - f) * a0.sin() + f * a1.sin())
}

/// One Bézier from angle `a0` to `a1` (a quarter turn at most).
fn piece(a0: f64, a1: f64, table: bool) -> [U; 4] {
    let (p0, p3) = (unit(a0, table), unit(a1, table));
    let det = p0.0 * p3.1 - p0.1 * p3.0;
    if det.abs() < 1e-12 {
        return [p0, p0, p3, p3];
    }
    let x = ((p3.1 - p0.1) / det, (p0.0 - p3.0) / det);
    let half = ((a1 - a0) / 2.0).abs();
    let c = if table { unit(half, true).0 } else { half.cos() };
    let k = 4.0 / 3.0 * c / (1.0 + c);
    let toward = |p: U| (p.0 + k * (x.0 - p.0), p.1 + k * (x.1 - p.1));
    [p0, toward(p0), toward(p3), p3]
}

/// An arc's Béziers on the unit circle, in its frame (counterclockwise,
/// y up), and which are quarters strictly inside it.
#[derive(Debug, PartialEq)]
pub(super) struct UnitArc {
    pub pieces: Vec<[U; 4]>,
    pub inner: Vec<bool>,
}

fn quadrants(q0: i64, a0: f64, q1: i64, a1: f64) -> UnitArc {
    let table = a1 - a0 >= SMALL;
    let mut arc = UnitArc { pieces: Vec::new(), inner: Vec::new() };
    let (mut q, mut from) = (q0, a0);
    loop {
        let to = if q == q1 { a1 } else { (q + 1) as f64 * FRAC_PI_2 };
        arc.pieces.push(piece(from, to, table));
        arc.inner.push(q != q0 && q != q1);
        if q == q1 {
            return arc;
        }
        q += 1;
        from = q as f64 * FRAC_PI_2;
    }
}

/// Arc, ArcTo, Chord and Pie: the arc from the radial through `start` to
/// the one through `end`, both relative to the ellipse's box (its centre
/// at 0, its half sizes 1), in the arc's frame. The same radial twice is
/// the whole ellipse.
pub(super) fn between_radials(start: U, end: U) -> UnitArc {
    let (q0, a0) = radial_angle(start.0, start.1);
    let (mut q1, mut a1) = radial_angle(end.0, end.1);
    if q1 < q0 || (q1 == q0 && a1 <= a0) {
        q1 += 4;
        a1 += 2.0 * PI;
    }
    quadrants(q0, a0, q1, a1)
}

/// AngleArc from `start` sweeping `sweep` degrees, in its frame (the
/// sweep's sign is the frame's: y up for a sweep that is not negative).
pub(super) fn from_angles(start: f64, sweep: f64) -> UnitArc {
    let (start, sweep) = if sweep < 0.0 { (-start, -sweep) } else { (start, sweep) };
    let (a0, sweep) = (start.to_radians().rem_euclid(2.0 * PI), sweep.to_radians());
    let a1 = a0 + sweep;
    if sweep < FRAC_PI_2 {
        return UnitArc { pieces: vec![piece(a0, a1, sweep >= SMALL)], inner: vec![false] };
    }
    quadrants((a0 / FRAC_PI_2).floor() as i64, a0, (a1 / FRAC_PI_2).floor() as i64, a1)
}

#[cfg(test)]
mod tests;
