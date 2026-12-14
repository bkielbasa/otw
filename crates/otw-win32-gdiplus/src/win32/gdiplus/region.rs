//! GDI+'s regions: rectangles and paths combined (intersect, union, xor,
//! exclude, complement), kept as the tree of operations GDI+ keeps, so
//! that transforming one transforms its shapes; tested point by point and
//! rasterized (aliased, as GDI+ clips) into masks.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::geom::{polygons_contain, Matrix, Path, Pt, RectF, IDENTITY};
use super::raster::{self, Bounds, Mask};

/// CombineMode.
pub const REPLACE: u32 = 0;
pub const INTERSECT: u32 = 1;
pub const UNION: u32 = 2;
pub const XOR: u32 = 3;
pub const EXCLUDE: u32 = 4;
pub const COMPLEMENT: u32 = 5;

/// The largest region GDI+ gives bounds for (an infinite one's).
pub const INFINITE_BOUNDS: RectF = RectF { x: -4_194_304.0, y: -4_194_304.0, w: 8_388_608.0, h: 8_388_608.0 };

#[derive(Clone, Debug, PartialEq)]
pub enum Region {
    Empty,
    Infinite,
    Rect(RectF),
    Path(Path),
    Op(u32, Box<Region>, Box<Region>),
}

impl Region {
    pub fn combine(self, mode: u32, other: Region) -> Option<Region> {
        Some(match mode {
            REPLACE => other,
            INTERSECT | UNION | XOR | EXCLUDE | COMPLEMENT => {
                // What the operation is with an empty or infinite side.
                match (mode, &self, &other) {
                    (INTERSECT, Region::Infinite, _) | (UNION, Region::Empty, _) | (XOR, Region::Empty, _) | (COMPLEMENT, Region::Empty, _) => other,
                    (INTERSECT, _, Region::Infinite) | (UNION, _, Region::Empty) | (XOR, _, Region::Empty) | (EXCLUDE, _, Region::Empty) => self,
                    (INTERSECT, Region::Empty, _) | (INTERSECT, _, Region::Empty) | (EXCLUDE, Region::Empty, _) | (EXCLUDE, _, Region::Infinite) | (COMPLEMENT, _, Region::Empty) | (COMPLEMENT, Region::Infinite, _) => Region::Empty,
                    (UNION, Region::Infinite, _) | (UNION, _, Region::Infinite) => Region::Infinite,
                    (INTERSECT, Region::Rect(a), Region::Rect(b)) => {
                        let r = a.intersect(b);
                        if r.is_empty() {
                            Region::Empty
                        } else {
                            Region::Rect(r)
                        }
                    }
                    _ => Region::Op(mode, Box::new(self), Box::new(other)),
                }
            }
            _ => return None,
        })
    }

    pub fn transform(&mut self, m: &Matrix) {
        match self {
            Region::Rect(r) => {
                if m.is_axis_aligned() {
                    let a = m.apply((r.x, r.y));
                    let b = m.apply((r.right(), r.bottom()));
                    *r = RectF::bounding([a, b]);
                } else {
                    let mut path = Path::new(false);
                    path.add_rectangle(*r);
                    path.transform(m);
                    *self = Region::Path(path);
                }
            }
            Region::Path(p) => p.transform(m),
            Region::Op(_, a, b) => {
                a.transform(m);
                b.transform(m);
            }
            Region::Empty | Region::Infinite => {}
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        self.transform(&Matrix::translate(dx, dy));
    }

    pub fn contains(&self, p: Pt) -> bool {
        match self {
            Region::Empty => false,
            Region::Infinite => true,
            Region::Rect(r) => p.0 >= r.x && p.0 < r.right() && p.1 >= r.y && p.1 < r.bottom(),
            Region::Path(path) => {
                let polys: Vec<Vec<Pt>> = path.flatten(&IDENTITY, 0.25).into_iter().map(|(p, _)| p).collect();
                polygons_contain(&polys, path.winding, p)
            }
            Region::Op(mode, a, b) => {
                let (x, y) = (a.contains(p), b.contains(p));
                match *mode {
                    INTERSECT => x && y,
                    UNION => x || y,
                    XOR => x != y,
                    EXCLUDE => x && !y,
                    COMPLEMENT => y && !x,
                    _ => y,
                }
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Region::Empty => true,
            Region::Rect(r) => r.is_empty(),
            Region::Path(p) => p.bounds(&IDENTITY).is_empty(),
            Region::Infinite => false,
            Region::Op(..) => {
                let b = self.bounds();
                b.is_empty() || {
                    let limit = rect_bounds(b);
                    // Big regions: sampled coarsely.
                    let area = (limit.2 - limit.0) as i64 * (limit.3 - limit.1) as i64;
                    area <= 4_000_000 && self.mask(&IDENTITY, limit).is_empty()
                }
            }
        }
    }

    pub fn is_infinite(&self) -> bool {
        matches!(self, Region::Infinite)
    }

    /// Bounds (GDI+'s for an infinite region are its huge square).
    pub fn bounds(&self) -> RectF {
        match self {
            Region::Empty => RectF::default(),
            Region::Infinite => INFINITE_BOUNDS,
            Region::Rect(r) => *r,
            Region::Path(p) => p.bounds(&IDENTITY),
            Region::Op(mode, a, b) => match *mode {
                INTERSECT => a.bounds().intersect(&b.bounds()),
                EXCLUDE => a.bounds(),
                COMPLEMENT => b.bounds(),
                _ => a.bounds().union(&b.bounds()),
            },
        }
    }

    /// Which pixels (centres) the region holds through `m`, within `limit`.
    pub fn mask(&self, m: &Matrix, limit: Bounds) -> Mask {
        match self {
            Region::Empty => Mask::empty(),
            Region::Infinite => Mask::full(limit),
            Region::Rect(r) => {
                let mut path = Path::new(false);
                path.add_rectangle(*r);
                region_fill(&path, m, limit)
            }
            Region::Path(p) => region_fill(p, m, limit),
            Region::Op(mode, a, b) => {
                let (ma, mb) = (a.mask(m, limit), b.mask(m, limit));
                let bounds = match *mode {
                    INTERSECT => raster::intersect(ma.bounds(), mb.bounds()),
                    EXCLUDE => ma.bounds(),
                    COMPLEMENT => mb.bounds(),
                    _ => raster::union(ma.bounds(), mb.bounds()),
                };
                let op = *mode;
                ma.combine(&mb, bounds, move |x, y| {
                    let (x, y) = (x >= 128, y >= 128);
                    let inside = match op {
                        INTERSECT => x && y,
                        UNION => x || y,
                        XOR => x != y,
                        EXCLUDE => x && !y,
                        COMPLEMENT => y && !x,
                        _ => y,
                    };
                    if inside {
                        255
                    } else {
                        0
                    }
                })
            }
        }
    }

    /// The rectangles of the region's pixels (GetRegionScans), through `m`.
    pub fn scans(&self, m: &Matrix) -> Vec<(i32, i32, i32, i32)> {
        let b = self.bounds();
        let limit = if self.is_infinite() { (-4_194_304, -4_194_304, 4_194_304, 4_194_304) } else { rect_bounds(transformed_bounds(&b, m)) };
        if self.is_infinite() {
            return vec![limit];
        }
        let mask = self.mask(m, limit);
        let mut out: Vec<(i32, i32, i32, i32)> = Vec::new();
        for row in 0..mask.h {
            let y = mask.y + row;
            let mut x = 0;
            let mut spans = Vec::new();
            while x < mask.w {
                if mask.cov[(row * mask.w + x) as usize] >= 128 {
                    let start = x;
                    while x < mask.w && mask.cov[(row * mask.w + x) as usize] >= 128 {
                        x += 1;
                    }
                    spans.push((mask.x + start, mask.x + x));
                } else {
                    x += 1;
                }
            }
            // Rows with the same spans as the row above grow those boxes.
            let prev: Vec<usize> = out.iter().enumerate().filter(|(_, r)| r.3 == y).map(|(i, _)| i).collect();
            let same = prev.len() == spans.len() && prev.iter().zip(&spans).all(|(&i, s)| out[i].0 == s.0 && out[i].2 == s.1);
            if same {
                for i in prev {
                    out[i].3 += 1;
                }
            } else {
                out.extend(spans.into_iter().map(|(a, b)| (a, y, b, y + 1)));
            }
        }
        out
    }
}

fn region_fill(path: &Path, m: &Matrix, limit: Bounds) -> Mask {
    let polys: Vec<Vec<Pt>> = path.flatten(m, 0.25).into_iter().map(|(p, _)| p).collect();
    raster::fill(&polys, path.winding, false, limit)
}

pub fn transformed_bounds(r: &RectF, m: &Matrix) -> RectF {
    RectF::bounding(r.corners().into_iter().map(|p| m.apply(p)))
}

/// The pixel box holding a rectangle.
/// A scale that brings `r` down to no more than `area` pixels (none when
/// it already is), and the pixel bounds it scales `r` to.
pub fn sampled(r: RectF, area: f32) -> (Matrix, Bounds) {
    let full = r.w.max(0.0) * r.h.max(0.0);
    let s = if full > area { (area / full).sqrt() } else { 1.0 };
    (Matrix::scale(s, s), rect_bounds(RectF::new(r.x * s, r.y * s, r.w * s, r.h * s)))
}

pub fn rect_bounds(r: RectF) -> Bounds {
    let clamp = |v: f32| v.clamp(-4_194_304.0, 4_194_304.0);
    (clamp(r.x).floor() as i32, clamp(r.y).floor() as i32, clamp(r.right()).ceil() as i32, clamp(r.bottom()).ceil() as i32)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Region {
        Region::Rect(RectF::new(x, y, w, h))
    }

    #[test]
    fn big_regions_are_compared_in_a_mask_of_a_few_million_pixels() {
        // #352: GdipIsEqualRegion's mask was the regions' bounds in
        // pixels, up to 8 Mi a side.
        let whole = rect(-4e6, -4e6, 8e6, 8e6);
        let halves = rect(-4e6, -4e6, 4e6, 8e6).combine(UNION, rect(0.0, -4e6, 4e6, 8e6)).unwrap();
        let (m, b) = sampled(whole.bounds().union(&halves.bounds()), 4e6);
        assert!((b.2 - b.0) as i64 * (b.3 - b.1) as i64 <= 4_100_000, "{b:?}");
        let (x, y) = (whole.mask(&m, b), halves.mask(&m, b));
        assert!(x.combine(&y, b, |p, q| u8::from((p >= 128) != (q >= 128))).cov.iter().all(|&c| c == 0));
        assert!(!x.is_empty());
        // Small ones keep their pixels.
        assert_eq!(sampled(RectF::new(1.0, 2.0, 3.0, 4.0), 4e6).1, (1, 2, 4, 6));
    }

    #[test]
    fn combined_regions_hold_what_their_operation_says() {
        let a = rect(0.0, 0.0, 10.0, 10.0);
        let b = rect(5.0, 5.0, 10.0, 10.0);
        let cases = [(INTERSECT, [false, true, false]), (UNION, [true, true, true]), (XOR, [true, false, true]), (EXCLUDE, [true, false, false]), (COMPLEMENT, [false, false, true])];
        for (mode, expect) in cases {
            let r = a.clone().combine(mode, b.clone()).unwrap();
            let got = [r.contains((2.0, 2.0)), r.contains((7.0, 7.0)), r.contains((12.0, 12.0))];
            assert_eq!(got, expect, "mode {mode}");
            // The mask agrees.
            let m = r.mask(&IDENTITY, (0, 0, 20, 20));
            assert_eq!([m.get(2, 2) == 255, m.get(7, 7) == 255, m.get(12, 12) == 255], expect, "mask of mode {mode}");
        }
        assert_eq!(a.clone().combine(INTERSECT, rect(20.0, 20.0, 1.0, 1.0)).unwrap(), Region::Empty);
        assert_eq!(Region::Infinite.combine(INTERSECT, a.clone()).unwrap(), a);
        assert!(a.clone().combine(9, a.clone()).is_none());
    }

    #[test]
    fn regions_have_bounds_and_scans() {
        let a = rect(0.0, 0.0, 10.0, 10.0);
        let u = a.clone().combine(UNION, rect(20.0, 0.0, 5.0, 10.0)).unwrap();
        assert_eq!(u.bounds(), RectF::new(0.0, 0.0, 25.0, 10.0));
        assert_eq!(u.scans(&IDENTITY), vec![(0, 0, 10, 10), (20, 0, 25, 10)]);
        assert_eq!(Region::Infinite.bounds(), INFINITE_BOUNDS);
        let x = a.clone().combine(EXCLUDE, a.clone()).unwrap();
        assert!(x.is_empty());
        assert!(!a.is_empty());
    }

    #[test]
    fn transforms_turn_rectangles_into_paths() {
        let mut r = rect(0.0, 0.0, 10.0, 10.0);
        r.translate(5.0, 0.0);
        assert_eq!(r, rect(5.0, 0.0, 10.0, 10.0));
        r.transform(&Matrix::rotate(45.0));
        assert!(matches!(r, Region::Path(_)));
        // The rotated square's corner (5,0) went to (3.54, 3.54).
        assert!(r.contains((4.0, 6.0)));
        assert!(!r.contains((14.0, 3.0)));
        // A path region (an ellipse).
        let mut p = Path::new(false);
        p.add_ellipse(RectF::new(0.0, 0.0, 20.0, 20.0));
        let e = Region::Path(p);
        assert!(e.contains((10.0, 10.0)));
        assert!(!e.contains((1.0, 1.0)));
    }
}
