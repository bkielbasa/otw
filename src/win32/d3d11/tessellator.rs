//! The fixed-function tessellator between the hull and domain shaders:
//! a patch's tessellation factors in, domain points and the primitives
//! joining them out.
//!
//! Each domain is cut into rings, as Direct3D's tessellator does: the
//! outer ring's sides are split by the edge factors (so neighbouring
//! patches meet without cracks), each ring inside it has two segments
//! fewer per side than the one around it (the inside factors), and two
//! rings next to each other are stitched with triangles side by side.
//! The innermost ring is a triangle, a quad strip or a point.
//!
//! Factors are processed and points placed as Direct3D 11's reference
//! tessellator does, in 16.16 fixed point: factors are clamped to the
//! partitioning's range ([1, 64]; fractional_odd [1, 63], fractional_even
//! [2, 64]), integer and pow2 round them up to whole segments (the
//! hardware does not tell pow2 from integer), and the fractional modes
//! place the points of a factor between two odd or two even counts so
//! that the new points slide out of their neighbours as the factor grows:
//! an animated factor morphs the mesh instead of popping (see
//! [`Axis::place_fixed`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// D3D11_SB_TESSELLATOR_DOMAIN.
pub const ISOLINE: u32 = 1;
pub const TRIANGLE: u32 = 2;
pub const QUAD: u32 = 3;

/// D3D11_SB_TESSELLATOR_PARTITIONING.
pub const INTEGER: u32 = 1;
pub const POW2: u32 = 2;
pub const FRACTIONAL_ODD: u32 = 3;
pub const FRACTIONAL_EVEN: u32 = 4;

/// D3D11_SB_TESSELLATOR_OUTPUT_PRIMITIVE.
pub const OUTPUT_POINT: u32 = 1;
pub const OUTPUT_LINE: u32 = 2;
pub const OUTPUT_TRIANGLE_CW: u32 = 3;
pub const OUTPUT_TRIANGLE_CCW: u32 = 4;

/// A patch's factors: edges (a triangle's three, a quad's four: u = 0,
/// v = 0, u = 1, v = 1; an isoline's detail and density) and inside (a
/// triangle's one, a quad's u and v).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Factors {
    pub edges: [f32; 4],
    pub inside: [f32; 2],
}

/// What a patch became: points in the domain (u, v, w: a triangle's
/// barycentric coordinates, a quad's or an isoline's u and v) and
/// primitives as indices into them (three per triangle, two per line, one
/// per point).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tessellation {
    pub points: Vec<[f32; 3]>,
    pub primitives: Vec<Vec<u32>>,
}

// ── Factors to points along an edge ──────────────────────────────────

const FXP_ONE: i32 = 1 << 16;
const FXP_HALF: i32 = 0x8000;
const FXP_TWO_THIRDS: i32 = 0xAAAA;
/// 2^-16: the smallest fraction in 16.16.
const EPSILON: f32 = 1.0 / 65536.0;

/// 1/n in 16.16 for n = 1..=64, as the reference tessellator's table has
/// them (rounded).
const RECIPROCAL: [i32; 65] = [
    0, 0x10000, 0x8000, 0x5555, 0x4000, 0x3333, 0x2aab, 0x2492, 0x2000, 0x1c72, 0x199a, 0x1746, 0x1555, 0x13b1, 0x1249, 0x1111,
    0x1000, 0xf0f, 0xe39, 0xd79, 0xccd, 0xc31, 0xba3, 0xb21, 0xaab, 0xa3d, 0x9d9, 0x97b, 0x925, 0x8d4, 0x889, 0x842, 0x800,
    0x7c2, 0x788, 0x750, 0x71c, 0x6eb, 0x6bd, 0x690, 0x666, 0x63e, 0x618, 0x5f4, 0x5d1, 0x5b0, 0x591, 0x572, 0x555, 0x539,
    0x51f, 0x505, 0x4ec, 0x4d5, 0x4be, 0x4a8, 0x492, 0x47e, 0x46a, 0x457, 0x444, 0x432, 0x421, 0x410, 0x400,
];

/// A clamped factor (1 to 64) in 16.16, rounded to nearest, ties to even.
fn to_fixed(x: f32) -> i32 {
    (f64::from(x.clamp(0.0, 64.0)) * f64::from(FXP_ONE)).round_ties_even() as i32
}

fn fxp_floor(x: i32) -> i32 {
    x & !0xFFFF
}

fn fxp_ceil(x: i32) -> i32 {
    (x + 0xFFFF) & !0xFFFF
}

/// `value` without its highest set bit.
fn remove_msb(value: i32) -> i32 {
    if value <= 0 {
        return 0;
    }
    value & !(1 << (31 - value.leading_zeros()))
}

/// One factor ready to have points placed along its edge: the reference
/// tessellator's TESS_FACTOR_CONTEXT and its point count.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Axis {
    odd: bool,
    /// The half factor's fraction (16.16), its points (rounded up),
    /// the point after which the rounded-down lattice has one point
    /// fewer, and 1 / the two lattices' segment counts (16.16).
    fraction: i32,
    half_points: i32,
    split: i32,
    inv_floor: i32,
    inv_ceil: i32,
    /// Points along the edge, its two ends included.
    points: u32,
}

impl Axis {
    /// A factor in 16.16 of odd or even parity (ComputeTessFactorContext
    /// and NumPointsForTessFactor).
    fn new(factor: i32, odd: bool) -> Axis {
        let mut half = (factor + 1) / 2;
        // A factor of 1 tessellated as even is taken for 2.
        if odd || half == FXP_HALF {
            half += FXP_HALF;
        }
        let (floor, ceil) = (fxp_floor(half), fxp_ceil(half));
        let half_points = ceil >> 16;
        // Where the point that the rounded-up count adds comes in: spread
        // over the edge (the bits of the half count), not always at the
        // middle.
        let split = if floor == ceil {
            half_points + 1
        } else if odd {
            if floor == FXP_ONE { 0 } else { (remove_msb((floor >> 16) - 1) << 1) + 1 }
        } else {
            (remove_msb(floor >> 16) << 1) + 1
        };
        let less = i32::from(odd);
        let floor_segments = ((floor * 2) >> 16) - less;
        let ceil_segments = ((ceil * 2) >> 16) - less;
        let points = if odd { (fxp_ceil(FXP_HALF + (factor + 1) / 2) * 2) >> 16 } else { ((fxp_ceil((factor + 1) / 2) * 2) >> 16) + 1 };
        Axis {
            odd,
            fraction: half - floor,
            half_points,
            split,
            inv_floor: RECIPROCAL[floor_segments.clamp(0, 64) as usize],
            inv_ceil: RECIPROCAL[ceil_segments.clamp(0, 64) as usize],
            points: points.max(2) as u32,
        }
    }

    /// An inside factor: at least three points (four when odd), so that
    /// a factor of 1 still leaves room for a ring inside the edges.
    fn inside(factor: i32, odd: bool) -> Axis {
        let mut a = Axis::new(factor, odd);
        a.points = a.points.max(if odd { 4 } else { 3 });
        a
    }

    fn segments(&self) -> u32 {
        self.points - 1
    }

    /// Point `q`'s place along the edge, 0 to 1 in 16.16
    /// (PlacePointIn1D): the first half's points blended between their
    /// places on the rounded-down and the rounded-up lattice, the second
    /// half mirrored.
    fn place_fixed(&self, q: u32) -> i32 {
        let mut point = q as i32;
        let flip = point >= self.half_points;
        if flip {
            point = (self.half_points << 1) - point - i32::from(self.odd);
        }
        if point == self.half_points {
            return FXP_HALF;
        }
        let on_floor = if point > self.split { point - 1 } else { point };
        let floor_at = i64::from(on_floor) * i64::from(self.inv_floor);
        let ceil_at = i64::from(point) * i64::from(self.inv_ceil);
        let blended = floor_at * i64::from(FXP_ONE - self.fraction) + ceil_at * i64::from(self.fraction);
        let at = ((blended + i64::from(FXP_HALF)) >> 16) as i32;
        if flip { FXP_ONE - at } else { at }
    }

    fn place(&self, q: u32) -> f32 {
        self.place_fixed(q) as f32 / FXP_ONE as f32
    }

    /// The edge's points, 0 to 1.
    fn edge(&self) -> Vec<f32> {
        (0..self.points).map(|q| self.place(q)).collect()
    }

    /// Ring `r`'s side along this axis: points `r` to `segments - r`, as
    /// fractions of the way between its corners (one point when nothing
    /// is left between them).
    fn ring(&self, r: u32) -> Vec<f32> {
        let n = self.segments();
        if n <= 2 * r {
            return vec![0.0];
        }
        let (lo, hi) = (self.place(r), self.place(n - r));
        let count = (n - 2 * r) as f32;
        (r..=n - r).map(|q| if hi > lo { (self.place(q) - lo) / (hi - lo) } else { (q - r) as f32 / count }).collect()
    }
}

/// Integer and pow2 partitioning: whole factors.
fn integer(partitioning: u32) -> bool {
    !matches!(partitioning, FRACTIONAL_ODD | FRACTIONAL_EVEN)
}

/// The range a partitioning clamps factors to, at most the hull shader's
/// declared largest factor `max`.
fn bounds(partitioning: u32, max: f32) -> (f32, f32) {
    let (lower, upper): (f32, f32) = match partitioning {
        FRACTIONAL_EVEN => (2.0, 64.0),
        FRACTIONAL_ODD => (1.0, 63.0),
        _ => (1.0, 64.0),
    };
    (lower, if max >= lower { upper.min(max) } else { upper })
}

/// A factor clamped (NaN to the lower bound) and, for integer
/// partitioning, rounded up.
fn clamp(f: f32, (lower, upper): (f32, f32), partitioning: u32) -> f32 {
    let f = f.max(lower).min(upper);
    if integer(partitioning) { f.ceil() } else { f }
}

/// A processed factor's parity: a whole factor's own (an inside factor of
/// 1 is even), else the partitioning's.
fn odd(f: f32, partitioning: u32, inside: bool) -> bool {
    if integer(partitioning) { (f as i32) & 1 == 1 && !(inside && f == 1.0) } else { partitioning == FRACTIONAL_ODD }
}

/// An edge's factor as the tessellator takes it.
fn edge_axis(factor: f32, partitioning: u32, max: f32) -> Axis {
    let f = clamp(factor, bounds(partitioning, max), partitioning);
    Axis::new(to_fixed(f), odd(f, partitioning, false))
}

/// A patch's factors as the tessellator takes them.
struct Processed {
    edges: [Axis; 4],
    inside: [Axis; 2],
    /// Every factor is 1 (whole or odd partitioning): the patch as it is.
    minimum: bool,
}

/// A triangle's (`edges` 3) or a quad's (4) factors, as
/// TriProcessTessFactors and QuadProcessTessFactors do.
fn process(partitioning: u32, factors: &Factors, edges: usize, max: f32) -> Processed {
    let range = bounds(partitioning, max);
    let insides = if edges == 3 { 1 } else { 2 };
    let e: [f32; 4] = core::array::from_fn(|k| if k < edges { clamp(factors.edges[k], range, partitioning) } else { 1.0 });
    let mut inside_range = range;
    if partitioning == FRACTIONAL_ODD {
        // A factor above 1 forces the inside ones above 1 too: there is
        // a ring (a picture frame) inside the edges.
        let above = |f: &f32| *f > 1.0 + EPSILON / 2.0;
        if e[..edges].iter().any(above) || (edges == 4 && factors.inside.iter().any(above)) {
            inside_range.0 = 1.0 + EPSILON;
        }
    }
    let i: [f32; 2] = core::array::from_fn(|k| if k < insides { clamp(factors.inside[k], inside_range, partitioning) } else { 1.0 });
    let (fixed_e, fixed_i) = (e.map(to_fixed), i.map(to_fixed));
    let minimum = (integer(partitioning) || partitioning == FRACTIONAL_ODD)
        && fixed_e[..edges].iter().all(|&f| f == FXP_ONE)
        && fixed_i[..insides].iter().all(|&f| f == FXP_ONE);
    Processed {
        edges: core::array::from_fn(|k| Axis::new(fixed_e[k], odd(e[k], partitioning, false))),
        inside: core::array::from_fn(|k| Axis::inside(fixed_i[k], odd(i[k], partitioning, true))),
        minimum,
    }
}

/// An edge factor as a segment count for `partitioning` (at most the
/// hull shader's declared largest factor `max`): whole segments for
/// integer and pow2, the next odd or even count for the fractional modes.
pub fn segments(factor: f32, partitioning: u32, max: f32) -> u32 {
    edge_axis(factor, partitioning, max).segments()
}

/// Where the points of an edge of `factor` sit along it, 0 to 1.
pub fn edge_points(factor: f32, partitioning: u32, max: f32) -> Vec<f32> {
    edge_axis(factor, partitioning, max).edge()
}

// ── Patches ──────────────────────────────────────────────────────────

/// Tessellate a patch of `domain`; a patch with an edge factor of 0 or
/// less (or NaN) is culled: nothing comes out.
pub fn tessellate(domain: u32, partitioning: u32, output: u32, factors: &Factors, max: f32) -> Tessellation {
    let edges = match domain {
        ISOLINE => 2,
        TRIANGLE => 3,
        _ => 4,
    };
    if factors.edges[..edges].iter().any(|f| f.is_nan() || *f <= 0.0) {
        return Tessellation::default();
    }
    let mut t = Tessellation::default();
    match domain {
        ISOLINE => isolines(&mut t, factors, partitioning, max),
        TRIANGLE => triangle(&mut t, &process(partitioning, factors, 3, max)),
        _ => quad(&mut t, &process(partitioning, factors, 4, max)),
    }
    if domain != ISOLINE {
        orient(&mut t, domain, output == OUTPUT_TRIANGLE_CCW);
    }
    match output {
        OUTPUT_POINT => {
            t.primitives = (0..t.points.len() as u32).map(|i| vec![i]).collect();
        }
        OUTPUT_LINE if domain != ISOLINE => {
            // Each triangle's edges.
            let triangles = core::mem::take(&mut t.primitives);
            for tri in triangles {
                for k in 0..3 {
                    t.primitives.push(vec![tri[k], tri[(k + 1) % 3]]);
                }
            }
        }
        _ => {}
    }
    t
}

fn lerp(a: [f32; 3], b: [f32; 3], s: f32) -> [f32; 3] {
    core::array::from_fn(|c| a[c] + (b[c] - a[c]) * s)
}

impl Tessellation {
    fn point(&mut self, p: [f32; 3]) -> u32 {
        self.points.push(p);
        (self.points.len() - 1) as u32
    }

    /// A side from `a` to `b`, its points `along` the way (0 to 1).
    fn side(&mut self, a: [f32; 3], b: [f32; 3], along: &[f32]) -> Vec<u32> {
        along.iter().map(|&s| self.point(lerp(a, b, s))).collect()
    }

    /// Triangles between an outer side and the inner side within it, both
    /// running the same way from corner to corner: along the outer side,
    /// whichever side's next point comes first is the next triangle's
    /// third corner.
    fn stitch(&mut self, outer: &[u32], inner: &[u32]) {
        let start = self.points[outer[0] as usize];
        let d: [f32; 3] = core::array::from_fn(|c| self.points[outer[outer.len() - 1] as usize][c] - start[c]);
        let length = d.iter().map(|x| x * x).sum::<f32>();
        let along = |t: &Tessellation, i: u32| -> f32 {
            let p = t.points[i as usize];
            (0..3).map(|c| (p[c] - start[c]) * d[c]).sum::<f32>() / length
        };
        let (a, b) = (outer.len() - 1, inner.len() - 1);
        let (mut i, mut j) = (0, 0);
        while i < a || j < b {
            let outer_next = if i < a { along(self, outer[i + 1]) } else { f32::INFINITY };
            let inner_next = if j < b { along(self, inner[j + 1]) } else { f32::INFINITY };
            if outer_next <= inner_next {
                self.primitives.push(vec![outer[i], outer[i + 1], inner[j]]);
                i += 1;
            } else {
                self.primitives.push(vec![outer[i], inner[j + 1], inner[j]]);
                j += 1;
            }
        }
    }
}

/// A ring's corners and, per side, its points along the way between two
/// corners.
type Ring = (Vec<[f32; 3]>, Vec<Vec<f32>>);

/// Rings stitched together: `ring(r)` gives ring r (ring 0 the outer
/// one), down to the first ring whose sides are at most one segment;
/// `fill` closes that innermost ring r.
fn rings(t: &mut Tessellation, corners: usize, ring: impl Fn(u32) -> Ring, fill: impl Fn(&mut Tessellation, u32, &[Vec<u32>])) {
    let sides = |t: &mut Tessellation, r: u32| -> (Vec<Vec<u32>>, usize) {
        let (points, along) = ring(r);
        let sides = (0..corners).map(|k| t.side(points[k], points[(k + 1) % corners], &along[k])).collect();
        (sides, along.iter().map(|a| a.len() - 1).min().unwrap_or(0))
    };
    let (mut outer, _) = sides(t, 0);
    let mut r = 1;
    loop {
        let (inner, fewest) = sides(t, r);
        for k in 0..corners {
            t.stitch(&outer[k], &inner[k]);
        }
        if fewest <= 1 {
            fill(t, r, &inner);
            break;
        }
        outer = inner;
        r += 1;
    }
}

fn triangle(t: &mut Tessellation, p: &Processed) {
    let (a, b, c) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    if p.minimum {
        let (i, j, k) = (t.point(a), t.point(b), t.point(c));
        t.primitives.push(vec![i, j, k]);
        return;
    }
    let inside = p.inside[0];
    let ring = |r: u32| -> Ring {
        if r == 0 {
            // Sides a-b (w = 0), b-c (u = 0), c-a (v = 0).
            return (vec![a, b, c], vec![p.edges[2].edge(), p.edges[0].edge(), p.edges[1].edge()]);
        }
        // The corners two thirds of the inside factor's point r in: the
        // ring's sides keep that factor's spacing (the centre once
        // nothing is left).
        let at = inside.place_fixed(r.min(inside.segments() / 2));
        let s = ((i64::from(at) * i64::from(FXP_TWO_THIRDS) + i64::from(FXP_HALF)) >> 16) as f32 / FXP_ONE as f32;
        let corner = |i: usize| -> [f32; 3] { core::array::from_fn(|k| if k == i { 1.0 - 2.0 * s } else { s }) };
        let side = inside.ring(r);
        (vec![corner(0), corner(1), corner(2)], vec![side.clone(), side.clone(), side])
    };
    rings(t, 3, ring, |t, _, inner| {
        if inner[0].len() == 2 {
            t.primitives.push(vec![inner[0][0], inner[1][0], inner[2][0]]);
        }
    });
}

fn quad(t: &mut Tessellation, p: &Processed) {
    if p.minimum {
        let q: Vec<u32> = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]].iter().map(|&q| t.point(q)).collect();
        t.primitives.push(vec![q[0], q[1], q[2]]);
        t.primitives.push(vec![q[0], q[2], q[3]]);
        return;
    }
    let (iu, iv) = (p.inside[0], p.inside[1]);
    let ring = |r: u32| -> Ring {
        let e = &p.edges;
        if r == 0 {
            // Sides v = 0, u = 1, v = 1, u = 0.
            let corners = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
            return (corners, vec![e[1].edge(), e[2].edge(), e[3].edge(), e[0].edge()]);
        }
        let du = iu.place(r.min(iu.segments() / 2));
        let dv = iv.place(r.min(iv.segments() / 2));
        let (su, sv) = (iu.ring(r), iv.ring(r));
        (vec![[du, dv, 0.0], [1.0 - du, dv, 0.0], [1.0 - du, 1.0 - dv, 0.0], [du, 1.0 - dv, 0.0]], vec![su.clone(), sv.clone(), su, sv])
    };
    rings(t, 4, ring, |t, r, _| {
        let (nu, nv) = (iu.segments(), iv.segments());
        if nu <= 2 * r || nv <= 2 * r {
            return;
        }
        // A strip one cell thick: a grid of quads across it.
        let us: Vec<f32> = (r..=nu - r).map(|q| iu.place(q)).collect();
        let vs: Vec<f32> = (r..=nv - r).map(|q| iv.place(q)).collect();
        for y in 0..vs.len() - 1 {
            for x in 0..us.len() - 1 {
                let a = t.point([us[x], vs[y], 0.0]);
                let b = t.point([us[x + 1], vs[y], 0.0]);
                let c = t.point([us[x + 1], vs[y + 1], 0.0]);
                let d = t.point([us[x], vs[y + 1], 0.0]);
                t.primitives.push(vec![a, b, c]);
                t.primitives.push(vec![a, c, d]);
            }
        }
    });
}

fn isolines(t: &mut Tessellation, factors: &Factors, partitioning: u32, max: f32) {
    // Detail by the partitioning, density always in whole lines (the
    // last line, at v = 1, is not drawn).
    let detail = edge_axis(factors.edges[0], partitioning, max).edge();
    let density = edge_axis(factors.edges[1], INTEGER, max);
    for line in 0..density.segments() {
        let v = density.place(line);
        let first = t.points.len() as u32;
        for &u in &detail {
            t.point([u, v, 0.0]);
        }
        for i in 0..detail.len() as u32 - 1 {
            t.primitives.push(vec![first + i, first + i + 1]);
        }
    }
}

/// Turn every triangle the same way: as the domain's corners go (a
/// triangle's u, v, w corners; a quad's (0,0), (1,0), (1,1)) for
/// triangle_cw, the other way for triangle_ccw.
fn orient(t: &mut Tessellation, domain: u32, ccw: bool) {
    let flat = |p: [f32; 3]| if domain == TRIANGLE { (p[1], p[2]) } else { (p[0], p[1]) };
    for tri in &mut t.primitives {
        if tri.len() != 3 {
            continue;
        }
        let (a, b, c) = (flat(t.points[tri[0] as usize]), flat(t.points[tri[1] as usize]), flat(t.points[tri[2] as usize]));
        let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        if (area < 0.0) != ccw {
            tri.swap(1, 2);
        }
    }
}

#[cfg(test)]
mod tests;
