//! A triangle's fragments a row at a time (#2140): the pixels it covers in
//! a row are one run, found by three divisions rather than by asking every
//! pixel of its box, and their values come out by value (all pixels' first,
//! then all pixels' second), in loops the compiler makes vector
//! instructions of.
//!
//! The arithmetic is `raster_triangle`'s, operation for operation, so each
//! pixel's depth and values are the ones `triangle` hands out, bit for bit
//! (`tests` compares them). A triangle that is clipped, drawn as its edges,
//! offset or multisampled is left to `triangle` ([`Covered::Other`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{plane_distances, to_screen, top_left, Cull, Rect, Setup, Vertex, SUB};

/// The most pixels [`Spans::weigh`] does at a time.
pub const SPAN: usize = 32;

/// 0, 1, 2...: a pixel's distance from a run's first.
const STEPS: [f64; SPAN] = {
    let mut steps = [0.0; SPAN];
    let mut i = 0;
    while i < SPAN {
        steps[i] = i as f64;
        i += 1;
    }
    steps
};

/// Corners this far (in 1/256 pixels) from the window's origin at most:
/// the edge functions are whole numbers a double has exactly.
const FARTHEST: i64 = 1 << 24;

/// What a triangle covers.
pub enum Covered<'a> {
    /// No pixel (culled, empty or outside the clip rectangle).
    Nothing,
    Spans(Spans<'a>),
    /// A triangle `triangle` has to draw.
    Other,
}

/// A triangle ready to be drawn a row at a time.
pub struct Spans<'a> {
    x: [i64; 3],
    y: [i64; 3],
    bias: [i64; 3],
    bounds: Rect,
    inv_area: f64,
    z: [f32; 3],
    inv_w: [f32; 3],
    values: [&'a [f32]; 3],
    flat_values: &'a [f32],
    flat: &'a [bool],
    linear: &'a [bool],
    count: usize,
    pub front: bool,
}

/// How much each corner weighs in the pixels of a run (its first ones,
/// as many as were asked for).
pub struct Weights {
    /// Window depth and 1/w.
    pub z: [f32; SPAN],
    pub inv_w: [f32; SPAN],
    l: [[f32; SPAN]; 3],
    p: [[f32; SPAN]; 3],
    w: [f32; SPAN],
}

impl Default for Weights {
    fn default() -> Self {
        let none = [0.0; SPAN];
        Weights { z: none, inv_w: none, l: [none; 3], p: [none; 3], w: none }
    }
}

const EDGES: [(usize, usize); 3] = [(1, 2), (2, 0), (0, 1)];

impl<'a> Spans<'a> {
    /// The triangle `triangle(setup, vertices, provoking, ..)` draws.
    pub fn of(setup: &'a Setup, vertices: [&'a Vertex; 3], provoking: usize) -> Covered<'a> {
        if setup.cull == Cull::Both {
            return Covered::Nothing;
        }
        if setup.wireframe || setup.samples > 1 || setup.depth_bias != 0.0 || setup.slope_bias != 0.0 {
            return Covered::Other;
        }
        if !vertices.iter().all(|v| plane_distances(setup.convention, &v.position).iter().all(|&d| d >= 0.0)) {
            return Covered::Other;
        }
        let s = vertices.map(|v| to_screen(setup, v.position));
        let fx = |v: f32| (v * SUB).round() as i64;
        let (mut x, mut y) = (s.map(|s| fx(s.x)), s.map(|s| fx(s.y)));
        if x.iter().chain(&y).any(|v| v.abs() > FARTHEST) {
            return Covered::Other;
        }
        let mut order = [0usize, 1, 2];
        let mut area = (x[1] - x[0]) * (y[2] - y[0]) - (y[1] - y[0]) * (x[2] - x[0]);
        if area == 0 {
            return Covered::Nothing;
        }
        let front = (area > 0) != setup.front_ccw;
        match setup.cull {
            Cull::Front if front => return Covered::Nothing,
            Cull::Back if !front => return Covered::Nothing,
            _ => {}
        }
        if area < 0 {
            x.swap(1, 2);
            y.swap(1, 2);
            order.swap(1, 2);
            area = -area;
        }
        let low = |v: [i64; 3]| (v[0].min(v[1]).min(v[2]) >> 8) as i32;
        let high = |v: [i64; 3]| ((v[0].max(v[1]).max(v[2]) + 255) >> 8) as i32 + 1;
        let bounds = Rect::new(low(x), low(y), high(x), high(y)).intersect(&setup.clip);
        if bounds.is_empty() {
            return Covered::Nothing;
        }
        let values = order.map(|i| vertices[i].values.as_slice());
        Covered::Spans(Spans {
            x,
            y,
            bias: EDGES.map(|(a, b)| if top_left(x[a], y[a], x[b], y[b]) { 0 } else { -1 }),
            bounds,
            inv_area: 1.0 / area as f64,
            z: order.map(|i| s[i].z),
            inv_w: order.map(|i| s[i].inv_w),
            count: values[0].len().min(values[1].len()).min(values[2].len()),
            values,
            flat_values: &vertices[provoking.min(2)].values,
            flat: &setup.flat,
            linear: &setup.linear,
            front,
        })
    }

    /// The rows it may have pixels in: `y0..y1`.
    pub fn rows(&self) -> (i32, i32) {
        (self.bounds.y0, self.bounds.y1)
    }

    /// Edge `i`'s function at pixel (px, py)'s centre, and its change a
    /// pixel to the right.
    #[inline]
    fn edge(&self, i: usize, px: i32, py: i32) -> (i64, i64) {
        let ((a, b), x, y) = (EDGES[i], &self.x, &self.y);
        let (cx, cy) = (i64::from(px) * 256 + 128, i64::from(py) * 256 + 128);
        ((x[b] - x[a]) * (cy - y[a]) - (y[b] - y[a]) * (cx - x[a]), -(y[b] - y[a]) * 256)
    }

    /// The pixels it covers in row `py`: `x0..x1` (none: `x0 >= x1`).
    pub fn row(&self, py: i32) -> (i32, i32) {
        let width = i64::from(self.bounds.x1) - i64::from(self.bounds.x0);
        // The pixels k from the box's left where e + k * step + bias >= 0,
        // for the three edges.
        let (mut first, mut end) = (0i64, width);
        for i in 0..3 {
            let (e, step) = self.edge(i, self.bounds.x0, py);
            let e = e + self.bias[i];
            if step > 0 {
                first = first.max((-e).div_euclid(step) + i64::from((-e).rem_euclid(step) != 0));
            } else if step < 0 {
                end = end.min(e.div_euclid(-step) + 1);
            } else if e < 0 {
                return (0, 0);
            }
        }
        if first >= end {
            return (0, 0);
        }
        ((i64::from(self.bounds.x0) + first) as i32, (i64::from(self.bounds.x0) + end) as i32)
    }

    /// The corners' weights in the `n` (at most [`SPAN`]) pixels from
    /// (px, py) on, all of them covered.
    #[inline]
    pub fn weigh(&self, px: i32, py: i32, n: usize, out: &mut Weights) {
        let n = n.min(SPAN);
        for i in 0..3 {
            let (e, step) = self.edge(i, px, py);
            let (e, step) = (e as f64, step as f64);
            // (Whole numbers a double has: the sum is the edge function.)
            for (l, k) in out.l[i][..n].iter_mut().zip(&STEPS) {
                *l = ((e + step * k) * self.inv_area) as f32;
            }
        }
        let [l0, l1, l2] = &out.l;
        let [p0, p1, p2] = &mut out.p;
        for k in 0..n {
            out.z[k] = l0[k] * self.z[0] + l1[k] * self.z[1] + l2[k] * self.z[2];
            (p0[k], p1[k], p2[k]) = (l0[k] * self.inv_w[0], l1[k] * self.inv_w[1], l2[k] * self.inv_w[2]);
            let inv_w = p0[k] + p1[k] + p2[k];
            out.inv_w[k] = inv_w;
            out.w[k] = if inv_w != 0.0 { 1.0 / inv_w } else { 0.0 };
        }
    }

    /// Value `i` in the pixels `weights` is of, into `out` (bits; as many
    /// as it has, at most those weighed): 0 past the vertices' values.
    #[inline]
    pub fn value(&self, i: usize, weights: &Weights, out: &mut [u32]) {
        if i >= self.count {
            out.fill(0);
            return;
        }
        if self.flat.get(i).copied().unwrap_or(false) {
            out.fill(self.flat_values.get(i).copied().unwrap_or(0.0).to_bits());
            return;
        }
        let v = [self.values[0][i], self.values[1][i], self.values[2][i]];
        let n = out.len().min(SPAN);
        let out = &mut out[..n];
        if self.linear.get(i).copied().unwrap_or(false) {
            let [a, b, c] = &weights.l;
            for k in 0..n {
                out[k] = (a[k] * v[0] + b[k] * v[1] + c[k] * v[2]).to_bits();
            }
        } else {
            let ([a, b, c], w) = (&weights.p, &weights.w);
            for k in 0..n {
                out[k] = ((a[k] * v[0] + b[k] * v[1] + c[k] * v[2]) * w[k]).to_bits();
            }
        }
    }
}

#[cfg(test)]
mod tests;
