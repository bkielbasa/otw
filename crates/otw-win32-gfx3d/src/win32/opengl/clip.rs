//! Clipping as OpenGL 1.x lays it out (spec 2.12, 2.6.2, 3.5.4): the
//! view volume's six planes and up to eight user clip planes
//! (glClipPlane, GL_CLIP_PLANEi; gl_ClipDistance and gl_ClipVertex with
//! a program), and polygons taken whole, with their edge flags, so that
//! glPolygonMode's GL_LINE and GL_POINT draw the edges and vertices a
//! program marked as boundary and not the triangles OTW cuts them into.
//!
//! A user plane (a, b, c, d) is kept in eye coordinates (glClipPlane
//! multiplies it by the inverse of the modelview matrix of the moment):
//! a vertex is inside when a·xe + b·ye + c·ze + d·we >= 0. Each vertex
//! carries its distance to each enabled plane; distances are linear in
//! clip space, so a vertex made by clipping gets the interpolated ones.
//!
//! Clipping a polygon keeps its edge flags as the specification says:
//! an edge cut off at a new vertex keeps its flag, and a new edge along
//! a clip plane is a boundary edge (drawn in GL_LINE).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use crate::win32::raster::Vertex;

/// GL_MAX_CLIP_PLANES (and GL_MAX_CLIP_DISTANCES).
pub const MAX_CLIP_PLANES: usize = 8;
/// GL_CLIP_PLANE0 (GL_CLIP_DISTANCE0): the planes are 0x3000-0x3007.
pub const GL_CLIP_PLANE0: u32 = 0x3000;
/// glPolygonOffset's switches, by what the polygon is drawn as.
pub const GL_POLYGON_OFFSET_POINT: u32 = 0x2A01;
pub const GL_POLYGON_OFFSET_LINE: u32 = 0x2A02;
pub const GL_POLYGON_OFFSET_FILL: u32 = 0x8037;
/// The smallest depth difference told apart (glPolygonOffset's unit):
/// that of a 24-bit depth buffer.
pub const DEPTH_RESOLUTION: f32 = 16_777_216.0;

/// A vertex being clipped: its clip position, the values interpolated
/// across it, its distances to the user clip planes, its edge flag (the
/// edge from it to the next vertex of its polygon is a boundary) and
/// its point size.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipVertex {
    pub clip: [f32; 4],
    pub values: Vec<f32>,
    pub user: [f32; MAX_CLIP_PLANES],
    pub edge: bool,
    pub size: f32,
}

impl ClipVertex {
    pub fn new(clip: [f32; 4], values: Vec<f32>) -> Self {
        ClipVertex { clip, values, user: [0.0; MAX_CLIP_PLANES], edge: true, size: 1.0 }
    }

    /// The vertex `t` of the way to `other` (its edge flag: `edge`).
    pub fn lerp(&self, other: &ClipVertex, t: f32, edge: bool) -> ClipVertex {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        ClipVertex {
            clip: core::array::from_fn(|i| mix(self.clip[i], other.clip[i])),
            values: self.values.iter().zip(&other.values).map(|(&a, &b)| mix(a, b)).collect(),
            user: core::array::from_fn(|i| mix(self.user[i], other.user[i])),
            edge,
            size: mix(self.size, other.size),
        }
    }

    /// Its distance inside plane `plane`: 0-5 the view volume's
    /// (-w <= x, y, z <= w), 6 on the user planes.
    fn distance(&self, plane: usize) -> f32 {
        let [x, y, z, w] = self.clip;
        match plane {
            0 => w + x,
            1 => w - x,
            2 => w + y,
            3 => w - y,
            4 => w + z,
            5 => w - z,
            p => self.user[p - 6],
        }
    }

    /// Whether it is inside the view volume and the user planes.
    pub fn inside(&self, planes: Planes) -> bool {
        planes.list().all(|p| self.distance(p) >= 0.0)
    }
}

/// Which planes to clip against: the view volume's (or not: the
/// rasterizer clips to it itself) and a mask of the user planes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Planes {
    pub volume: bool,
    pub user: u8,
}

impl Planes {
    pub const VOLUME: Planes = Planes { volume: true, user: 0 };

    fn list(self) -> impl Iterator<Item = usize> {
        let volume = if self.volume { 0..6 } else { 0..0 };
        volume.chain((0..MAX_CLIP_PLANES).filter(move |i| self.user & (1 << i) != 0).map(|i| i + 6))
    }
}

/// A polygon clipped (Sutherland-Hodgman, one plane after another),
/// with its edge flags (spec 2.12).
pub fn clip_polygon(polygon: &[ClipVertex], planes: Planes) -> Vec<ClipVertex> {
    let mut out = polygon.to_vec();
    for plane in planes.list() {
        if out.is_empty() {
            break;
        }
        if out.iter().all(|v| v.distance(plane) >= 0.0) {
            continue;
        }
        let input = core::mem::take(&mut out);
        for i in 0..input.len() {
            let a = &input[i];
            let b = &input[(i + 1) % input.len()];
            let (da, db) = (a.distance(plane), b.distance(plane));
            if da >= 0.0 {
                out.push(a.clone());
            }
            if (da >= 0.0) != (db >= 0.0) {
                // Going out: the new vertex starts the edge along the
                // plane, a boundary. Coming in: it starts what is left of
                // a's edge, which keeps a's flag.
                let edge = da >= 0.0 || a.edge;
                out.push(a.lerp(b, da / (da - db), edge));
            }
        }
    }
    out
}

/// A line clipped; None when none of it is inside.
pub fn clip_line(a: &ClipVertex, b: &ClipVertex, planes: Planes) -> Option<(ClipVertex, ClipVertex)> {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for plane in planes.list() {
        let (da, db) = (a.distance(plane), b.distance(plane));
        if da < 0.0 && db < 0.0 {
            return None;
        }
        if da < 0.0 {
            t0 = t0.max(da / (da - db));
        } else if db < 0.0 {
            t1 = t1.min(da / (da - db));
        }
    }
    (t0 <= t1).then(|| (a.lerp(b, t0, a.edge), a.lerp(b, t1, a.edge)))
}

/// The polygons, lines and points of `mode`'s `n` vertices, by index:
/// polygons whole (a quad stays four vertices) with the vertex flat
/// values come from, lines with whether the stipple restarts at them.
pub struct Primitives {
    pub points: Vec<usize>,
    pub lines: Vec<(usize, usize, bool)>,
    pub polygons: Vec<(Vec<usize>, usize)>,
}

pub fn primitives(mode: u32, n: usize) -> Primitives {
    primitives_by(mode, n, false)
}

/// `primitives`, each polygon's provoking vertex by glProvokingVertex
/// (`first`: GL_FIRST_VERTEX_CONVENTION; quads follow it too).
pub fn primitives_by(mode: u32, n: usize, first: bool) -> Primitives {
    let pick = |f: usize, l: usize| if first { f } else { l };
    let mut p = Primitives { points: Vec::new(), lines: Vec::new(), polygons: Vec::new() };
    match mode {
        GL_POINTS => p.points.extend(0..n),
        GL_LINES => p.lines.extend((0..n / 2).map(|i| (2 * i, 2 * i + 1, true))),
        GL_LINE_STRIP | GL_LINE_LOOP => {
            p.lines.extend((1..n).map(|i| (i - 1, i, i == 1)));
            if mode == GL_LINE_LOOP && n > 1 {
                p.lines.push((n - 1, 0, n == 2));
            }
        }
        GL_TRIANGLES => p.polygons.extend((0..n / 3).map(|i| (vec![3 * i, 3 * i + 1, 3 * i + 2], pick(3 * i, 3 * i + 2)))),
        GL_TRIANGLE_STRIP => {
            for i in 2..n {
                p.polygons.push((if i % 2 == 0 { vec![i - 2, i - 1, i] } else { vec![i - 1, i - 2, i] }, pick(i - 2, i)));
            }
        }
        GL_TRIANGLE_FAN => p.polygons.extend((2..n).map(|i| (vec![0, i - 1, i], pick(i - 1, i)))),
        GL_QUADS => p.polygons.extend((0..n / 4).map(|q| ((4 * q..4 * q + 4).collect(), pick(4 * q, 4 * q + 3)))),
        GL_QUAD_STRIP => p.polygons.extend((0..n.saturating_sub(2) / 2).map(|q| (vec![2 * q, 2 * q + 1, 2 * q + 3, 2 * q + 2], pick(2 * q, 2 * q + 3)))),
        GL_POLYGON if n >= 3 => p.polygons.push(((0..n).collect(), 0)),
        _ => {}
    }
    p
}

/// What a polygon's vertices are drawn as, by its facing
/// (glPolygonMode).
pub fn polygon_mode(modes: [u32; 2], front: bool) -> u32 {
    modes[usize::from(!front)]
}

/// Twice a clipped polygon's signed area in normalized device
/// coordinates (y up): positive when it goes counter-clockwise.
pub fn area(polygon: &[ClipVertex]) -> f32 {
    let ndc = |v: &ClipVertex| {
        let w = if v.clip[3] != 0.0 { v.clip[3] } else { 1.0 };
        (v.clip[0] / w, v.clip[1] / w)
    };
    (0..polygon.len())
        .map(|i| {
            let (p, q) = (ndc(&polygon[i]), ndc(&polygon[(i + 1) % polygon.len()]));
            p.0 * q.1 - q.0 * p.1
        })
        .sum()
}

/// The per-vertex data a draw's primitives are clipped and outlined by,
/// next to its transformed vertices: the user planes enabled, each
/// vertex's distances to them, and edge flags (empty: all on); and
/// whether a back-facing polygon takes its vertices' back colours:
/// the fixed function's two-sided lighting leaves each vertex's back
/// colour as its last four values; a vertex shader's gl_BackColor and
/// gl_BackSecondaryColor are where `back` says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extras {
    pub planes: u8,
    pub distances: Vec<[f32; MAX_CLIP_PLANES]>,
    pub edges: Vec<bool>,
    pub two_side: bool,
    /// With `two_side`: the (front, back) offsets of four values each a
    /// back-facing polygon copies back over front. Empty: the last four
    /// over the first four (the fixed function's layout).
    pub back: Vec<(usize, usize)>,
    /// Which of the vertices given each vertex of the draw is (#2979);
    /// empty: each its own. Set only when nothing above is.
    pub order: Vec<u32>,
}

impl Extras {
    /// How many vertices the draw has, `given` of them different.
    pub fn count(&self, given: usize) -> usize {
        if self.order.is_empty() { given } else { self.order.len() }
    }

    /// Primitives of the draw's vertices as ones of the vertices given.
    pub fn name(&self, triangles: &mut [(usize, usize, usize, usize)], lines: &mut [(usize, usize)], points: &mut [usize]) {
        if self.order.is_empty() {
            return;
        }
        let of = |i: usize| self.order[i] as usize;
        triangles.iter_mut().for_each(|t| *t = (of(t.0), of(t.1), of(t.2), of(t.3)));
        lines.iter_mut().for_each(|l| *l = (of(l.0), of(l.1)));
        points.iter_mut().for_each(|p| *p = of(*p));
    }

    /// The (front, back) colour offsets of vertices of `n` values, when
    /// back faces take their back colours.
    pub fn back_colours(&self, n: usize) -> Vec<(usize, usize)> {
        if !self.two_side {
            return Vec::new();
        }
        if self.back.is_empty() {
            return if n >= 8 { vec![(0, n - 4)] } else { Vec::new() };
        }
        self.back.iter().copied().filter(|&(front, back)| front + 4 <= n && back + 4 <= n).collect()
    }

    pub fn edge(&self, i: usize) -> bool {
        self.edges.get(i).copied().unwrap_or(true)
    }

    pub fn distances(&self, i: usize) -> [f32; MAX_CLIP_PLANES] {
        self.distances.get(i).copied().unwrap_or([0.0; MAX_CLIP_PLANES])
    }
}

impl Context {
    /// The user clip planes enabled, as a mask.
    pub fn clip_planes_enabled(&self) -> u8 {
        (0..MAX_CLIP_PLANES).filter(|&i| self.is_enabled(GL_CLIP_PLANE0 + i as u32)).fold(0, |m, i| m | (1 << i))
    }

    /// glClipPlane: the plane in object coordinates, kept in eye
    /// coordinates (times the inverse of the modelview matrix).
    pub fn set_clip_plane(&mut self, plane: u32, equation: [f64; 4]) {
        let Some(i) = plane.checked_sub(GL_CLIP_PLANE0).map(|i| i as usize).filter(|&i| i < MAX_CLIP_PLANES) else {
            return self.set_error(GL_INVALID_ENUM);
        };
        let modelview = *self.modelview.last().unwrap_or(&IDENTITY);
        let inverse = super::shading::invert(&modelview);
        // A row vector times the inverse: p' = p M^-1 (column-major m[c * 4 + r]).
        let p = equation.map(|v| v as f32);
        self.clip_planes[i] = core::array::from_fn(|column| (0..4).map(|row| p[row] * inverse[column * 4 + row]).sum());
    }

    /// A clipped polygon's steepest window depth slope, the m of
    /// glPolygonOffset: max(|dz/dx|, |dz/dy|) of its plane in window
    /// coordinates (Newell's normal, so any polygon of three or more
    /// corners); 0 for one seen edge-on.
    pub fn depth_slope(&self, polygon: &[ClipVertex]) -> f32 {
        let [vx, vy, vw, vh] = self.viewport;
        let (near, far) = self.depth_range;
        let window = |v: &ClipVertex| -> [f64; 3] {
            let w = if v.clip[3] != 0.0 { v.clip[3] } else { 1.0 };
            let ndc = [v.clip[0] / w, v.clip[1] / w, v.clip[2] / w].map(f64::from);
            [
                f64::from(vx) + (ndc[0] + 1.0) * 0.5 * f64::from(vw),
                f64::from(vy) + (ndc[1] + 1.0) * 0.5 * f64::from(vh),
                f64::from(near) + (ndc[2] + 1.0) * 0.5 * f64::from(far - near),
            ]
        };
        let points: Vec<[f64; 3]> = polygon.iter().map(window).collect();
        let mut normal = [0.0f64; 3];
        for i in 0..points.len() {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            normal[0] += (a[1] - b[1]) * (a[2] + b[2]);
            normal[1] += (a[2] - b[2]) * (a[0] + b[0]);
            normal[2] += (a[0] - b[0]) * (a[1] + b[1]);
        }
        if normal[2].abs() < 1e-12 {
            return 0.0;
        }
        (normal[0] / normal[2]).abs().max((normal[1] / normal[2]).abs()) as f32
    }

    /// The distances of a vertex at eye position `eye` to the enabled
    /// user planes (`planes` the mask).
    pub fn eye_distances(&self, planes: u8, eye: [f32; 4]) -> [f32; MAX_CLIP_PLANES] {
        core::array::from_fn(|i| {
            if planes & (1 << i) == 0 {
                return 0.0;
            }
            let p = self.clip_planes[i];
            p[0] * eye[0] + p[1] * eye[1] + p[2] * eye[2] + p[3] * eye[3]
        })
    }
}

/// A draw's primitives clipped to the user planes and outlined
/// (`Context::assemble`): its vertices again, and what to draw of them.
#[derive(Debug, Default)]
pub struct Assembled {
    pub vertices: Vec<Vertex>,
    pub sizes: Vec<f32>,
    pub points: Vec<usize>,
    pub lines: Vec<(usize, usize)>,
    /// (a, b, c, provoking), as `Context::begin_pass` has them.
    pub triangles: Vec<(usize, usize, usize, usize)>,
    /// Each point's and line's window depth offset and facing (a
    /// polygon's vertex or edge: its polygon offset, GL_POLYGON_OFFSET_
    /// POINT or _LINE, and its facing; else none, and front).
    pub point_info: Vec<(f32, bool)>,
    pub line_info: Vec<(f32, bool)>,
}

impl Assembled {
    fn push(&mut self, v: &ClipVertex) -> usize {
        self.vertices.push(Vertex::new(v.clip, v.values.clone()));
        self.sizes.push(v.size);
        self.vertices.len() - 1
    }
}

/// `values`' flat ones (by `flat`) replaced by `from`'s.
fn take_flat(values: &mut [f32], from: &[f32], flat: &[bool]) {
    for (i, slot) in values.iter_mut().enumerate() {
        if flat.get(i).copied().unwrap_or(false) {
            if let Some(&v) = from.get(i) {
                *slot = v;
            }
        }
    }
}

impl Context {
    /// `mode`'s primitives of transformed vertices taken whole: points
    /// and lines clipped to the user planes, polygons clipped to the
    /// view volume and the user planes, culled, and drawn by
    /// glPolygonMode of their facing: filled (a fan of triangles), as
    /// their boundary edges or as the vertices that start one. Values
    /// drawn flat (`flat`) are the provoking vertex's throughout.
    pub fn assemble(&self, mode: u32, transformed: &[Vertex], sizes: &[f32], flat: &[bool], extras: &Extras) -> Assembled {
        let corner = |i: usize| ClipVertex {
            clip: transformed[i].position,
            values: transformed[i].values.clone(),
            user: extras.distances(i),
            edge: extras.edge(i),
            size: sizes.get(i).copied().unwrap_or(1.0),
        };
        let user = Planes { volume: false, user: extras.planes };
        let all = Planes { volume: true, user: extras.planes };
        let prims = primitives_by(mode, transformed.len(), self.provoking_first);
        let mut out = Assembled::default();
        for &i in &prims.points {
            let v = corner(i);
            if v.inside(user) {
                let at = out.push(&v);
                out.points.push(at);
                out.point_info.push((0.0, true));
            }
        }
        for &(a, b, _) in &prims.lines {
            // Flat values are the provoking (by glProvokingVertex) end's,
            // at both.
            let (mut first, mut second) = (corner(a), corner(b));
            let provoking = if self.provoking_first { a } else { b };
            take_flat(&mut first.values, &transformed[provoking].values, flat);
            take_flat(&mut second.values, &transformed[provoking].values, flat);
            if let Some((p, q)) = clip_line(&first, &second, user) {
                let (p, q) = (out.push(&p), out.push(&q));
                out.lines.push((p, q));
                out.line_info.push((0.0, true));
            }
        }
        let cull = self.is_enabled(GL_CULL_FACE);
        // Two-sided lighting: a back colour is flat where its front
        // colour is.
        let swaps = transformed.first().map_or(Vec::new(), |v| extras.back_colours(v.values.len()));
        let back_flat: Vec<bool>;
        let flat = match transformed.first().filter(|_| !swaps.is_empty()) {
            Some(v) => {
                let mut f = flat.to_vec();
                f.resize(f.len().max(v.values.len()), false);
                for &(front, back) in &swaps {
                    for i in 0..4 {
                        f[back + i] = f[front + i];
                    }
                }
                back_flat = f;
                &back_flat[..]
            }
            None => flat,
        };
        let units = self.polygon_offset.1 / DEPTH_RESOLUTION;
        for (polygon, provoking) in &prims.polygons {
            let corners: Vec<ClipVertex> = polygon
                .iter()
                .map(|&i| {
                    let mut v = corner(i);
                    take_flat(&mut v.values, &transformed[*provoking].values, flat);
                    v
                })
                .collect();
            let mut clipped = clip_polygon(&corners, all);
            if clipped.len() < 3 {
                continue;
            }
            let front = (area(&clipped) > 0.0) == (self.front_face != GL_CW);
            if cull {
                let culled = match self.cull_mode {
                    GL_FRONT => front,
                    GL_FRONT_AND_BACK => true,
                    _ => !front,
                };
                if culled {
                    continue;
                }
            }
            if !front {
                for v in clipped.iter_mut() {
                    for &(to, from) in &swaps {
                        if from + 4 <= v.values.len() && to + 4 <= v.values.len() {
                            v.values.copy_within(from..from + 4, to);
                        }
                    }
                }
            }
            let mode = polygon_mode(self.polygon_mode, front);
            // glPolygonOffset for the polygon drawn as points or lines
            // (filled ones: the rasterizer's, a triangle at a time).
            let offset_on = match mode {
                GL_POINT => self.is_enabled(GL_POLYGON_OFFSET_POINT),
                GL_LINE => self.is_enabled(GL_POLYGON_OFFSET_LINE),
                _ => false,
            };
            let offset = if offset_on { self.polygon_offset.0 * self.depth_slope(&clipped) + units } else { 0.0 };
            match mode {
                GL_POINT => {
                    for v in clipped.iter().filter(|v| v.edge) {
                        let at = out.push(v);
                        out.points.push(at);
                        out.point_info.push((offset, front));
                    }
                }
                GL_LINE => {
                    for i in 0..clipped.len() {
                        if clipped[i].edge {
                            let (p, q) = (out.push(&clipped[i]), out.push(&clipped[(i + 1) % clipped.len()]));
                            out.lines.push((p, q));
                            out.line_info.push((offset, front));
                        }
                    }
                }
                _ => {
                    let base = out.vertices.len();
                    for v in &clipped {
                        out.push(v);
                    }
                    for i in 1..clipped.len() - 1 {
                        out.triangles.push((base, base + i, base + i + 1, base + i + 1));
                    }
                }
            }
        }
        out
    }
}
