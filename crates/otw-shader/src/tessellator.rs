//! The fixed-function tessellator between the hull and domain shaders:
//! a patch's tessellation factors in, domain points and the primitives
//! joining them out.
//!
//! Each domain is cut into rings, as Direct3D's tessellator does: the
//! outer ring's sides are split by the edge factors (so neighbouring
//! patches meet without cracks), each ring inside it has two segments
//! fewer per side than the one around it (the inside factors), and two
//! rings next to each other are stitched with triangles side by side.
//! The innermost ring is a triangle, a quad strip, a row of points or a
//! point.
//!
//! The points, the triangles and the order of both are the reference
//! tessellator's (CHWTessellator in Microsoft's DirectX-Specs), as the
//! hardware's are: the outer ring is stitched to ring 1 in the order
//! points come in as a factor grows (see [`Mesh::stitch_transition`]),
//! the rings further in quad by quad with mirrored diagonals.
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
///
/// Points and triangles come out in the reference tessellator's order:
/// each point once, the outer ring's points clockwise from a corner, then
/// each ring inside it, spiralling in; triangles ring by ring, side by
/// side, each side's from one corner to the next.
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
    if domain == ISOLINE {
        isolines(&mut t, factors, partitioning, max);
        if output == OUTPUT_POINT {
            t.primitives = (0..t.points.len() as u32).map(|i| vec![i]).collect();
        }
        return t;
    }
    // Only triangles are stitched: points and lines list the points as
    // they come.
    let mut mesh = Mesh { cw: output != OUTPUT_TRIANGLE_CCW, connect: matches!(output, OUTPUT_TRIANGLE_CW | OUTPUT_TRIANGLE_CCW), ..Mesh::default() };
    let fixed = |x: i32| x as f32 / FXP_ONE as f32;
    if domain == TRIANGLE {
        triangle(&mut mesh, &process(partitioning, factors, 3, max));
        t.points = mesh.points.iter().map(|&[u, v]| [fixed(u), fixed(v), 1.0 - fixed(u) - fixed(v)]).collect();
    } else {
        quad(&mut mesh, &process(partitioning, factors, 4, max));
        t.points = mesh.points.iter().map(|&[u, v]| [fixed(u), fixed(v), 0.0]).collect();
    }
    let n = t.points.len() as u32;
    t.primitives = match output {
        OUTPUT_POINT => (0..n).map(|i| vec![i]).collect(),
        // DumpAllPointsAsInOrderLineList: each point to the next.
        OUTPUT_LINE => (1..n).map(|i| vec![i - 1, i]).collect(),
        _ => mesh.indices.chunks(3).map(<[u32]>::to_vec).collect(),
    };
    t
}

/// Which way the diagonals of a strip of quads between two rows go
/// (the reference's DIAGONALS).
#[derive(Clone, Copy, PartialEq)]
enum Diagonals {
    InsideToOutside,
    /// As InsideToOutside, but the middle quad cut along its other
    /// diagonal (an odd count of quads).
    InsideToOutsideExceptMiddle,
    /// One way to the middle, then mirrored: a ring's side symmetric
    /// about its middle.
    Mirrored,
}

/// How a stitch's indices map to the points (the reference's
/// m_IndexPatchContext and m_IndexPatchContext2): a stitch walks two rows
/// of increasing indices, which a ring's last side (wrapping round to the
/// ring's first point) and a row stored backwards are not.
#[derive(Clone, Copy, Default)]
enum Patch {
    #[default]
    None,
    /// A ring's last side: inside indices from 0, outside ones from
    /// `outside_base`, each moved to where its row really is, and each
    /// row's last point the ring's first.
    Wrap { inside_delta: i32, inside_last: i32, inside_first: i32, outside_base: i32, outside_delta: i32, outside_last: i32, outside_first: i32 },
    /// Indices from `base` on counted down from `end` (a row stored the
    /// other way); index `corner` (if any) is `replacement`.
    Invert { base: i32, corner: i32, replacement: i32, end: i32 },
}

/// A patch's points (16.16 u and v, in the order the reference defines
/// them) and its triangles' indices.
#[derive(Default)]
struct Mesh {
    points: Vec<[i32; 2]>,
    indices: Vec<u32>,
    /// Triangles wanted, and turned clockwise (else counter-clockwise).
    connect: bool,
    cw: bool,
    patch: Patch,
}

/// Where each of the up to 33 points of half an edge ends up at the
/// largest factor, in the order points come in as a factor grows (the
/// ruler function): the order a transition stitch advances its two rows
/// in (finalPointPositionTable), and the loop's bounds for each count of
/// half points (loopStart, loopEnd).
const FINAL_POINT_POSITION: [i32; 33] = [0, 32, 16, 8, 17, 4, 18, 9, 19, 2, 20, 10, 21, 5, 22, 11, 23, 1, 24, 12, 25, 6, 26, 13, 27, 3, 28, 14, 29, 7, 30, 15, 31];
const LOOP_START: [i32; 33] = [1, 1, 17, 9, 9, 5, 5, 5, 5, 3, 3, 3, 3, 3, 3, 3, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2];
const LOOP_END: [i32; 33] = [0, 0, 17, 17, 25, 25, 25, 25, 29, 29, 29, 29, 29, 29, 29, 29, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 32];

const FXP_ONE_THIRD: i32 = 0x5555;

impl Mesh {
    fn point(&mut self, u: i32, v: i32) {
        self.points.push([u, v]);
    }

    /// PatchIndexValue.
    fn index(&self, i: i32) -> u32 {
        let i = match self.patch {
            Patch::None => i,
            Patch::Wrap { inside_delta, inside_last, inside_first, outside_base, outside_delta, outside_last, outside_first } => {
                if i >= outside_base {
                    if i == outside_last { outside_first } else { i + outside_delta }
                } else if i == inside_last {
                    inside_first
                } else {
                    i + inside_delta
                }
            }
            Patch::Invert { base, corner, replacement, end } => {
                if i == corner {
                    replacement
                } else if i >= base {
                    end - i
                } else {
                    i
                }
            }
        };
        i as u32
    }

    /// DefineClockwiseTriangle: given clockwise, kept or turned.
    fn triangle(&mut self, a: i32, b: i32, c: i32) {
        let (b, c) = if self.cw { (b, c) } else { (c, b) };
        for i in [a, b, c] {
            let i = self.index(i);
            self.indices.push(i);
        }
    }

    /// A quad between the rows: its outside-to-inside triangle first
    /// (`outside_first`) or its inside-to-outside one, then the other.
    fn quad(&mut self, outside_first: bool, inside: &mut i32, outside: &mut i32) {
        let (i, o) = (*inside, *outside);
        if outside_first {
            self.triangle(o, o + 1, i);
        } else {
            self.triangle(i, o, o + 1);
        }
        self.triangle(i, o + 1, i + 1);
        *inside += 1;
        *outside += 1;
    }

    /// A quad cut along its other diagonal (outside start to inside end).
    fn quad_mirrored(&mut self, inside: &mut i32, outside: &mut i32) {
        let (i, o) = (*inside, *outside);
        self.triangle(o, i + 1, i);
        self.triangle(o, o + 1, i + 1);
        *inside += 1;
        *outside += 1;
    }

    /// StitchRegular: two rows of points, the inside one `inside_points`
    /// long and the outside one as long (one longer at each end for a
    /// trapezoid), joined quad by quad.
    fn stitch_regular(&mut self, trapezoid: bool, diagonals: Diagonals, inside_points: i32, mut inside: i32, mut outside: i32) {
        if trapezoid {
            self.triangle(outside, outside + 1, inside);
            outside += 1;
        }
        match diagonals {
            Diagonals::InsideToOutside => {
                for _ in 0..inside_points - 1 {
                    self.quad(false, &mut inside, &mut outside);
                }
            }
            Diagonals::InsideToOutsideExceptMiddle => {
                let mut p = 0;
                while p < inside_points / 2 - 1 {
                    self.quad(true, &mut inside, &mut outside);
                    p += 1;
                }
                self.quad_mirrored(&mut inside, &mut outside);
                p += 2;
                while p < inside_points {
                    self.quad(true, &mut inside, &mut outside);
                    p += 1;
                }
            }
            Diagonals::Mirrored => {
                let mut p = 0;
                while p < inside_points / 2 {
                    self.quad_mirrored(&mut inside, &mut outside);
                    p += 1;
                }
                while p < inside_points - 1 {
                    self.quad(false, &mut inside, &mut outside);
                    p += 1;
                }
            }
        }
        if trapezoid {
            self.triangle(outside, outside + 1, inside);
        }
    }

    fn advance_inside(&mut self, inside: &mut i32, outside: i32) {
        self.triangle(*inside, outside, *inside + 1);
        *inside += 1;
    }

    fn advance_outside(&mut self, inside: i32, outside: &mut i32) {
        self.triangle(*outside, *outside + 1, inside);
        *outside += 1;
    }

    /// StitchTransition: the outer ring's side (its edge factor's points)
    /// to ring 1's (the inside factor's), whatever their counts. Half a
    /// side is walked in the order points come in as a factor grows (the
    /// ruler function), each row advancing at the steps its factor has a
    /// point for, so the triangles change only around the points that
    /// come and go; the second half mirrors the first, and the middle
    /// takes a quad or a triangle by the two rows' parities.
    fn stitch_transition(&mut self, mut inside: i32, inside_half: i32, inside_odd: bool, mut outside: i32, outside_half: i32, outside_odd: bool) {
        let inside_half = (inside_half - i32::from(inside_odd)).clamp(0, 32);
        let outside_half = (outside_half - i32::from(outside_odd)).clamp(0, 32);
        let start = LOOP_START[inside_half as usize].min(LOOP_START[outside_half as usize]);
        let end = LOOP_END[inside_half as usize].max(LOOP_END[outside_half as usize]);
        if FINAL_POINT_POSITION[0] < outside_half {
            self.advance_outside(inside, &mut outside);
        }
        for i in start..=end {
            if FINAL_POINT_POSITION[i as usize] < inside_half {
                self.advance_inside(&mut inside, outside);
            }
            if FINAL_POINT_POSITION[i as usize] < outside_half {
                self.advance_outside(inside, &mut outside);
            }
        }
        if inside_odd != outside_odd || inside_odd {
            if inside_odd == outside_odd {
                // A quad in the middle.
                self.triangle(inside, outside, inside + 1);
                self.triangle(inside + 1, outside, outside + 1);
                inside += 1;
                outside += 1;
            } else if !inside_odd {
                // A triangle pointing in.
                self.triangle(inside, outside, outside + 1);
                outside += 1;
            } else {
                // A triangle pointing out.
                self.triangle(inside, outside, inside + 1);
                inside += 1;
            }
        }
        for i in (start..=end).rev() {
            if FINAL_POINT_POSITION[i as usize] < outside_half {
                self.advance_outside(inside, &mut outside);
            }
            if FINAL_POINT_POSITION[i as usize] < inside_half {
                self.advance_inside(&mut inside, outside);
            }
        }
        if FINAL_POINT_POSITION[0] < outside_half {
            self.advance_outside(inside, &mut outside);
        }
    }
}

/// Point `q` of an axis, 16.16.
fn at(axis: &Axis, q: i32) -> i32 {
    axis.place_fixed(q.max(0) as u32)
}

/// A triangle patch (TriGeneratePoints, TriGenerateConnectivity): edges
/// u = 0, v = 0, w = 0 (each from its first corner: v, w, u), rings
/// inside them two thirds of the inside factor's spacing in from each
/// edge, closed by a triangle (odd) or the centre point (even).
fn triangle(m: &mut Mesh, p: &Processed) {
    if p.minimum {
        m.point(0, FXP_ONE);
        m.point(0, 0);
        m.point(FXP_ONE, 0);
        if m.connect {
            m.triangle(0, 1, 2);
        }
        return;
    }
    for (edge, axis) in p.edges[..3].iter().enumerate() {
        let end = axis.points as i32 - 1;
        for q in 0..end {
            // v falls along u = 0, u grows along v = 0, falls along w = 0.
            let at = at(axis, if edge == 1 { q } else { end - q });
            match edge {
                0 => m.point(0, at),
                1 => m.point(at, 0),
                _ => m.point(at, FXP_ONE - at),
            }
        }
    }
    let inside = p.inside[0];
    let n = inside.points as i32;
    let outer_points = m.points.len() as i32;
    for ring in 1..n >> 1 {
        let end = n - 1 - ring;
        // Two thirds of the inside factor's point `ring` in from each
        // edge; along it, each point moved back by half that.
        let perp = ((i64::from(at(&inside, ring)) * i64::from(FXP_TWO_THIRDS) + i64::from(FXP_HALF)) >> 16) as i32;
        let back = (perp + 1) / 2;
        for edge in 0..3 {
            for q in ring..end {
                let along = at(&inside, if edge == 1 { q } else { end - (q - ring) }) - back;
                match edge {
                    0 => m.point(perp, along),
                    1 => m.point(along, perp),
                    _ => m.point(along, FXP_ONE - along - perp),
                }
            }
        }
    }
    if !inside.odd {
        m.point(FXP_ONE_THIRD, FXP_ONE_THIRD);
    }
    if !m.connect {
        return;
    }
    let mut outside_points: [i32; 3] = core::array::from_fn(|k| p.edges[k].points as i32);
    let (mut inside_base, mut outside_base) = (outer_points, 0);
    for ring in 1..(n + 1) >> 1 {
        let inside_points = n - 2 * ring;
        let (inside_first, outside_first) = (inside_base, outside_base);
        for edge in 0..3 {
            let (ib, ob) = if edge == 2 {
                let patched = inside_points;
                m.patch = Patch::Wrap {
                    inside_delta: inside_base,
                    inside_last: inside_points - 1,
                    inside_first,
                    outside_base: patched,
                    outside_delta: outside_base - patched,
                    outside_last: patched + outside_points[edge] - 1,
                    outside_first,
                };
                (0, patched)
            } else {
                (inside_base, outside_base)
            };
            if ring == 1 {
                let outer = &p.edges[edge];
                m.stitch_transition(ib, inside.half_points, inside.odd, ob, outer.half_points, outer.odd);
            } else {
                m.stitch_regular(true, Diagonals::Mirrored, inside_points, ib, ob);
            }
            m.patch = Patch::None;
            outside_base += outside_points[edge] - 1;
            inside_base += inside_points - 1;
            outside_points[edge] = inside_points;
        }
    }
    if inside.odd {
        // The innermost ring: one triangle.
        m.triangle(outside_base, outside_base + 1, outside_base + 2);
    }
}

/// A quad patch (QuadGeneratePoints, QuadGenerateConnectivity): edges
/// u = 0, v = 0, u = 1, v = 1 clockwise from (0, 1), rings inside them
/// on the inside factors' points, and in the middle a strip of quads
/// (the shorter axis odd) or a row of points (even).
fn quad(m: &mut Mesh, p: &Processed) {
    if p.minimum {
        m.point(0, 0);
        m.point(FXP_ONE, 0);
        m.point(FXP_ONE, FXP_ONE);
        m.point(0, FXP_ONE);
        if m.connect {
            m.triangle(0, 1, 3);
            m.triangle(1, 2, 3);
        }
        return;
    }
    for (edge, axis) in p.edges.iter().enumerate() {
        let end = axis.points as i32 - 1;
        for q in 0..end {
            let at = at(axis, if edge == 1 || edge == 2 { q } else { end - q });
            match edge {
                0 => m.point(0, at),
                1 => m.point(at, 0),
                2 => m.point(FXP_ONE, at),
                _ => m.point(at, FXP_ONE),
            }
        }
    }
    let axes = p.inside;
    let (iu, iv) = (axes[0], axes[1]);
    let n = [iu.points as i32, iv.points as i32];
    let outer_points = m.points.len() as i32;
    let rings = n[0].min(n[1]) >> 1;
    for ring in 1..rings {
        let end = [n[0] - 1 - ring, n[1] - 1 - ring];
        for edge in 0..4 {
            // The axis across the side (constant along it) and along it.
            let (across, along) = (edge & 1, (edge + 1) & 1);
            let perp = at(&axes[across], if edge < 2 { ring } else { end[across] });
            for q in ring..end[along] {
                let at = at(&axes[along], if edge == 1 || edge == 2 { q } else { end[along] - (q - ring) });
                if along == 1 { m.point(perp, at) } else { m.point(at, perp) }
            }
        }
    }
    // Even: the innermost "ring" is a row of points along the longer axis.
    if n[0] > n[1] && !iv.odd {
        for q in rings..=n[0] - 1 - rings {
            m.point(at(&iu, q), FXP_HALF);
        }
    } else if n[1] >= n[0] && !iu.odd {
        for q in (rings..=n[1] - 1 - rings).rev() {
            m.point(FXP_HALF, at(&iv, q));
        }
    }
    if !m.connect {
        return;
    }
    let rows = [(n[0] + 1) >> 1, (n[1] + 1) >> 1];
    let rings = rows[0].min(rows[1]);
    // The ring that is that row of points, by the axis a side runs along.
    let degenerate = [if iv.odd { -1 } else { rows[1] - 1 }, if iu.odd { -1 } else { rows[0] - 1 }];
    let mut outside_points: [i32; 4] = core::array::from_fn(|k| p.edges[k].points as i32);
    let (mut inside_base, mut outside_base) = (outer_points, 0);
    for ring in 1..rings {
        let inside_points = [n[0] - 2 * ring, n[1] - 2 * ring];
        let (inside_first, outside_first) = (inside_base, outside_base);
        for edge in 0..4 {
            let along = (edge + 1) & 1;
            let flat = ring == degenerate[along];
            let (ib, ob) = if edge == 3 && flat {
                // Back along the row of points to its start.
                let base = inside_base + 1;
                m.patch = Patch::Invert { base, corner: outside_base + outside_points[edge] - 1, replacement: outside_first, end: (base << 1) - 1 };
                (base, outside_base)
            } else if edge == 3 {
                let patched = inside_points[along];
                m.patch = Patch::Wrap {
                    inside_delta: inside_base,
                    inside_last: inside_points[along] - 1,
                    inside_first,
                    outside_base: patched,
                    outside_delta: outside_base - patched,
                    outside_last: patched + outside_points[edge] - 1,
                    outside_first,
                };
                (0, patched)
            } else if edge == 2 && flat {
                m.patch = Patch::Invert { base: inside_base, corner: -1, replacement: -1, end: inside_base << 1 };
                (inside_base, outside_base)
            } else {
                (inside_base, outside_base)
            };
            if ring == 1 {
                let outer = &p.edges[edge];
                m.stitch_transition(ib, axes[along].half_points, axes[along].odd, ob, outer.half_points, outer.odd);
            } else {
                m.stitch_regular(true, Diagonals::Mirrored, inside_points[along], ib, ob);
            }
            m.patch = Patch::None;
            outside_base += outside_points[edge] - 1;
            if edge == 2 && flat {
                inside_base -= inside_points[along] - 1;
            } else {
                inside_base += inside_points[along] - 1;
            }
            outside_points[edge] = inside_points[along];
        }
    }
    // The middle: a strip of quads when the shorter axis is odd.
    if n[0] > n[1] && iv.odd {
        let quads = (((n[0] >> 1) - (n[1] >> 1)) << 1) + if iu.odd { 1 } else { 2 };
        let base = outside_base + quads + 2;
        m.patch = Patch::Invert { base, corner: base, replacement: outside_base, end: base + base + quads };
        m.stitch_regular(false, Diagonals::InsideToOutside, quads + 1, base, outside_base + 1);
        m.patch = Patch::None;
    } else if n[1] >= n[0] && iu.odd {
        let quads = (((n[1] >> 1) - (n[0] >> 1)) << 1) + if iv.odd { 1 } else { 2 };
        let base = outside_base + quads + 1;
        m.patch = Patch::Invert { base, corner: -1, replacement: -1, end: base + base + quads };
        let diagonals = if iv.odd { Diagonals::InsideToOutsideExceptMiddle } else { Diagonals::InsideToOutside };
        m.stitch_regular(false, diagonals, quads + 1, base, outside_base);
        m.patch = Patch::None;
    }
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
            t.points.push([u, v, 0.0]);
        }
        for i in 0..detail.len() as u32 - 1 {
            t.primitives.push(vec![first + i, first + i + 1]);
        }
    }
}

#[cfg(test)]
mod tests;
