//! Evaluators (#239): glMap1 / glMap2's Bézier maps (`fixed::EvalMap`)
//! evaluated into immediate-mode vertices by glEvalCoord, and over
//! glMapGrid's grid by glEvalPoint and glEvalMesh.
//!
//! A map of order n is a Bézier curve (a 2D map a tensor-product
//! surface) of n control points over its domain [u1, u2]: the point at
//! u is Σ B_i^(n-1)(t) P_i, t = (u - u1) / (u2 - u1), evaluated here by
//! de Casteljau's construction, which gives the derivative a 2D vertex
//! map's automatic normal (GL_AUTO_NORMAL) needs on the way.
//!
//! Like Mesa's, an evaluated vertex carries the evaluated colour,
//! normal and texture coordinates, but the current ones stay as they
//! were; with no vertex map enabled glEvalCoord does nothing.
//!
//! The colour-index maps (GL_MAP1_INDEX, GL_MAP2_INDEX, #244) are
//! accepted like any other: glMap sets them, glGetMap reads them back,
//! glEnable turns them on, all without an error. Their value would go to
//! the vertex as glIndex's, but OTW's contexts are RGBA ones, where a
//! colour index has no effect on what is drawn (OpenGL 2.1 section
//! 2.14), and the current index is not changed by evaluation (the
//! current values stay, as above): so an enabled index map changes
//! nothing, which is what the specification gives in RGBA mode.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::{Cmd, Context, GL_FILL, GL_INVALID_ENUM, GL_INVALID_VALUE, GL_LINE, GL_LINE_STRIP, GL_POINT, GL_POINTS, GL_QUAD_STRIP};
use super::fixed::EvalMap;

/// The first 1D and 2D maps (GL_MAP1_COLOR_4, GL_MAP2_COLOR_4); each
/// kind is at the same offset from them: colour 0, index 1, normal 2,
/// texture coordinates 1-4 at 3-6, vertex 3 and 4 at 7 and 8.
pub const GL_MAP1_COLOR_4: u32 = 0x0D90;
pub const GL_MAP2_COLOR_4: u32 = 0x0DB0;
pub const GL_AUTO_NORMAL: u32 = 0x0D80;
const COLOR: u32 = 0;
const NORMAL: u32 = 2;
const TEXTURE_COORD_1: u32 = 3;
const VERTEX_3: u32 = 7;
const VERTEX_4: u32 = 8;

/// glMapGrid's grids: segments and domain of the 1D one, and of the 2D
/// one's u and v (GL_MAP1_GRID_*, GL_MAP2_GRID_*).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapGrid {
    pub one: (i32, f32, f32),
    pub two: [(i32, f32, f32); 2],
}

impl Default for MapGrid {
    fn default() -> Self {
        MapGrid { one: (1, 0.0, 1.0), two: [(1, 0.0, 1.0); 2] }
    }
}

/// Grid point `i` of `n` segments over [first, last]: `last` itself at
/// `n` (not a sum that misses it by rounding).
pub fn grid_point((n, first, last): (i32, f32, f32), i: i32) -> f32 {
    if i == n {
        return last;
    }
    first + i as f32 * (last - first) / n as f32
}

/// The point at `t` of the Bézier curve of control points `points`
/// (`k` values each), and its derivative by `t` (de Casteljau).
pub fn bezier(points: &[f64], k: usize, t: f64) -> (Vec<f64>, Vec<f64>) {
    let n = if k == 0 { 0 } else { points.len() / k };
    if n == 0 {
        return (vec![0.0; k], vec![0.0; k]);
    }
    let mut work = points[..n * k].to_vec();
    let mut derivative = vec![0.0; k];
    // Each round blends `level + 1` points into `level`.
    for level in (1..n).rev() {
        if level == 1 {
            // Two points left: the curve's tangent is (n - 1) times
            // their difference.
            for c in 0..k {
                derivative[c] = (n - 1) as f64 * (work[k + c] - work[c]);
            }
        }
        for i in 0..level {
            for c in 0..k {
                work[i * k + c] = (1.0 - t) * work[i * k + c] + t * work[(i + 1) * k + c];
            }
        }
    }
    work.truncate(k);
    (work, derivative)
}

impl EvalMap {
    /// Values each control point has.
    fn components(&self) -> usize {
        let count: u32 = self.order.iter().product();
        if count == 0 {
            0
        } else {
            self.points.len() / count as usize
        }
    }

    /// A domain coordinate as the curve's parameter: (t, dt/du).
    fn parameter(&self, axis: usize, u: f64) -> (f64, f64) {
        let (first, last) = (self.domain[2 * axis], self.domain[2 * axis + 1]);
        let span = last - first;
        ((u - first) / span, 1.0 / span)
    }

    /// A 1D map's value at `u`.
    pub fn eval1(&self, u: f64) -> Vec<f64> {
        let (t, _) = self.parameter(0, u);
        bezier(&self.points, self.components(), t).0
    }

    /// A 2D map's value at (u, v), and its derivatives by u and by v.
    pub fn eval2(&self, u: f64, v: f64) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
        let k = self.components();
        let (u_order, v_order) = (self.order[0] as usize, self.order.get(1).copied().unwrap_or(1) as usize);
        let ((s, ds), (t, dt)) = (self.parameter(0, u), self.parameter(1, v));
        // Each row of constant i (v fastest) a curve in v: its point and
        // derivative at t; then those as curves in u.
        let mut rows = Vec::with_capacity(u_order * k);
        let mut row_dv = Vec::with_capacity(u_order * k);
        for i in 0..u_order {
            let row = &self.points[i * v_order * k..(i + 1) * v_order * k];
            let (p, d) = bezier(row, k, t);
            rows.extend(p);
            row_dv.extend(d);
        }
        let (point, du) = bezier(&rows, k, s);
        let (dv, _) = bezier(&row_dv, k, s);
        (point, du.iter().map(|d| d * ds).collect(), dv.iter().map(|d| d * dt).collect())
    }
}

/// The analytic normal of a surface with derivatives `du` and `dv` at
/// `point` (3 or 4 values; a 4D one's of its projection, as Mesa has
/// it): du x dv, normalized.
pub fn auto_normal(point: &[f64], du: &[f64], dv: &[f64]) -> [f32; 3] {
    let projected = |d: &[f64]| -> [f64; 3] {
        if point.len() == 4 {
            core::array::from_fn(|i| d[i] * point[3] - d[3] * point[i])
        } else {
            [d[0], d[1], d[2]]
        }
    };
    let (a, b) = (projected(du), projected(dv));
    let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if length == 0.0 {
        return n.map(|v| v as f32);
    }
    n.map(|v| (v / length) as f32)
}

/// Up to four values as an attribute, the rest from `defaults`.
fn filled(values: &[f64], defaults: [f32; 4]) -> [f32; 4] {
    core::array::from_fn(|i| values.get(i).map_or(defaults[i], |&v| v as f32))
}

impl Context {
    /// A map's value where it is enabled (its own, else the initial
    /// one): the value and, of a 2D map, its derivatives.
    fn evaluate(&self, target: u32, u: f32, v: Option<f32>) -> Option<(Vec<f64>, Vec<f64>, Vec<f64>)> {
        if !self.is_enabled(target) {
            return None;
        }
        let initial;
        let map = match self.maps.get(&target) {
            Some(m) => m,
            None => {
                initial = EvalMap::initial(target)?;
                &initial
            }
        };
        Some(match v {
            Some(v) => map.eval2(f64::from(u), f64::from(v)),
            None => (map.eval1(f64::from(u)), Vec::new(), Vec::new()),
        })
    }

    /// glEvalCoord1 (`v` None) / glEvalCoord2: a vertex of the enabled
    /// vertex map (GL_MAP*_VERTEX_4 over _3) with the enabled colour,
    /// normal (GL_AUTO_NORMAL's for a 2D one) and texture coordinate
    /// (the most of them) maps' values, the current ones kept.
    pub fn eval_coord(&mut self, u: f32, v: Option<f32>) {
        let base = if v.is_some() { GL_MAP2_COLOR_4 } else { GL_MAP1_COLOR_4 };
        let Some((position, du, dv)) = self.evaluate(base + VERTEX_4, u, v).or_else(|| self.evaluate(base + VERTEX_3, u, v)) else {
            return;
        };
        let saved = self.current;
        if let Some((colour, ..)) = self.evaluate(base + COLOR, u, v) {
            self.execute(Cmd::Color(filled(&colour, [1.0; 4])));
        }
        if v.is_some() && self.is_enabled(GL_AUTO_NORMAL) {
            self.current.normal = auto_normal(&position, &du, &dv);
        } else if let Some((normal, ..)) = self.evaluate(base + NORMAL, u, v) {
            let n = filled(&normal, [0.0, 0.0, 1.0, 0.0]);
            self.current.normal = [n[0], n[1], n[2]];
        }
        if let Some((coord, ..)) = (0..4).rev().find_map(|i| self.evaluate(base + TEXTURE_COORD_1 + i, u, v)) {
            self.current.texcoord = filled(&coord, [0.0, 0.0, 0.0, 1.0]);
        }
        self.execute(Cmd::Vertex(filled(&position, [0.0, 0.0, 0.0, 1.0])));
        self.current = saved;
    }

    /// glMapGrid1 (`v` None) / glMapGrid2.
    pub fn map_grid(&mut self, u: (i32, f32, f32), v: Option<(i32, f32, f32)>) {
        if u.0 <= 0 || v.is_some_and(|v| v.0 <= 0) {
            self.set_error(GL_INVALID_VALUE);
            return;
        }
        match v {
            Some(v) => self.map_grid.two = [u, v],
            None => self.map_grid.one = u,
        }
    }

    /// glEvalPoint1 (`j` None) / glEvalPoint2: glEvalCoord at a grid
    /// point.
    pub fn eval_point(&mut self, i: i32, j: Option<i32>) {
        match j {
            Some(j) => {
                let [gu, gv] = self.map_grid.two;
                self.eval_coord(grid_point(gu, i), Some(grid_point(gv, j)));
            }
            None => self.eval_coord(grid_point(self.map_grid.one, i), None),
        }
    }

    /// glEvalMesh1: grid points i1..=i2 as points or a line strip.
    pub fn eval_mesh1(&mut self, mode: u32, i1: i32, i2: i32) {
        let primitive = match mode {
            GL_POINT => GL_POINTS,
            GL_LINE => GL_LINE_STRIP,
            _ => {
                self.set_error(GL_INVALID_ENUM);
                return;
            }
        };
        if mesh_points(i1, i2, 0, 0) > EVAL_POINTS_LARGEST {
            return self.set_error(super::context::GL_OUT_OF_MEMORY);
        }
        self.execute(Cmd::Begin(primitive));
        for i in i1..=i2 {
            self.eval_point(i, None);
        }
        self.execute(Cmd::End);
    }

    /// glEvalMesh2: grid points (i1..=i2, j1..=j2) as points, as line
    /// strips along u and along v, or filled: a quad strip a row.
    pub fn eval_mesh2(&mut self, mode: u32, (i1, i2): (i32, i32), (j1, j2): (i32, i32)) {
        if matches!(mode, GL_POINT | GL_LINE | GL_FILL) && mesh_points(i1, i2, j1, j2) > EVAL_POINTS_LARGEST {
            return self.set_error(super::context::GL_OUT_OF_MEMORY);
        }
        match mode {
            GL_POINT => {
                self.execute(Cmd::Begin(GL_POINTS));
                for j in j1..=j2 {
                    for i in i1..=i2 {
                        self.eval_point(i, Some(j));
                    }
                }
                self.execute(Cmd::End);
            }
            GL_LINE => {
                for j in j1..=j2 {
                    self.execute(Cmd::Begin(GL_LINE_STRIP));
                    for i in i1..=i2 {
                        self.eval_point(i, Some(j));
                    }
                    self.execute(Cmd::End);
                }
                for i in i1..=i2 {
                    self.execute(Cmd::Begin(GL_LINE_STRIP));
                    for j in j1..=j2 {
                        self.eval_point(i, Some(j));
                    }
                    self.execute(Cmd::End);
                }
            }
            GL_FILL => {
                for j in j1..j2 {
                    self.execute(Cmd::Begin(GL_QUAD_STRIP));
                    for i in i1..=i2 {
                        self.eval_point(i, Some(j));
                        self.eval_point(i, Some(j + 1));
                    }
                    self.execute(Cmd::End);
                }
            }
            _ => self.set_error(GL_INVALID_ENUM),
        }
    }
}

/// The most grid points a glEvalMesh evaluates: 4 Mi, as many vertices as
/// a draw takes. Its ranges are any i32, 2^64 points at most, each a
/// vertex kept until the primitive's end (#351).
const EVAL_POINTS_LARGEST: u64 = 1 << 22;

/// Grid points of i1..=i2 by j1..=j2 (none for an empty range).
fn mesh_points(i1: i32, i2: i32, j1: i32, j2: i32) -> u64 {
    let span = |a: i32, b: i32| (i64::from(b) - i64::from(a) + 1).max(0) as u64;
    span(i1, i2).saturating_mul(span(j1, j2))
}
