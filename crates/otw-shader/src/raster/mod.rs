//! The software rasterizer behind OTW's OpenGL (`opengl32`) and Direct3D 11
//! (`d3d11`): clipping in homogeneous space, the viewport transform,
//! triangles with the top-left fill rule on a 1/256-pixel grid,
//! perspective-correct interpolation of any number of values, lines and
//! points, and the per-pixel tests both APIs share (depth comparison,
//! blending) and texture filtering.
//!
//! The rasterizer only finds which pixels a primitive covers and what its
//! interpolated values are there: the caller shades each fragment and does
//! the depth test and the write (`Fragment`), so OpenGL's fixed-function
//! pipeline and Direct3D's pixel shaders share it. Window coordinates are
//! top-down for both (OpenGL's viewport and scissor are turned over by its
//! caller; its pictures are turned back when read).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod extent;
#[cfg(test)]
mod extent_tests;
pub mod quads;
pub mod spans;
pub mod texture;

/// How clip space maps to depth: OpenGL's `-w <= z <= w`, Direct3D's
/// `0 <= z <= w`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Convention {
    OpenGl,
    Direct3D,
}

/// Which side of triangles is not drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cull {
    None,
    Front,
    Back,
    /// OpenGL's GL_FRONT_AND_BACK: no triangles at all (lines and points
    /// still).
    Both,
}

/// The viewport, in top-down window pixels, and its depth range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

/// A rectangle of pixels: `x0 <= x < x1`, `y0 <= y < y1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    pub fn intersect(&self, other: &Rect) -> Rect {
        Rect::new(self.x0.max(other.x0), self.y0.max(other.y0), self.x1.min(other.x1), self.y1.min(other.y1))
    }

    pub fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
}

/// How the triangles of a draw are set up.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub viewport: Viewport,
    /// Pixels that may be drawn: the target's, the scissor's.
    pub clip: Rect,
    pub convention: Convention,
    pub cull: Cull,
    /// Whether a triangle whose corners go counter-clockwise on the screen
    /// faces front (OpenGL's default; Direct3D's is clockwise).
    pub front_ccw: bool,
    /// Values taken from the provoking vertex rather than interpolated
    /// (by index; shorter than the values: the rest interpolate).
    pub flat: Vec<bool>,
    /// Values interpolated linearly in screen space (Direct3D's
    /// `noperspective`), by index.
    pub linear: Vec<bool>,
    /// Draw triangles as their edges (wireframe).
    pub wireframe: bool,
    /// Samples a pixel: 1 at its centre, 2 or 4 at the standard
    /// positions (`sample_positions`), each covered or not on its own.
    pub samples: u32,
    /// Added to each triangle's window depth: `depth_bias`, and
    /// `slope_bias` times its steepest depth slope (OpenGL's polygon
    /// offset: units times the depth's resolution, and the factor).
    pub depth_bias: f32,
    pub slope_bias: f32,
    /// Direct3D's bias for a floating-point depth buffer: `depth_bias`
    /// counts steps of the float at the primitive's largest depth,
    /// 2^(exponent - 23), rather than being a depth itself.
    pub float_bias: bool,
    /// Direct3D's DepthBiasClamp: the bias no more than it when it is
    /// above 0, no less when below; 0 leaves the bias as it is.
    pub bias_clamp: f32,
}

impl Setup {
    /// Drawing over all of a `width` x `height` target.
    pub fn new(convention: Convention, width: u32, height: u32) -> Self {
        Self {
            viewport: Viewport { x: 0.0, y: 0.0, width: width as f32, height: height as f32, min_depth: 0.0, max_depth: 1.0 },
            clip: Rect::new(0, 0, width as i32, height as i32),
            convention,
            cull: Cull::None,
            front_ccw: convention == Convention::OpenGl,
            flat: Vec::new(),
            linear: Vec::new(),
            wireframe: false,
            samples: 1,
            depth_bias: 0.0,
            slope_bias: 0.0,
            float_bias: false,
            bias_clamp: 0.0,
        }
    }
}

/// A vertex as the vertex stage left it: its clip-space position and the
/// values to interpolate.
#[derive(Clone, Debug, PartialEq)]
pub struct Vertex {
    pub position: [f32; 4],
    pub values: Vec<f32>,
}

impl Vertex {
    pub fn new(position: [f32; 4], values: Vec<f32>) -> Self {
        Self { position, values }
    }
}

/// A pixel a primitive covers.
#[derive(Debug)]
pub struct Fragment<'a> {
    pub x: i32,
    pub y: i32,
    /// Window depth (after the depth range).
    pub z: f32,
    /// 1/w of the position (Direct3D's SV_Position.w).
    pub inv_w: f32,
    pub front: bool,
    pub values: &'a [f32],
    /// The samples it covers (bit n: sample n); all bits when the pixel
    /// is sampled at its centre only.
    pub mask: u32,
    /// How the depth changes a pixel to the right and down: a sample's
    /// own depth off the centre.
    pub dz: [f32; 2],
}

/// Every sample covered (a pixel sampled at its centre).
pub const ALL_SAMPLES: u32 = u32::MAX;

/// The standard sample positions (Direct3D's, which OpenGL drivers
/// share), as fractions of a pixel from its top left: 1 at the centre,
/// 2 and 4 rotated grids.
pub fn sample_positions(samples: u32) -> &'static [(f32, f32)] {
    match samples {
        2 => &[(0.75, 0.75), (0.25, 0.25)],
        4 => &[(0.375, 0.125), (0.875, 0.375), (0.125, 0.625), (0.625, 0.875)],
        _ => &[(0.5, 0.5)],
    }
}

/// Window position of a vertex: x, y (top-down pixels), z, 1/w.
#[derive(Clone, Copy, Debug)]
struct Screen {
    x: f32,
    y: f32,
    z: f32,
    inv_w: f32,
}

fn to_screen(setup: &Setup, p: [f32; 4]) -> Screen {
    let inv_w = if p[3] != 0.0 { 1.0 / p[3] } else { 0.0 };
    let (nx, ny, nz) = (p[0] * inv_w, p[1] * inv_w, p[2] * inv_w);
    let vp = &setup.viewport;
    let depth01 = match setup.convention {
        Convention::OpenGl => (nz + 1.0) * 0.5,
        Convention::Direct3D => nz,
    };
    Screen {
        x: vp.x + (nx + 1.0) * 0.5 * vp.width,
        y: vp.y + (1.0 - ny) * 0.5 * vp.height,
        z: vp.min_depth + depth01 * (vp.max_depth - vp.min_depth),
        inv_w,
    }
}

/// A clip-space position's window x and y, as `to_screen` has them.
fn to_screen_xy(viewport: &Viewport, p: [f32; 4]) -> (f32, f32) {
    let inv_w = if p[3] != 0.0 { 1.0 / p[3] } else { 0.0 };
    let (nx, ny) = (p[0] * inv_w, p[1] * inv_w);
    let vp = viewport;
    (vp.x + (nx + 1.0) * 0.5 * vp.width, vp.y + (1.0 - ny) * 0.5 * vp.height)
}

/// The clip planes, as distances (inside when >= 0).
/// Where a clip-space position lands: x and y in pixels from the top
/// left, as triangles are rasterized; None outside the clip volume
/// (a triangle with such a corner is clipped first).
/// The window depth of a clip-space position (after the depth range).
pub fn window_depth(setup: &Setup, p: [f32; 4]) -> f32 {
    to_screen(setup, p).z
}

pub fn on_screen(setup: &Setup, p: [f32; 4]) -> Option<(f32, f32)> {
    if !plane_distances(setup.convention, &p).iter().all(|&d| d >= 0.0) {
        return None;
    }
    let s = to_screen(setup, p);
    Some((s.x, s.y))
}

/// The pixels whose centres lie in [x0, x1) x [y0, y1) (screen
/// coordinates), as a rectangle two triangles that tile it cover: their
/// corners snapped to the rasterizer's grid, the left and top edges in.
pub fn covered(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
    let snap = |v: f32| (v * SUB).round() as i64;
    // The first pixel whose centre (p * 256 + 128) is on or past the edge.
    let first = |edge: i64| (edge - 128 + 255).div_euclid(256) as i32;
    Rect::new(first(snap(x0)), first(snap(y0)), first(snap(x1)), first(snap(y1)))
}

fn plane_distances(convention: Convention, p: &[f32; 4]) -> [f32; 6] {
    let near = match convention {
        Convention::OpenGl => p[2] + p[3],
        Convention::Direct3D => p[2],
    };
    [p[0] + p[3], p[3] - p[0], p[1] + p[3], p[3] - p[1], near, p[3] - p[2]]
}

fn lerp_vertex(a: &Vertex, b: &Vertex, t: f32) -> Vertex {
    let mut position = [0.0; 4];
    for i in 0..4 {
        position[i] = a.position[i] + (b.position[i] - a.position[i]) * t;
    }
    let values = a.values.iter().zip(&b.values).map(|(x, y)| x + (y - x) * t).collect();
    Vertex { position, values }
}

/// A polygon clipped to the view volume (Sutherland-Hodgman).
fn clip_polygon(convention: Convention, polygon: Vec<Vertex>) -> Vec<Vertex> {
    let mut current = polygon;
    for plane in 0..6 {
        if current.is_empty() {
            break;
        }
        let distances: Vec<f32> = current.iter().map(|v| plane_distances(convention, &v.position)[plane]).collect();
        if distances.iter().all(|&d| d >= 0.0) {
            continue;
        }
        let mut next = Vec::with_capacity(current.len() + 2);
        for i in 0..current.len() {
            let j = (i + 1) % current.len();
            let (di, dj) = (distances[i], distances[j]);
            if di >= 0.0 {
                next.push(current[i].clone());
            }
            if (di >= 0.0) != (dj >= 0.0) {
                let t = di / (di - dj);
                next.push(lerp_vertex(&current[i], &current[j], t));
            }
        }
        current = next;
    }
    current
}

/// A fragment's interpolated values: on the stack up to `Values::STACK`
/// (32 registers of four, all a Direct3D 11 pixel shader can take in),
/// on the heap past that. Every triangle in every band of a draw needs
/// one; on the heap that was an allocation and a free each, millions a
/// second under one lock in the bare-metal kernel (#390).
pub enum Values {
    Stack([f32; Values::STACK], usize),
    Heap(Vec<f32>),
}

impl Values {
    pub const STACK: usize = 128;

    pub fn new(count: usize) -> Self {
        if count <= Self::STACK {
            Values::Stack([0.0; Self::STACK], count)
        } else {
            Values::Heap(vec![0.0; count])
        }
    }

    pub fn as_mut_slice(&mut self) -> &mut [f32] {
        match self {
            Values::Stack(values, count) => &mut values[..*count],
            Values::Heap(values) => values,
        }
    }
}

/// Subpixel precision: 8 bits, as Direct3D.
const SUB: f32 = 256.0;

/// Draw a triangle. `provoking` is the vertex flat values come from.
pub fn triangle(setup: &Setup, vertices: [&Vertex; 3], provoking: usize, fragment: &mut dyn FnMut(&Fragment)) {
    if setup.cull == Cull::Both {
        return;
    }
    let inside = vertices.iter().all(|v| plane_distances(setup.convention, &v.position).iter().all(|&d| d >= 0.0));
    // Borrowed, not copied: a draw rasterizes every primitive in every
    // band it touches, and a copy here was a heap allocation each (#390).
    let flat_values: &[f32] = &vertices[provoking.min(2)].values;
    if inside {
        let mut screen = vertices.map(|v| to_screen(setup, v.position));
        if setup.depth_bias != 0.0 || setup.slope_bias != 0.0 {
            offset_screen(setup, &mut screen);
        }
        let values = vertices.map(|v| v.values.as_slice());
        raster_triangle(setup, screen, values, flat_values, fragment);
        return;
    }
    let polygon = clip_polygon(setup.convention, vertices.iter().map(|v| (*v).clone()).collect());
    if polygon.len() < 3 {
        return;
    }
    let mut screen: Vec<Screen> = polygon.iter().map(|v| to_screen(setup, v.position)).collect();
    if setup.depth_bias != 0.0 || setup.slope_bias != 0.0 {
        offset_screen(setup, &mut screen);
    }
    for i in 1..polygon.len() - 1 {
        raster_triangle(
            setup,
            [screen[0], screen[i], screen[i + 1]],
            [&polygon[0].values, &polygon[i].values, &polygon[i + 1].values],
            flat_values,
            fragment,
        );
    }
}

/// Whether the edge from a to b (fixed point, y down, the triangle's
/// inside on its right as seen going around clockwise) is a top or a left
/// edge: pixels exactly on it belong to the triangle.
fn top_left(ax: i64, ay: i64, bx: i64, by: i64) -> bool {
    let (dx, dy) = (bx - ax, by - ay);
    (dy == 0 && dx > 0) || dy < 0
}

/// The pixels of a triangle (corners `x`, `y` in 1/256 pixels, edges
/// as `raster_triangle`'s) with the samples each covers, by the fill
/// rule at each sample on its own, and the edge functions at the
/// pixel's centre (inside the triangle or not), as multisampling shades
/// once a pixel. Out of line: the single-sample loop stays as it was.
#[inline(never)]
fn cover_samples(samples: u32, bounds: &Rect, x: [i64; 3], y: [i64; 3], bias: [i64; 3], emit: &mut dyn FnMut(i32, i32, [i64; 3], u32)) {
    let edges = [(1usize, 2usize), (2, 0), (0, 1)];
    let edge = |(a, b): (usize, usize), px: i64, py: i64| (x[b] - x[a]) * (py - y[a]) - (y[b] - y[a]) * (px - x[a]);
    let mut offsets = [(0i64, 0i64); 32];
    let positions = sample_positions(samples);
    for (slot, &(ox, oy)) in offsets.iter_mut().zip(positions) {
        *slot = ((ox * 256.0) as i64, (oy * 256.0) as i64);
    }
    let offsets = &offsets[..positions.len()];
    for py in bounds.y0..bounds.y1 {
        for px in bounds.x0..bounds.x1 {
            let mut mask = 0u32;
            for (k, &(ox, oy)) in offsets.iter().enumerate() {
                let (sx, sy) = (px as i64 * 256 + ox, py as i64 * 256 + oy);
                if (0..3).all(|i| edge(edges[i], sx, sy) + bias[i] >= 0) {
                    mask |= 1 << k;
                }
            }
            if mask == 0 {
                continue;
            }
            let (cx, cy) = (px as i64 * 256 + 128, py as i64 * 256 + 128);
            emit(px, py, [edge(edges[0], cx, cy), edge(edges[1], cx, cy), edge(edges[2], cx, cy)], mask);
        }
    }
}

fn raster_triangle(setup: &Setup, s: [Screen; 3], values: [&[f32]; 3], flat_values: &[f32], fragment: &mut dyn FnMut(&Fragment)) {
    let fx = |v: f32| (v * SUB).round() as i64;
    let (mut x, mut y) = ([fx(s[0].x), fx(s[1].x), fx(s[2].x)], [fx(s[0].y), fx(s[1].y), fx(s[2].y)]);
    let mut order = [0usize, 1, 2];
    let mut area = (x[1] - x[0]) * (y[2] - y[0]) - (y[1] - y[0]) * (x[2] - x[0]);
    if area == 0 {
        return;
    }
    // Positive area: clockwise on the screen (y down).
    let clockwise = area > 0;
    let front = clockwise != setup.front_ccw;
    match setup.cull {
        Cull::Front if front => return,
        Cull::Back if !front => return,
        _ => {}
    }
    if setup.wireframe {
        for i in 0..3 {
            let j = (i + 1) % 3;
            raster_line(setup, s[i], s[j], values[i], values[j], flat_values, front, fragment);
        }
        return;
    }
    if area < 0 {
        x.swap(1, 2);
        y.swap(1, 2);
        order.swap(1, 2);
        area = -area;
    }
    let s = [s[order[0]], s[order[1]], s[order[2]]];
    let values = [values[order[0]], values[order[1]], values[order[2]]];
    // Bounding box, in whole pixels, within the clip rectangle.
    let min_x = ((*x.iter().min().unwrap_or(&0)) >> 8) as i32;
    let max_x = ((*x.iter().max().unwrap_or(&0) + 255) >> 8) as i32;
    let min_y = ((*y.iter().min().unwrap_or(&0)) >> 8) as i32;
    let max_y = ((*y.iter().max().unwrap_or(&0) + 255) >> 8) as i32;
    let bounds = Rect::new(min_x, min_y, max_x + 1, max_y + 1).intersect(&setup.clip);
    if bounds.is_empty() {
        return;
    }
    // Edges: e0 opposite vertex 0 (from 1 to 2), e1 from 2 to 0, e2 from 0 to 1.
    let edges = [(1usize, 2usize), (2, 0), (0, 1)];
    let bias: [i64; 3] = edges.map(|(a, b)| if top_left(x[a], y[a], x[b], y[b]) { 0 } else { -1 });
    let edge = |(a, b): (usize, usize), px: i64, py: i64| (x[b] - x[a]) * (py - y[a]) - (y[b] - y[a]) * (px - x[a]);
    let count = values[0].len().min(values[1].len()).min(values[2].len());
    let mut out = Values::new(count);
    let out = out.as_mut_slice();
    let inv_area = 1.0 / area as f64;
    // The depth's change a pixel across and down (the edge functions'
    // slopes, 256 steps a pixel), for samples off the centre.
    let dz = if setup.samples > 1 {
        let slope = |dx: bool| -> f32 {
            (0..3)
                .map(|i| {
                    let (a, b) = edges[i];
                    let d = if dx { -(y[b] - y[a]) } else { x[b] - x[a] };
                    (d as f64 * 256.0 * inv_area) as f32 * s[i].z
                })
                .sum()
        };
        [slope(true), slope(false)]
    } else {
        [0.0; 2]
    };
    // A macro, not a closure: the single-sample loop below is the one
    // every program runs, and stays the loop it was (#199).
    macro_rules! emit {
        ($px:expr, $py:expr, $e:expr, $mask:expr) => {{
        let (px, py, e, mask): (i32, i32, [i64; 3], u32) = ($px, $py, $e, $mask);
        let l = [(e[0] as f64 * inv_area) as f32, (e[1] as f64 * inv_area) as f32, (e[2] as f64 * inv_area) as f32];
        let z = l[0] * s[0].z + l[1] * s[1].z + l[2] * s[2].z;
        let p = [l[0] * s[0].inv_w, l[1] * s[1].inv_w, l[2] * s[2].inv_w];
        let inv_w = p[0] + p[1] + p[2];
        let w = if inv_w != 0.0 { 1.0 / inv_w } else { 0.0 };
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = if setup.flat.get(i).copied().unwrap_or(false) {
                flat_values.get(i).copied().unwrap_or(0.0)
            } else if setup.linear.get(i).copied().unwrap_or(false) {
                l[0] * values[0][i] + l[1] * values[1][i] + l[2] * values[2][i]
            } else {
                (p[0] * values[0][i] + p[1] * values[1][i] + p[2] * values[2][i]) * w
            };
        }
        fragment(&Fragment { x: px, y: py, z, inv_w, front, values: &out, mask, dz });
        }};
    }
    if setup.samples > 1 {
        let mut at = |px: i32, py: i32, e: [i64; 3], mask: u32| emit!(px, py, e, mask);
        cover_samples(setup.samples, &bounds, x, y, bias, &mut at);
        return;
    }
    for py in bounds.y0..bounds.y1 {
        let cy = py as i64 * 256 + 128;
        for px in bounds.x0..bounds.x1 {
            let cx = px as i64 * 256 + 128;
            let e = [edge(edges[0], cx, cy), edge(edges[1], cx, cy), edge(edges[2], cx, cy)];
            if e[0] + bias[0] < 0 || e[1] + bias[1] < 0 || e[2] + bias[2] < 0 {
                continue;
            }
            emit!(px, py, e, ALL_SAMPLES);
        }
    }
}

/// Polygon offset: the corners moved by `depth_bias`, and
/// `slope_bias` times the steeper of the depth's slopes on the screen
/// (max(|dz/dx|, |dz/dy|)) of the plane through them, all of a
/// polygon's triangles the same. Done here, before `raster_triangle`,
/// so that its loops stay as they compiled before.
#[cold]
#[inline(never)]
fn offset_screen(setup: &Setup, s: &mut [Screen]) {
    let mut slope = 0.0;
    if setup.slope_bias != 0.0 {
        slope = (2..s.len())
            .find_map(|i| {
                let (ax, ay, az) = (s[i - 1].x - s[0].x, s[i - 1].y - s[0].y, s[i - 1].z - s[0].z);
                let (bx, by, bz) = (s[i].x - s[0].x, s[i].y - s[0].y, s[i].z - s[0].z);
                let area = ax * by - ay * bx;
                (area.abs() > 1e-6).then(|| ((az * by - bz * ay) / area).abs().max(((bz * ax - az * bx) / area).abs()))
            })
            .unwrap_or(0.0);
    }
    let largest = s.iter().fold(0.0f32, |m, c| m.max(c.z.abs()));
    let bias = depth_offset(setup, largest, slope);
    for corner in s.iter_mut() {
        corner.z += bias;
    }
}

/// The depth offset of a primitive whose largest window depth is
/// `largest`, its depth slope `slope` (0 for a line or point): the
/// constant bias (for a floating-point depth buffer in steps of the
/// largest depth's float), plus the slope's share, then clamped
/// (Direct3D 11's functional spec, "Depth Bias").
pub fn depth_offset(setup: &Setup, largest: f32, slope: f32) -> f32 {
    let constant = if setup.float_bias {
        setup.depth_bias * float_step(largest)
    } else {
        setup.depth_bias
    };
    let bias = constant + setup.slope_bias * slope;
    if setup.bias_clamp > 0.0 {
        bias.min(setup.bias_clamp)
    } else if setup.bias_clamp < 0.0 {
        bias.max(setup.bias_clamp)
    } else {
        bias
    }
}

/// 2^(e - 23) for the exponent e of `z` (a step of its last mantissa
/// bit; a zero or denormal as the smallest normal exponent).
pub fn float_step(z: f32) -> f32 {
    // The biased exponent less 23: 2^(e - 127 - 23), a normal float down
    // to 2^-126, a denormal below.
    let power = ((z.to_bits() >> 23) & 0xFF).max(1) as i32 - 23;
    if power >= 1 {
        f32::from_bits((power as u32) << 23)
    } else {
        f32::from_bits(1 << (power + 22))
    }
}

/// Draw a line from `a` to `b` (one pixel wide).
pub fn line(setup: &Setup, a: &Vertex, b: &Vertex, provoking: usize, fragment: &mut dyn FnMut(&Fragment)) {
    line_facing(setup, a, b, provoking, true, fragment);
}

/// `line`, its fragments facing as `front` says (an edge of a polygon
/// drawn as lines faces as the polygon does).
pub fn line_facing(setup: &Setup, a: &Vertex, b: &Vertex, provoking: usize, front: bool, fragment: &mut dyn FnMut(&Fragment)) {
    let flat_values: &[f32] = if provoking == 0 { &a.values } else { &b.values };
    // Clip the segment.
    let (da, db) = (plane_distances(setup.convention, &a.position), plane_distances(setup.convention, &b.position));
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for plane in 0..6 {
        let (p, q) = (da[plane], db[plane]);
        if p < 0.0 && q < 0.0 {
            return;
        }
        if p < 0.0 {
            t0 = t0.max(p / (p - q));
        } else if q < 0.0 {
            t1 = t1.min(p / (p - q));
        }
    }
    if t0 > t1 {
        return;
    }
    let (a, b) = (lerp_vertex(a, b, t0), lerp_vertex(a, b, t1));
    let (sa, sb) = (to_screen(setup, a.position), to_screen(setup, b.position));
    raster_line(setup, sa, sb, &a.values, &b.values, flat_values, front, fragment);
}

#[allow(clippy::too_many_arguments)]
fn raster_line(
    setup: &Setup,
    a: Screen,
    b: Screen,
    va: &[f32],
    vb: &[f32],
    flat_values: &[f32],
    front: bool,
    fragment: &mut dyn FnMut(&Fragment),
) {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let steps = dx.abs().max(dy.abs()).round() as i32;
    let count = va.len().min(vb.len());
    let mut out = Values::new(count);
    let out = out.as_mut_slice();
    // The last pixel is left out (as both APIs' diamond rule, roughly).
    let steps = steps.max(1);
    for step in 0..steps {
        let t = (step as f32 + 0.5) / steps as f32;
        let (x, y) = (a.x + dx * t, a.y + dy * t);
        let (px, py) = (x.floor() as i32, y.floor() as i32);
        if px < setup.clip.x0 || px >= setup.clip.x1 || py < setup.clip.y0 || py >= setup.clip.y1 {
            continue;
        }
        let inv_w = a.inv_w + (b.inv_w - a.inv_w) * t;
        let w = if inv_w != 0.0 { 1.0 / inv_w } else { 0.0 };
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = if setup.flat.get(i).copied().unwrap_or(false) {
                flat_values.get(i).copied().unwrap_or(0.0)
            } else if setup.linear.get(i).copied().unwrap_or(false) {
                va[i] + (vb[i] - va[i]) * t
            } else {
                (va[i] * a.inv_w + (vb[i] * b.inv_w - va[i] * a.inv_w) * t) * w
            };
        }
        let z = a.z + (b.z - a.z) * t;
        fragment(&Fragment { x: px, y: py, z, inv_w, front, values: &out, mask: ALL_SAMPLES, dz: [0.0; 2] });
    }
}

/// Draw a point `size` pixels wide.
pub fn point(setup: &Setup, v: &Vertex, size: f32, fragment: &mut dyn FnMut(&Fragment)) {
    point_facing(setup, v, size, true, fragment);
}

/// `point`, its fragments facing as `front` says (a vertex of a
/// polygon drawn as points faces as the polygon does).
pub fn point_facing(setup: &Setup, v: &Vertex, size: f32, front: bool, fragment: &mut dyn FnMut(&Fragment)) {
    if plane_distances(setup.convention, &v.position).iter().any(|&d| d < 0.0) {
        return;
    }
    let s = to_screen(setup, v.position);
    let half = size.max(1.0) * 0.5;
    let (x0, x1) = ((s.x - half + 0.5).floor() as i32, (s.x + half + 0.5).floor() as i32);
    let (y0, y1) = ((s.y - half + 0.5).floor() as i32, (s.y + half + 0.5).floor() as i32);
    let area = Rect::new(x0, y0, x1, y1).intersect(&setup.clip);
    for y in area.y0..area.y1 {
        for x in area.x0..area.x1 {
            fragment(&Fragment { x, y, z: s.z, inv_w: s.inv_w, front, values: &v.values, mask: ALL_SAMPLES, dz: [0.0; 2] });
        }
    }
}

/// A depth (or stencil) comparison: passes when `incoming` compares so to
/// `stored`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compare {
    Never,
    Less,
    Equal,
    LessEqual,
    Greater,
    NotEqual,
    GreaterEqual,
    Always,
}

impl Compare {
    pub fn test(self, incoming: f32, stored: f32) -> bool {
        match self {
            Compare::Never => false,
            Compare::Less => incoming < stored,
            Compare::Equal => incoming == stored,
            Compare::LessEqual => incoming <= stored,
            Compare::Greater => incoming > stored,
            Compare::NotEqual => incoming != stored,
            Compare::GreaterEqual => incoming >= stored,
            Compare::Always => true,
        }
    }

    /// From the numbering both APIs nearly share: OpenGL's GL_NEVER
    /// (0x200) + n, Direct3D's D3D11_COMPARISON_NEVER (1) + n.
    pub fn from_index(n: u32) -> Compare {
        [
            Compare::Never,
            Compare::Less,
            Compare::Equal,
            Compare::LessEqual,
            Compare::Greater,
            Compare::NotEqual,
            Compare::GreaterEqual,
            Compare::Always,
        ][(n & 7) as usize]
    }
}

/// What a blend multiplies a colour by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Factor {
    Zero,
    One,
    SrcColor,
    InvSrcColor,
    SrcAlpha,
    InvSrcAlpha,
    DstAlpha,
    InvDstAlpha,
    DstColor,
    InvDstColor,
    SrcAlphaSaturate,
    Constant,
    InvConstant,
    ConstantAlpha,
    InvConstantAlpha,
    /// Dual-source blending (D3D11_BLEND_SRC1_*, GL's
    /// EXT_blend_func_extended): the pixel shader's second output, the one
    /// for the same target (SV_Target1 blended into target 0).
    Src1Color,
    InvSrc1Color,
    Src1Alpha,
    InvSrc1Alpha,
}

impl Factor {
    /// Whether it reads the pixel shader's second output.
    pub fn dual_source(self) -> bool {
        matches!(self, Factor::Src1Color | Factor::InvSrc1Color | Factor::Src1Alpha | Factor::InvSrc1Alpha)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendOp {
    Add,
    Subtract,
    ReverseSubtract,
    Min,
    Max,
}

/// How a colour is blended into the target, and which channels are
/// written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blend {
    pub enabled: bool,
    pub src_rgb: Factor,
    pub dst_rgb: Factor,
    pub op_rgb: BlendOp,
    pub src_alpha: Factor,
    pub dst_alpha: Factor,
    pub op_alpha: BlendOp,
    /// Bits 0-3: red, green, blue, alpha.
    pub write_mask: u8,
}

impl Default for Blend {
    fn default() -> Self {
        Self {
            enabled: false,
            src_rgb: Factor::One,
            dst_rgb: Factor::Zero,
            op_rgb: BlendOp::Add,
            src_alpha: Factor::One,
            dst_alpha: Factor::Zero,
            op_alpha: BlendOp::Add,
            write_mask: 0xF,
        }
    }
}

fn factor(f: Factor, src: [f32; 4], src1: [f32; 4], dst: [f32; 4], constant: [f32; 4], channel: usize) -> f32 {
    match f {
        Factor::Zero => 0.0,
        Factor::One => 1.0,
        Factor::SrcColor => src[channel],
        Factor::InvSrcColor => 1.0 - src[channel],
        Factor::SrcAlpha => src[3],
        Factor::InvSrcAlpha => 1.0 - src[3],
        Factor::DstAlpha => dst[3],
        Factor::InvDstAlpha => 1.0 - dst[3],
        Factor::DstColor => dst[channel],
        Factor::InvDstColor => 1.0 - dst[channel],
        Factor::SrcAlphaSaturate => {
            if channel == 3 {
                1.0
            } else {
                src[3].min(1.0 - dst[3])
            }
        }
        Factor::Constant => constant[channel],
        Factor::InvConstant => 1.0 - constant[channel],
        Factor::ConstantAlpha => constant[3],
        Factor::InvConstantAlpha => 1.0 - constant[3],
        Factor::Src1Color => src1[channel],
        Factor::InvSrc1Color => 1.0 - src1[channel],
        Factor::Src1Alpha => src1[3],
        Factor::InvSrc1Alpha => 1.0 - src1[3],
    }
}

fn apply(op: BlendOp, s: f32, sf: f32, d: f32, df: f32) -> f32 {
    match op {
        BlendOp::Add => s * sf + d * df,
        BlendOp::Subtract => s * sf - d * df,
        BlendOp::ReverseSubtract => d * df - s * sf,
        BlendOp::Min => s.min(d),
        BlendOp::Max => s.max(d),
    }
}

impl Blend {
    /// The colour written for `src` over `dst` (channels the mask leaves
    /// out keep `dst`).
    pub fn apply(&self, src: [f32; 4], dst: [f32; 4], constant: [f32; 4]) -> [f32; 4] {
        self.apply_dual(src, src, dst, constant)
    }

    /// Whether it blends with the pixel shader's second output
    /// ([`Factor::dual_source`]).
    pub fn dual_source(&self) -> bool {
        self.enabled && [self.src_rgb, self.dst_rgb, self.src_alpha, self.dst_alpha].iter().any(|f| f.dual_source())
    }

    /// [`Blend::apply`] with the pixel shader's second output `src1`, which
    /// the dual-source factors read.
    pub fn apply_dual(&self, src: [f32; 4], src1: [f32; 4], dst: [f32; 4], constant: [f32; 4]) -> [f32; 4] {
        let mut out = src;
        if self.enabled {
            for channel in 0..4 {
                let (sf, df, op) = if channel == 3 {
                    (self.src_alpha, self.dst_alpha, self.op_alpha)
                } else {
                    (self.src_rgb, self.dst_rgb, self.op_rgb)
                };
                out[channel] = apply(
                    op,
                    src[channel],
                    factor(sf, src, src1, dst, constant, channel),
                    dst[channel],
                    factor(df, src, src1, dst, constant, channel),
                );
            }
        }
        for (channel, value) in out.iter_mut().enumerate() {
            if self.write_mask & (1 << channel) == 0 {
                *value = dst[channel];
            }
        }
        out
    }
}

/// A triangle's interpolation anywhere on the screen (the values its
/// neighbouring pixels would have, for derivatives): its vertices in
/// homogeneous window coordinates, inverted. A pixel's barycentrics come
/// as (x, y, 1) times the inverse, normalized: perspective-correct ones;
/// weighted by each vertex's w, the screen-space ones.
pub struct Plane<'a> {
    inverse: [[f64; 3]; 3],
    w: [f64; 3],
    values: [&'a [f32]; 3],
}

fn invert3(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let c = |r0: usize, r1: usize, c0: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
    let cofactor = [
        [c(1, 2, 1, 2), -c(1, 2, 0, 2), c(1, 2, 0, 1)],
        [-c(0, 2, 1, 2), c(0, 2, 0, 2), -c(0, 2, 0, 1)],
        [c(0, 1, 1, 2), -c(0, 1, 0, 2), c(0, 1, 0, 1)],
    ];
    let det = m[0][0] * cofactor[0][0] + m[0][1] * cofactor[0][1] + m[0][2] * cofactor[0][2];
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    // The inverse is the transposed cofactors over the determinant.
    Some(core::array::from_fn(|i| core::array::from_fn(|j| cofactor[j][i] / det)))
}

impl<'a> Plane<'a> {
    pub fn new(viewport: &Viewport, vertices: [&'a Vertex; 3]) -> Option<Plane<'a>> {
        let vp = viewport;
        let (vx, vy, vw, vh) = (f64::from(vp.x), f64::from(vp.y), f64::from(vp.width), f64::from(vp.height));
        // In front of the eye, the corners where the rasterizer has them:
        // on its grid of 1/256 pixel (#293). Its pixels' values come from
        // those, and a derivative takes the difference of a pixel's value
        // and a neighbour's from here: the same triangle, or the two
        // pixels of a quad's row disagree by the snap.
        let snapped = vertices.iter().all(|v| v.position[3] > 0.0);
        let rows = vertices.map(|v| {
            let [x, y, _, w] = v.position.map(f64::from);
            if snapped {
                let s = to_screen_xy(viewport, v.position);
                let snap = |c: f32| f64::from((c * SUB).round()) / f64::from(SUB);
                [snap(s.0) * w, snap(s.1) * w, w]
            } else {
                [vx * w + (x + w) * 0.5 * vw, vy * w + (w - y) * 0.5 * vh, w]
            }
        });
        Some(Plane { inverse: invert3(rows)?, w: vertices.map(|v| f64::from(v.position[3])), values: vertices.map(|v| v.values.as_slice()) })
    }

    /// The values at the centre of pixel (x, y): perspective-correct, in
    /// screen space (`linear`), or the fragment's `own` (`flat`).
    pub fn values_at(&self, x: i32, y: i32, flat: &[bool], linear: &[bool], own: &[f32], out: &mut Vec<f32>) {
        let s = [f64::from(x) + 0.5, f64::from(y) + 0.5, 1.0];
        let c: [f64; 3] = core::array::from_fn(|j| (0..3).map(|i| s[i] * self.inverse[i][j]).sum());
        let sum: f64 = c.iter().sum();
        out.clear();
        if sum == 0.0 || !sum.is_finite() {
            out.extend_from_slice(own);
            return;
        }
        let perspective = c.map(|v| v / sum);
        let weighted: [f64; 3] = core::array::from_fn(|i| perspective[i] * self.w[i]);
        let total: f64 = weighted.iter().sum();
        let screen = if total == 0.0 { perspective } else { weighted.map(|v| v / total) };
        for (k, &mine) in own.iter().enumerate() {
            let mix = |l: [f64; 3]| (0..3).map(|i| l[i] * f64::from(self.values[i].get(k).copied().unwrap_or(0.0))).sum::<f64>() as f32;
            out.push(if flat.get(k).copied().unwrap_or(false) {
                mine
            } else if linear.get(k).copied().unwrap_or(false) {
                mix(screen)
            } else {
                mix(perspective)
            });
        }
    }
}

/// A colour as 0xAARRGGBB, each channel clamped to [0, 1] and rounded.
pub fn pack_argb(c: [f32; 4]) -> u32 {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    (byte(c[3]) << 24) | (byte(c[0]) << 16) | (byte(c[1]) << 8) | byte(c[2])
}

/// `byte as f32 / 255.0` for each byte, computed when compiling (#2202:
/// a bilinear sample unpacked 16 bytes, each a division): the same
/// correctly rounded quotients.
static UNORM8: [f32; 256] = {
    let mut table = [0.0; 256];
    let mut i = 0;
    while i < 256 {
        table[i] = i as f32 / 255.0;
        i += 1;
    }
    table
};

/// 0xAARRGGBB as a colour.
#[inline]
pub fn unpack_argb(c: u32) -> [f32; 4] {
    let ch = |shift: u32| UNORM8[((c >> shift) & 0xFF) as usize];
    [ch(16), ch(8), ch(0), ch(24)]
}

#[cfg(test)]
mod tests;
