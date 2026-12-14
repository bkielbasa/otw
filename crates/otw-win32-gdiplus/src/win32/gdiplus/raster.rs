//! Polygons to pixels: a scanline rasterizer that gives each pixel of a
//! box its coverage (0-255) by polygons under the alternate or winding
//! rule. Smoothed, each pixel row is sampled on four sub-scanlines with
//! the spans' ends covering their pixels in part; aliased, a pixel is in
//! when its centre is. Coordinates are pixels with pixel (x, y) the square
//! [x, x+1) × [y, y+1).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::geom::Pt;

/// Sub-scanlines per pixel row when smoothing.
const SUB: usize = 4;

/// Coverage over a box of pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub cov: Vec<u8>,
}

/// A pixel box: left, top, right, bottom (exclusive).
pub type Bounds = (i32, i32, i32, i32);

impl Mask {
    pub fn empty() -> Mask {
        Mask { x: 0, y: 0, w: 0, h: 0, cov: Vec::new() }
    }

    pub fn full(bounds: Bounds) -> Mask {
        let (w, h) = ((bounds.2 - bounds.0).max(0), (bounds.3 - bounds.1).max(0));
        Mask { x: bounds.0, y: bounds.1, w, h, cov: vec![255; w as usize * h as usize] }
    }

    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0 || self.cov.iter().all(|&c| c == 0)
    }

    pub fn bounds(&self) -> Bounds {
        (self.x, self.y, self.x + self.w, self.y + self.h)
    }

    pub fn get(&self, x: i32, y: i32) -> u8 {
        if x < self.x || y < self.y || x >= self.x + self.w || y >= self.y + self.h {
            return 0;
        }
        self.cov[((y - self.y) * self.w + (x - self.x)) as usize]
    }

    /// The coverage combined pixel by pixel with another mask's over the
    /// box `bounds`.
    pub fn combine(&self, other: &Mask, bounds: Bounds, op: impl Fn(u8, u8) -> u8) -> Mask {
        let (w, h) = ((bounds.2 - bounds.0).max(0), (bounds.3 - bounds.1).max(0));
        let mut cov = Vec::with_capacity(w as usize * h as usize);
        for y in bounds.1..bounds.3 {
            for x in bounds.0..bounds.2 {
                cov.push(op(self.get(x, y), other.get(x, y)));
            }
        }
        Mask { x: bounds.0, y: bounds.1, w, h, cov }
    }

    /// Only where `clip` covers too.
    pub fn clipped(&self, clip: &Mask) -> Mask {
        let b = intersect(self.bounds(), clip.bounds());
        self.combine(clip, b, |a, c| ((a as u32 * c as u32 + 127) / 255) as u8)
    }
}

pub fn intersect(a: Bounds, b: Bounds) -> Bounds {
    let (l, t, r, bo) = (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3));
    if r <= l || bo <= t {
        (l, t, l, t)
    } else {
        (l, t, r, bo)
    }
}

pub fn union(a: Bounds, b: Bounds) -> Bounds {
    if a.2 <= a.0 || a.3 <= a.1 {
        return b;
    }
    if b.2 <= b.0 || b.3 <= b.1 {
        return a;
    }
    (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
}

struct Edge {
    y0: f32,
    y1: f32,
    x0: f32,
    slope: f32,
    dir: i32,
}

/// The coverage of `polys` within `limit`.
pub fn fill(polys: &[Vec<Pt>], winding: bool, smooth: bool, limit: Bounds) -> Mask {
    let mut edges: Vec<Edge> = Vec::new();
    let (mut minx, mut miny, mut maxx, mut maxy) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for poly in polys {
        let n = poly.len();
        if n < 2 {
            continue;
        }
        for i in 0..n {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            if !(a.0.is_finite() && a.1.is_finite() && b.0.is_finite() && b.1.is_finite()) {
                continue;
            }
            minx = minx.min(a.0);
            maxx = maxx.max(a.0);
            miny = miny.min(a.1);
            maxy = maxy.max(a.1);
            if a.1 == b.1 {
                continue;
            }
            let (top, bottom, dir) = if a.1 < b.1 { (a, b, 1) } else { (b, a, -1) };
            edges.push(Edge { y0: top.1, y1: bottom.1, x0: top.0, slope: (bottom.0 - top.0) / (bottom.1 - top.1), dir });
        }
    }
    if edges.is_empty() {
        return Mask::empty();
    }
    let bounds = intersect((minx.floor() as i32 - 1, miny.floor() as i32 - 1, maxx.ceil() as i32 + 1, maxy.ceil() as i32 + 1), limit);
    let (w, h) = (bounds.2 - bounds.0, bounds.3 - bounds.1);
    if w <= 0 || h <= 0 {
        return Mask::empty();
    }
    edges.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    let mut cov = vec![0u8; (w * h) as usize];
    let mut acc = vec![0f32; w as usize + 1];
    let mut active: Vec<usize> = Vec::new();
    let mut next = 0;
    let mut crossings: Vec<(f32, i32)> = Vec::new();
    let samples: Vec<f32> = if smooth { (0..SUB).map(|k| (k as f32 + 0.5) / SUB as f32).collect() } else { vec![0.5] };
    let weight = 1.0 / samples.len() as f32;
    let left = bounds.0 as f32;
    for row in 0..h {
        let py = (bounds.1 + row) as f32;
        acc.iter_mut().for_each(|a| *a = 0.0);
        let mut any = false;
        for &offset in &samples {
            let y = py + offset;
            while next < edges.len() && edges[next].y0 <= y {
                active.push(next);
                next += 1;
            }
            active.retain(|&e| edges[e].y1 > y);
            crossings.clear();
            for &e in &active {
                let edge = &edges[e];
                if edge.y0 <= y && y < edge.y1 {
                    crossings.push((edge.x0 + (y - edge.y0) * edge.slope, edge.dir));
                }
            }
            if crossings.is_empty() {
                continue;
            }
            crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut count = 0;
            for i in 0..crossings.len() - 1 {
                count += crossings[i].1;
                let inside = if winding { count != 0 } else { count % 2 != 0 };
                if !inside {
                    continue;
                }
                let (xa, xb) = ((crossings[i].0 - left).max(0.0), (crossings[i + 1].0 - left).min(w as f32));
                if xb <= xa {
                    continue;
                }
                any = true;
                if smooth {
                    span(&mut acc, xa, xb, weight);
                } else {
                    // Pixels whose centres are in [xa, xb).
                    let first = (xa - 0.5).ceil().max(0.0) as usize;
                    let last = (xb - 0.5).ceil().min(w as f32) as usize;
                    for a in acc.iter_mut().take(last).skip(first) {
                        *a = 1.0;
                    }
                }
            }
        }
        if any {
            let out = &mut cov[(row * w) as usize..((row + 1) * w) as usize];
            for (o, a) in out.iter_mut().zip(&acc) {
                *o = (a.min(1.0) * 255.0 + 0.5) as u8;
            }
        }
    }
    Mask { x: bounds.0, y: bounds.1, w, h, cov }
}

/// Add `weight` × the part of each pixel [xa, xb) covers.
fn span(acc: &mut [f32], xa: f32, xb: f32, weight: f32) {
    let (ia, ib) = (xa.floor() as usize, xb.floor() as usize);
    if ia == ib {
        if let Some(a) = acc.get_mut(ia) {
            *a += (xb - xa) * weight;
        }
        return;
    }
    if let Some(a) = acc.get_mut(ia) {
        *a += (ia as f32 + 1.0 - xa) * weight;
    }
    for a in acc.iter_mut().take(ib).skip(ia + 1) {
        *a += weight;
    }
    if let Some(a) = acc.get_mut(ib) {
        *a += (xb - ib as f32) * weight;
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    const ALL: Bounds = (-1000, -1000, 1000, 1000);

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Pt> {
        vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
    }

    #[test]
    fn whole_pixels_are_covered_wholly() {
        let m = fill(&[rect(2.0, 3.0, 6.0, 5.0)], false, true, ALL);
        assert_eq!(m.get(2, 3), 255);
        assert_eq!(m.get(5, 4), 255);
        assert_eq!(m.get(6, 4), 0);
        assert_eq!(m.get(1, 4), 0);
        assert_eq!(m.get(3, 5), 0);
        assert_eq!((0..10).flat_map(|x| (0..10).map(move |y| (x, y))).filter(|&(x, y)| m.get(x, y) > 0).count(), 8);
    }

    #[test]
    fn edges_between_pixels_cover_them_in_part() {
        let m = fill(&[rect(2.5, 3.0, 6.25, 5.0)], false, true, ALL);
        assert_eq!(m.get(2, 3), 128);
        assert_eq!(m.get(6, 3), 64);
        // Aliased: by the centre (2.5 is in, 6.5 is not).
        let a = fill(&[rect(2.5, 3.0, 6.25, 5.0)], false, false, ALL);
        assert_eq!(a.get(2, 3), 255);
        assert_eq!(a.get(6, 3), 0);
        // Half a row: half the sub-scanlines.
        let v = fill(&[rect(0.0, 0.5, 4.0, 2.0)], false, true, ALL);
        assert_eq!(v.get(1, 0), 128);
    }

    #[test]
    fn the_limit_cuts_the_mask() {
        let m = fill(&[rect(0.0, 0.0, 100.0, 100.0)], false, false, (10, 10, 20, 30));
        assert_eq!(m.bounds(), (10, 10, 20, 30));
        assert!(m.cov.iter().all(|&c| c == 255));
        let clip = Mask::full((15, 0, 50, 50));
        let c = m.clipped(&clip);
        assert_eq!(c.bounds(), (15, 10, 20, 30));
    }

    #[test]
    fn overlapping_polygons_follow_the_rule() {
        let polys = [rect(0.0, 0.0, 10.0, 10.0), rect(5.0, 0.0, 15.0, 10.0)];
        let alt = fill(&polys, false, false, ALL);
        assert_eq!(alt.get(7, 5), 0);
        assert_eq!(alt.get(2, 5), 255);
        let wind = fill(&polys, true, false, ALL);
        assert_eq!(wind.get(7, 5), 255);
    }
}
