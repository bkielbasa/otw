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
//! Factors are rounded up as the partitioning says: integer and pow2 to
//! whole segments, fractional_odd and fractional_even to the next odd or
//! even count (the fractional modes' blending of the two outermost
//! segments is not modelled: their points sit where the rounded-up count
//! puts them; #184).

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

/// A factor as a segment count for `partitioning`, at most `max`.
pub fn segments(factor: f32, partitioning: u32, max: f32) -> u32 {
    let max = if max >= 1.0 { max.min(64.0) } else { 64.0 };
    let f = if factor.is_nan() { 1.0 } else { factor.clamp(1.0, max) };
    let whole = f.ceil() as u32;
    match partitioning {
        POW2 => whole.next_power_of_two().min(64),
        FRACTIONAL_ODD => (if whole % 2 == 0 { whole + 1 } else { whole }).min(63),
        FRACTIONAL_EVEN => (if whole % 2 == 1 { whole + 1 } else { whole }).clamp(2, 64),
        _ => whole,
    }
}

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
        TRIANGLE => triangle(&mut t, factors, partitioning, max),
        _ => quad(&mut t, factors, partitioning, max),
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

impl Tessellation {
    fn point(&mut self, p: [f32; 3]) -> u32 {
        self.points.push(p);
        (self.points.len() - 1) as u32
    }

    /// A side from `a` to `b` in `n` segments (one point when `n` is 0).
    fn side(&mut self, a: [f32; 3], b: [f32; 3], n: u32) -> Vec<u32> {
        if n == 0 {
            return vec![self.point(a)];
        }
        (0..=n)
            .map(|i| {
                let s = i as f32 / n as f32;
                self.point(core::array::from_fn(|c| a[c] + (b[c] - a[c]) * s))
            })
            .collect()
    }

    /// Triangles between an outer side and the inner side within it, both
    /// running the same way from corner to corner.
    fn stitch(&mut self, outer: &[u32], inner: &[u32]) {
        let (a, b) = (outer.len() - 1, inner.len() - 1);
        let (mut i, mut j) = (0, 0);
        while i < a || j < b {
            // Advance along whichever side's next point comes first.
            let outer_next = if i < a { (i + 1) as f32 / a as f32 } else { f32::INFINITY };
            let inner_next = if j < b { (j + 1) as f32 / b as f32 } else { f32::INFINITY };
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

/// Rings stitched together: `ring(r)` gives ring r's corners and its
/// sides' segment counts (ring 0 the outer one), down to the first ring
/// whose sides are at most one segment; `fill` closes that innermost
/// ring.
fn rings(t: &mut Tessellation, corners: usize, ring: impl Fn(u32) -> (Vec<[f32; 3]>, Vec<u32>), fill: impl Fn(&mut Tessellation, &[Vec<u32>], &[u32])) {
    let side_lists = |t: &mut Tessellation, r: u32| -> (Vec<Vec<u32>>, Vec<u32>) {
        let (points, counts) = ring(r);
        let sides = (0..corners).map(|k| t.side(points[k], points[(k + 1) % corners], counts[k])).collect();
        (sides, counts)
    };
    let (mut outer, _) = side_lists(t, 0);
    let mut r = 1;
    loop {
        let (inner, counts) = side_lists(t, r);
        for k in 0..corners {
            t.stitch(&outer[k], &inner[k]);
        }
        if counts.iter().copied().min().unwrap_or(0) <= 1 {
            fill(t, &inner, &counts);
            break;
        }
        outer = inner;
        r += 1;
    }
}

fn triangle(t: &mut Tessellation, factors: &Factors, partitioning: u32, max: f32) {
    let e = factors.edges.map(|f| segments(f, partitioning, max));
    let n = segments(factors.inside[0], partitioning, max);
    let (a, b, c) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    if n == 1 && e[..3].iter().all(|&x| x == 1) {
        let (i, j, k) = (t.point(a), t.point(b), t.point(c));
        t.primitives.push(vec![i, j, k]);
        return;
    }
    let ring = |r: u32| -> (Vec<[f32; 3]>, Vec<u32>) {
        if r == 0 {
            // Sides a-b (w = 0), b-c (u = 0), c-a (v = 0).
            return (vec![a, b, c], vec![e[2], e[0], e[1]]);
        }
        let count = n.saturating_sub(2 * r);
        // Corners inset so that a side of `count` segments keeps the
        // inside factor's spacing; the centre once nothing is left.
        let s = (2.0 * r as f32 / (3.0 * n as f32)).min(1.0 / 3.0);
        let s = if count == 0 { 1.0 / 3.0 } else { s };
        let corner = |i: usize| -> [f32; 3] { core::array::from_fn(|k| if k == i { 1.0 - 2.0 * s } else { s }) };
        (vec![corner(0), corner(1), corner(2)], vec![count; 3])
    };
    rings(t, 3, ring, |t, inner, counts| {
        if counts[0] == 1 {
            t.primitives.push(vec![inner[0][0], inner[1][0], inner[2][0]]);
        }
    });
}

fn quad(t: &mut Tessellation, factors: &Factors, partitioning: u32, max: f32) {
    let e = factors.edges.map(|f| segments(f, partitioning, max));
    let (nu, nv) = (segments(factors.inside[0], partitioning, max), segments(factors.inside[1], partitioning, max));
    if nu == 1 && nv == 1 && e.iter().all(|&x| x == 1) {
        let p: Vec<u32> = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]].iter().map(|&q| t.point(q)).collect();
        t.primitives.push(vec![p[0], p[1], p[2]]);
        t.primitives.push(vec![p[0], p[2], p[3]]);
        return;
    }
    let ring = |r: u32| -> (Vec<[f32; 3]>, Vec<u32>) {
        if r == 0 {
            // Sides v = 0, u = 1, v = 1, u = 0.
            return (vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]], vec![e[1], e[2], e[3], e[0]]);
        }
        let (cu, cv) = (nu.saturating_sub(2 * r), nv.saturating_sub(2 * r));
        let du = if cu == 0 { 0.5 } else { (r as f32 / nu as f32).min(0.5) };
        let dv = if cv == 0 { 0.5 } else { (r as f32 / nv as f32).min(0.5) };
        (vec![[du, dv, 0.0], [1.0 - du, dv, 0.0], [1.0 - du, 1.0 - dv, 0.0], [du, 1.0 - dv, 0.0]], vec![cu, cv, cu, cv])
    };
    rings(t, 4, ring, |t, inner, counts| {
        let (cu, cv) = (counts[0], counts[1]);
        if cu == 0 || cv == 0 {
            return;
        }
        // A strip one cell thick: a grid of quads across it.
        let corner = |k: usize| t.points[inner[k][0] as usize];
        let (p00, p11) = (corner(0), corner(2));
        for y in 0..cv {
            for x in 0..cu {
                let at = |x: u32, y: u32| -> [f32; 3] {
                    [p00[0] + (p11[0] - p00[0]) * x as f32 / cu as f32, p00[1] + (p11[1] - p00[1]) * y as f32 / cv as f32, 0.0]
                };
                let a = t.point(at(x, y));
                let b = t.point(at(x + 1, y));
                let c = t.point(at(x + 1, y + 1));
                let d = t.point(at(x, y + 1));
                t.primitives.push(vec![a, b, c]);
                t.primitives.push(vec![a, c, d]);
            }
        }
    });
}

fn isolines(t: &mut Tessellation, factors: &Factors, partitioning: u32, max: f32) {
    // Detail by the partitioning, density always in whole lines.
    let detail = segments(factors.edges[0], partitioning, max);
    let density = segments(factors.edges[1], INTEGER, max);
    for line in 0..density {
        let v = line as f32 / density as f32;
        let first = t.points.len() as u32;
        for i in 0..=detail {
            t.point([i as f32 / detail as f32, v, 0.0]);
        }
        for i in 0..detail {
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
