//! WidenPath's outline (#315, #325), as Windows makes it: the points
//! taken on Windows (10.0.26100, a GitHub Actions runner; scripts/windows-oracle/widenpath.c, kept in
//! `widen_windows.rs`) show the layout below, which is not Wine's
//! (`PATH_WidenPath` in dlls/win32u/path.c makes two outlines of every
//! figure and leaves inner corners out).
//!
//! - An open figure becomes one closed figure: its start cap (from the
//!   left side's corner to the right side's, "left" being the side of
//!   −n where n = (−dy, dx) is the line's normal), the right side forward
//!   with each corner's join, the end cap, then the left side back. The
//!   start cap's first point is the figure's first; the last point
//!   closes it.
//! - A closed figure becomes two closed figures: the right side forward
//!   from the second vertex's join round to the first's, then the left
//!   side backward from the first vertex's join.
//! - At a corner the side the line turns towards (the inner side, or the
//!   right side of a U-turn, the left of one going straight west or
//!   south) gets the first line's end, the vertex itself and the second
//!   line's start; the other side the two ends with the
//!   mitre's point between them (a mitre longer than the DC's limit times
//!   the width is a bevel), nothing between them (bevel), or an arc
//!   (round). A round join's inner side also gets an arc between the two
//!   ends and the vertex and the second start again. Points of a straight
//!   corner are one point; a repeated point is no corner.
//! - Caps: flat at the end, square half a width past it, round a half
//!   circle.
//! - The outline is worked out in logical units (the pen is as wide as
//!   it was made, in the DC's world and page space, so a scaling mapping
//!   widens it too), then each point goes to device units rounded to the
//!   nearest, halves up.
//! - A geometric pen's dashes are followed (`PenDraw::dash_pattern`: in
//!   widths, each dash a width shorter with round or square caps); each
//!   dash is an open figure of its own, its corners joined, and a dash of
//!   no length still gets its caps. (Only under a transform that turns
//!   or shears: any other dashed pen is widened in sixteenths as Windows
//!   does, `gdipen::fixed::dashes`, #1192.)
//!
//! Lines along the axes and their corners come out as Windows' points
//! exactly. Diagonal lines can be a pixel off: Windows does not round
//! their sides' offsets to the nearest (a side 2.4 out comes out 3 on one
//! side and 2 on the other). Round caps and joins are arcs here with a
//! point every 45 degrees (22.5 when the radius is over 5), which covers
//! the same pixels but not with Windows' points: its arcs are flattened
//! Béziers of its own rounding, and have duplicates that depend on the
//! radius and on the join and cap together.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::f64::consts::{FRAC_PI_4, PI};

use crate::win32::gdipen;

type P = (f64, f64);

/// A pen as WidenPath uses it.
#[derive(Clone, Debug, Default)]
pub struct WidenPen {
    /// The whole style (PS_* with the end cap, join and type).
    pub style: u32,
    /// Logical units, as the pen was made (at least 1).
    pub width: f64,
    /// The DC's mitre limit.
    pub miter: f64,
    /// A geometric pen's dash pattern in logical units, dash first
    /// (empty: solid).
    pub dashes: Vec<u32>,
}

fn add(a: P, b: P) -> P {
    (a.0 + b.0, a.1 + b.1)
}

fn scale(a: P, k: f64) -> P {
    (a.0 * k, a.1 * k)
}

fn unit(a: P, b: P) -> Option<P> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt();
    (len > 1e-9).then(|| (dx / len, dy / len))
}

/// The right side's normal of a direction.
fn normal(d: P) -> P {
    (-d.1, d.0)
}

/// A U-turn after a line going `a` turns with its inner side on the
/// left: for a line going straight west or south (down the screen) only.
fn uturn_left_inner(a: P) -> bool {
    (a.1.abs() < 1e-12 && a.0 < 0.0) || (a.0.abs() < 1e-12 && a.1 > 0.0)
}

struct Widener<'a> {
    pen: &'a WidenPen,
    half: f64,
    endcap: u32,
    join: u32,
}

impl Widener<'_> {
    /// Points of the arc round `c` of radius `half` from angle `from`
    /// turning `sweep` (radians, either way), both ends included.
    fn arc(&self, c: P, from: f64, sweep: f64, out: &mut Vec<P>) {
        let step = if self.half > 5.0 { FRAC_PI_4 / 2.0 } else { FRAC_PI_4 };
        let n = ((sweep.abs() / step) - 1e-9).ceil().max(1.0) as usize;
        for i in 0..=n {
            let a = from + sweep * i as f64 / n as f64;
            out.push((c.0 + self.half * a.cos(), c.1 + self.half * a.sin()));
        }
    }

    /// A cap at `p`, the line going `d` from it (start) or into it (end):
    /// from the left side's point to the right side's at the start, the
    /// other way at the end.
    fn cap(&self, p: P, d: P, start: bool, out: &mut Vec<P>) {
        let n = scale(normal(d), self.half);
        let (from, to) = if start { (scale(n, -1.0), n) } else { (n, scale(n, -1.0)) };
        match self.endcap {
            gdipen::PS_ENDCAP_FLAT => {
                out.push(add(p, from));
                out.push(add(p, to));
            }
            gdipen::PS_ENDCAP_SQUARE => {
                let c = add(p, scale(d, if start { -self.half } else { self.half }));
                out.push(add(c, from));
                out.push(add(c, to));
            }
            _ => {
                // Half a turn round the back (start) or the front (end):
                // −n turned back a quarter is −d, n turned back a quarter
                // is d.
                self.arc(p, from.1.atan2(from.0), -PI, out);
            }
        }
    }

    /// The points of the corner at `v` between a line going `a` and the
    /// next going `b`, on the right side (`right`) or the left, in the
    /// figure's forward direction.
    fn join(&self, v: P, a: P, b: P, right: bool, out: &mut Vec<P>) {
        let sign = if right { 1.0 } else { -1.0 };
        let (na, nb) = (scale(normal(a), sign), scale(normal(b), sign));
        let (e, s) = (add(v, scale(na, self.half)), add(v, scale(nb, self.half)));
        let cross = a.0 * b.1 - a.1 * b.0;
        let dot = a.0 * b.0 + a.1 * b.1;
        if cross.abs() < 1e-12 && dot > 0.0 {
            // Straight on.
            out.push(e);
            return;
        }
        // The right side is the inner one when the line turns right, and
        // on a U-turn but for one going west or south and back, whose
        // left side is (Windows, a U-turn each of 20 ways: #429).
        let inner = if cross.abs() < 1e-12 { right != uturn_left_inner(a) } else { (cross > 0.0) == right };
        let angle = |p: P| (p.1 - v.1).atan2(p.0 - v.0);
        // The turn from one end's angle to the other's, the short way.
        let turn = |from: P, to: P| {
            let mut t = angle(to) - angle(from);
            while t > PI {
                t -= 2.0 * PI;
            }
            while t < -PI {
                t += 2.0 * PI;
            }
            t
        };
        if inner {
            out.extend_from_slice(&[e, v, s]);
            if self.join == gdipen::PS_JOIN_ROUND {
                // A U-turn's inner arc goes round the back, behind the
                // vertex (Windows' uturn_round: through (57,20) for a
                // line from (20,20) to (60,20) and back).
                let t = if cross.abs() < 1e-12 {
                    let back = (-a.1).atan2(-a.0);
                    let mut half = back - angle(s);
                    while half > PI / 2.0 + 1e-9 {
                        half -= 2.0 * PI;
                    }
                    while half < -PI / 2.0 - 1e-9 {
                        half += 2.0 * PI;
                    }
                    2.0 * half
                } else {
                    turn(s, e)
                };
                self.arc(v, angle(s), t, out);
                out.extend_from_slice(&[v, s]);
            }
            return;
        }
        out.push(e);
        match self.join {
            gdipen::PS_JOIN_MITER => {
                // 1/sin(θ/2), θ the angle between the lines, is the
                // mitre's length over the width; 1 + na·nb = 2cos²(φ/2)
                // for the turn φ = π − θ.
                let c = 1.0 + na.0 * nb.0 + na.1 * nb.1;
                if c > 1e-12 && (2.0 / c).sqrt() <= self.pen.miter {
                    out.push(add(v, scale(add(na, nb), self.half / c)));
                }
            }
            gdipen::PS_JOIN_BEVEL => {}
            _ => {
                let t = turn(e, s);
                // A U-turn's outer arc goes round the front.
                let t = if cross.abs() < 1e-12 { if right { -PI } else { PI } } else { t };
                self.arc(v, angle(e), t, out);
            }
        }
        out.push(s);
    }

    /// An open figure's outline: `points` without repeats (two or more,
    /// or one with `direction` for a dash of no length).
    fn open(&self, points: &[P], direction: Option<P>, out: &mut Vec<Vec<P>>) {
        let dirs: Vec<P> = points.windows(2).filter_map(|w| unit(w[0], w[1])).collect();
        let (first, last) = match (dirs.first(), dirs.last(), direction) {
            (Some(&f), Some(&l), _) => (f, l),
            (None, None, Some(d)) => (d, d),
            _ => return,
        };
        let mut o = Vec::new();
        self.cap(points[0], first, true, &mut o);
        for i in 1..points.len() - 1 {
            self.join(points[i], dirs[i - 1], dirs[i], true, &mut o);
        }
        self.cap(*points.last().unwrap(), last, false, &mut o);
        for i in (1..points.len() - 1).rev() {
            let mut j = Vec::new();
            self.join(points[i], dirs[i - 1], dirs[i], false, &mut j);
            o.extend(j.into_iter().rev());
        }
        out.push(o);
    }

    /// A closed figure's two outlines: `points` without repeats, the
    /// last not the first again.
    fn closed(&self, points: &[P], out: &mut Vec<Vec<P>>) {
        let m = points.len();
        if m < 2 {
            return;
        }
        let dirs: Vec<P> = (0..m).filter_map(|i| unit(points[i], points[(i + 1) % m])).collect();
        let mut right = Vec::new();
        for k in (1..m).chain([0]) {
            self.join(points[k], dirs[(k + m - 1) % m], dirs[k], true, &mut right);
        }
        let mut left = Vec::new();
        for k in [0].into_iter().chain((1..m).rev()) {
            let mut j = Vec::new();
            self.join(points[k], dirs[(k + m - 1) % m], dirs[k], false, &mut j);
            left.extend(j.into_iter().rev());
        }
        out.push(right);
        out.push(left);
    }

    /// The dashes of a figure: open figures, each with the direction of
    /// the line it starts on (for one of no length). The pattern starts
    /// at the figure's start with a dash; a dash starting at the very end
    /// is left out.
    fn dashes(&self, points: &[P]) -> Vec<(Vec<P>, P)> {
        let mut cum = vec![0.0];
        for w in points.windows(2) {
            let len = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
            cum.push(cum.last().unwrap() + len);
        }
        let total = *cum.last().unwrap();
        // The point `s` along, and the line it is on.
        let at = |s: f64| {
            let k = (0..points.len() - 1).rfind(|&k| cum[k] <= s && cum[k + 1] > cum[k]).unwrap_or(0);
            let d = unit(points[k], points[k + 1]).unwrap_or((1.0, 0.0));
            (add(points[k], scale(d, s - cum[k])), d)
        };
        let pattern: Vec<f64> = self.pen.dashes.iter().map(|&d| d as f64).collect();
        if pattern.iter().sum::<f64>() <= 0.0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        // An odd pattern goes on with its dashes and gaps swapped.
        let (mut s, mut i, mut on) = (0.0, 0, true);
        while s < total - 1e-9 {
            let (a, b) = (s, (s + pattern[i]).min(total));
            if on {
                let (start, d) = at(a);
                let mut dash = vec![start];
                dash.extend((1..points.len() - 1).filter(|&k| cum[k] > a + 1e-9 && cum[k] < b - 1e-9).map(|k| points[k]));
                dash.push(if b >= total { *points.last().unwrap() } else { at(b).0 });
                out.push((dash, d));
            }
            s += pattern[i];
            i = (i + 1) % pattern.len();
            on = !on;
        }
        out
    }
}

fn dedup(points: &[P]) -> Vec<P> {
    let mut out: Vec<P> = Vec::new();
    for &p in points {
        if out.last().is_none_or(|q| (q.0 - p.0).abs() > 1e-9 || (q.1 - p.1).abs() > 1e-9) {
            out.push(p);
        }
    }
    out
}

/// The outline `pen` paints along `figures` (each with whether it is
/// closed): closed figures of points.
pub fn outline(figures: &[(Vec<P>, bool)], pen: &WidenPen) -> Vec<Vec<P>> {
    let w = Widener { pen, half: pen.width.max(1.0) / 2.0, endcap: pen.style & gdipen::PS_ENDCAP_MASK, join: pen.style & gdipen::PS_JOIN_MASK };
    let mut out = Vec::new();
    for (points, closed) in figures {
        let mut points = dedup(points);
        if *closed && points.len() > 1 && points.first() == points.last() {
            points.pop();
        }
        if points.len() < 2 {
            continue;
        }
        if !pen.dashes.is_empty() {
            let mut all = points.clone();
            if *closed {
                all.push(points[0]);
            }
            for (dash, d) in w.dashes(&all) {
                let dash = dedup(&dash);
                w.open(&dash, Some(d), &mut out);
            }
        } else if *closed {
            w.closed(&points, &mut out);
        } else {
            w.open(&points, None, &mut out);
        }
    }
    out
}
