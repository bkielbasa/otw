//! Evaluators (#239): Bézier maps evaluated against their closed form,
//! glEvalCoord's vertices (the current values kept), glEvalMesh and
//! glEvalPoint over glMapGrid's grid, GL_AUTO_NORMAL, and the grid
//! through the API (glGet, GL_EVAL_BIT).

use super::context::*;
use super::eval::*;
use super::fixed::EvalMap;
use crate::win32::GuestMemory;

const GL_MAP1_VERTEX_3: u32 = 0x0D97;
const GL_MAP1_COLOR_4: u32 = 0x0D90;
const GL_MAP2_COLOR_4: u32 = 0x0DB0;
const GL_MAP2_NORMAL: u32 = 0x0DB2;
const GL_MAP2_TEXTURE_COORD_2: u32 = 0x0DB4;
const GL_MAP2_VERTEX_3: u32 = 0x0DB7;
const GL_MAP2_VERTEX_4: u32 = 0x0DB8;

fn close(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
}

/// The quadratic (0, 0, 0), (1, 2, 0), (2, 0, 0) over [u1, u2].
fn quadratic(u1: f64, u2: f64) -> EvalMap {
    EvalMap { domain: vec![u1, u2], order: vec![3], points: vec![0.0, 0.0, 0.0, 1.0, 2.0, 0.0, 2.0, 0.0, 0.0] }
}

#[test]
fn a_quadratic_map_evaluates_to_its_bernstein_sum() {
    let map = quadratic(0.0, 1.0);
    // B(t) = ((1-t)^2, 2t(1-t), t^2): at a quarter (9/16, 6/16, 1/16).
    for (t, b) in [(0.0, [1.0, 0.0, 0.0]), (0.25, [0.5625, 0.375, 0.0625]), (0.5, [0.25, 0.5, 0.25]), (1.0, [0.0, 0.0, 1.0])] {
        let expected: Vec<f64> = (0..3).map(|c| (0..3).map(|i| b[i] * map.points[i * 3 + c]).sum()).collect();
        assert!(close(&map.eval1(t), &expected), "t {t}: {:?} against {expected:?}", map.eval1(t));
    }
    assert!(close(&map.eval1(0.25), &[0.5, 0.75, 0.0]));
    // The domain maps onto [0, 1].
    assert!(close(&quadratic(2.0, 4.0).eval1(3.0), &[1.0, 1.0, 0.0]));
    assert!(close(&quadratic(4.0, 2.0).eval1(3.5), &[0.5, 0.75, 0.0]));
}

#[test]
fn a_cubic_curve_and_its_derivative_match_the_closed_form() {
    // Control values 0, 3, -6, 9 (one component): at t = 1/3 the
    // Bernstein weights are (8, 12, 6, 1) / 27.
    let points = [0.0, 3.0, -6.0, 9.0];
    let (value, derivative) = bezier(&points, 1, 1.0 / 3.0);
    let expected = (8.0 * 0.0 + 12.0 * 3.0 + 6.0 * -6.0 + 1.0 * 9.0) / 27.0;
    assert!((value[0] - expected).abs() < 1e-12, "{value:?}");
    // d/dt = 3 Σ B_i^2(t) (P_(i+1) - P_i); B^2(1/3) = (4, 4, 1) / 9.
    let slope = 3.0 * (4.0 * 3.0 + 4.0 * -9.0 + 1.0 * 15.0) / 9.0;
    assert!((derivative[0] - slope).abs() < 1e-12, "{derivative:?}");
    // One point: a constant, no slope.
    assert_eq!(bezier(&[7.0, 8.0], 2, 0.3), (vec![7.0, 8.0], vec![0.0, 0.0]));
}

/// The bilinear patch x = u, y = v, z = uv over [0, 1]^2 (u order 2,
/// v order 2, v fastest).
fn saddle() -> EvalMap {
    EvalMap {
        domain: vec![0.0, 1.0, 0.0, 1.0],
        order: vec![2, 2],
        points: vec![0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    }
}

#[test]
fn a_2d_map_evaluates_with_its_partial_derivatives() {
    let (p, du, dv) = saddle().eval2(0.5, 0.25);
    assert!(close(&p, &[0.5, 0.25, 0.125]), "{p:?}");
    assert!(close(&du, &[1.0, 0.0, 0.25]), "{du:?}");
    assert!(close(&dv, &[0.0, 1.0, 0.5]), "{dv:?}");
    // A domain of [0, 2] in u halves the u derivative.
    let mut wide = saddle();
    wide.domain = vec![0.0, 2.0, 0.0, 1.0];
    let (p, du, _) = wide.eval2(1.0, 0.25);
    assert!(close(&p, &[0.5, 0.25, 0.125]) && close(&du, &[0.5, 0.0, 0.125]), "{p:?} {du:?}");
}

#[test]
fn the_automatic_normal_is_du_cross_dv_normalized() {
    assert_eq!(auto_normal(&[0.0; 3], &[2.0, 0.0, 0.0], &[0.0, 3.0, 0.0]), [0.0, 0.0, 1.0]);
    assert_eq!(auto_normal(&[0.0; 3], &[0.0, 3.0, 0.0], &[2.0, 0.0, 0.0]), [0.0, 0.0, -1.0]);
    // A rational (4D) point: the derivatives of its projection.
    // p = (u, v, 0, 2): d(x/w)/du = (du w - dw x) / w^2.
    assert_eq!(auto_normal(&[0.5, 0.5, 0.0, 2.0], &[1.0, 0.0, 0.0, 0.0], &[0.0, 1.0, 0.0, 0.0]), [0.0, 0.0, 1.0]);
}

#[test]
fn grid_points_end_exactly_at_the_last() {
    assert_eq!(grid_point((3, 0.0, 1.0), 0), 0.0);
    assert_eq!(grid_point((3, 0.0, 1.0), 3), 1.0);
    assert_eq!(grid_point((4, 2.0, 0.0), 1), 1.5);
}

// ── Drawing ──────────────────────────────────────────────────────────

/// A 16x16 context with a 2D projection (y up).
fn context() -> Context {
    let mut c = Context::new(16, 16);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(ortho(0.0, 16.0, 0.0, 16.0, -10.0, 10.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c
}

fn at(c: &Context, x: i32, y: i32) -> [u8; 3] {
    let p = c.read(x, y).unwrap();
    [p[0], p[1], p[2]].map(|v| (v * 255.0 + 0.5) as u8)
}

fn lit(c: &Context) -> usize {
    (0..16).flat_map(|y| (0..16).map(move |x| (x, y))).filter(|&(x, y)| at(c, x, y) != [0, 0, 0]).count()
}

fn map(c: &mut Context, target: u32, m: EvalMap) {
    c.command(Cmd::Map(target, Ok(m)));
    c.command(Cmd::Enable(target, true));
}

/// An arch from (0.5, 0.5) up to (4.5, 4.5) at its middle and down to
/// (8.5, 0.5) (control point (4.5, 8.5)).
fn arch() -> EvalMap {
    EvalMap { domain: vec![0.0, 1.0], order: vec![3], points: vec![0.5, 0.5, 0.0, 4.5, 8.5, 0.0, 8.5, 0.5, 0.0] }
}

#[test]
fn eval_coord_draws_the_maps_vertex_with_its_colour_and_keeps_the_current_one() {
    let mut c = context();
    map(&mut c, GL_MAP1_VERTEX_3, arch());
    // Red to blue.
    map(&mut c, GL_MAP1_COLOR_4, EvalMap { domain: vec![0.0, 1.0], order: vec![2], points: vec![1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0] });
    c.command(Cmd::Color([0.0, 1.0, 0.0, 1.0]));
    c.command(Cmd::Begin(GL_POINTS));
    c.command(Cmd::EvalCoord(0.5, None));
    c.command(Cmd::End);
    assert_eq!(at(&c, 4, 4), [128, 0, 128]);
    assert_eq!(lit(&c), 1);
    assert_eq!(c.current.color, [0.0, 1.0, 0.0, 1.0], "the current colour stays");
    assert_eq!(c.error, GL_NO_ERROR);
}

#[test]
fn an_index_map_is_accepted_and_changes_nothing_in_rgba() {
    const GL_MAP1_INDEX: u32 = 0x0D91;
    const GL_MAP2_INDEX: u32 = 0x0DB1;
    let draw = |index: bool| {
        let mut c = context();
        map(&mut c, GL_MAP1_VERTEX_3, arch());
        if index {
            map(&mut c, GL_MAP1_INDEX, EvalMap { domain: vec![0.0, 1.0], order: vec![2], points: vec![3.0, 9.0] });
            map(&mut c, GL_MAP2_INDEX, EvalMap { domain: vec![0.0, 1.0, 0.0, 1.0], order: vec![1, 1], points: vec![5.0] });
        }
        c.command(Cmd::Color([0.0, 1.0, 0.0, 1.0]));
        c.command(Cmd::MapGrid((8, 0.0, 1.0), None));
        c.command(Cmd::EvalMesh1(GL_LINE, 0, 8));
        (c.color.clone(), c.current, c.error)
    };
    let (with, without) = (draw(true), draw(false));
    assert_eq!(with.2, GL_NO_ERROR);
    assert!(with.0 == without.0, "the same pixels with the index maps as without");
    assert_eq!(with.1.color, without.1.color);
    // The maps are kept as given (glGetMap's).
    let mut c = context();
    map(&mut c, GL_MAP1_INDEX, EvalMap { domain: vec![0.0, 1.0], order: vec![2], points: vec![3.0, 9.0] });
    assert!(c.is_enabled(GL_MAP1_INDEX));
    assert_eq!(c.maps[&GL_MAP1_INDEX].points, [3.0, 9.0]);
    assert_eq!(c.error, GL_NO_ERROR);
}

#[test]
fn eval_coord_with_no_vertex_map_draws_nothing() {
    let mut c = context();
    c.command(Cmd::Map(GL_MAP1_VERTEX_3, Ok(arch())));
    c.command(Cmd::Begin(GL_POINTS));
    c.command(Cmd::EvalCoord(0.5, None));
    c.command(Cmd::End);
    assert_eq!(lit(&c), 0);
    assert_eq!(c.error, GL_NO_ERROR);
}

#[test]
fn eval_mesh1_draws_the_curve_as_a_line_strip_or_its_points() {
    let mut c = context();
    map(&mut c, GL_MAP1_VERTEX_3, arch());
    c.command(Cmd::MapGrid((8, 0.0, 1.0), None));
    c.command(Cmd::EvalMesh1(GL_POINT, 0, 8));
    // Nine points: the ends, the top, and the arch's others.
    assert_eq!(lit(&c), 9);
    assert_eq!((at(&c, 0, 0), at(&c, 4, 4), at(&c, 8, 0)), ([255; 3], [255; 3], [255; 3]));
    let mut c = context();
    map(&mut c, GL_MAP1_VERTEX_3, arch());
    c.command(Cmd::MapGrid((8, 0.0, 1.0), None));
    c.command(Cmd::EvalMesh1(GL_LINE, 0, 8));
    assert!(lit(&c) > 9, "{}", lit(&c));
    assert_eq!(at(&c, 4, 4), [255; 3]);
    // GL_FILL is not a 1D mesh's.
    c.command(Cmd::EvalMesh1(GL_FILL, 0, 8));
    assert_eq!(c.error, GL_INVALID_ENUM);
    // #351: the whole i32 range is 4 Gi points (2^64 for a 2D mesh),
    // each kept as a vertex until the primitive ends.
    let mut c = context();
    map(&mut c, GL_MAP1_VERTEX_3, arch());
    c.command(Cmd::EvalMesh1(GL_POINT, i32::MIN, i32::MAX));
    assert_eq!(c.error, 0x0505); // GL_OUT_OF_MEMORY
    let mut c = context();
    c.command(Cmd::EvalMesh2(GL_FILL, (0, 0x10_0000), (0, 0x10_0000)));
    assert_eq!(c.error, 0x0505);
}

/// The square [0, 16]^2 as a bilinear patch.
fn square() -> EvalMap {
    EvalMap { domain: vec![0.0, 1.0, 0.0, 1.0], order: vec![2, 2], points: vec![0.0, 0.0, 0.0, 0.0, 16.0, 0.0, 16.0, 0.0, 0.0, 16.0, 16.0, 0.0] }
}

#[test]
fn eval_mesh2_fills_a_patch_and_outlines_its_grid() {
    let mut c = context();
    map(&mut c, GL_MAP2_VERTEX_3, square());
    // Red at u = 0, green at u = 1, blue added along v.
    let colours = vec![1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0];
    map(&mut c, GL_MAP2_COLOR_4, EvalMap { domain: vec![0.0, 1.0, 0.0, 1.0], order: vec![2, 2], points: colours });
    c.command(Cmd::MapGrid((2, 0.0, 1.0), Some((2, 0.0, 1.0))));
    c.command(Cmd::EvalMesh2(GL_FILL, (0, 2), (0, 2)));
    assert_eq!(lit(&c), 256, "the whole square");
    let corner = at(&c, 0, 0);
    assert!(corner[0] > 230 && corner[1] < 25 && corner[2] < 25, "{corner:?}");
    let corner = at(&c, 15, 15);
    assert!(corner[0] < 25 && corner[1] > 230 && corner[2] > 230, "{corner:?}");
    assert_eq!(c.error, GL_NO_ERROR);
    // As lines: the grid's three rows and three columns.
    let mut c = context();
    map(&mut c, GL_MAP2_VERTEX_3, EvalMap { domain: vec![0.0, 1.0, 0.0, 1.0], order: vec![2, 2], points: vec![0.5, 0.5, 0.0, 0.5, 14.5, 0.0, 14.5, 0.5, 0.0, 14.5, 14.5, 0.0] });
    c.command(Cmd::MapGrid((2, 0.0, 1.0), Some((2, 0.0, 1.0))));
    c.command(Cmd::EvalMesh2(GL_LINE, (0, 2), (0, 2)));
    for (x, y) in [(3, 0), (3, 7), (3, 14), (0, 3), (7, 3), (14, 3)] {
        assert_eq!(at(&c, x, y), [255; 3], "({x}, {y})");
    }
    assert_eq!(at(&c, 3, 3), [0; 3]);
    // As points: the nine grid points.
    let mut c = context();
    map(&mut c, GL_MAP2_VERTEX_3, EvalMap { domain: vec![0.0, 1.0, 0.0, 1.0], order: vec![2, 2], points: vec![0.5, 0.5, 0.0, 0.5, 14.5, 0.0, 14.5, 0.5, 0.0, 14.5, 14.5, 0.0] });
    c.command(Cmd::MapGrid((2, 0.0, 1.0), Some((2, 0.0, 1.0))));
    c.command(Cmd::EvalMesh2(GL_POINT, (0, 2), (0, 2)));
    assert_eq!(lit(&c), 9);
    assert_eq!(at(&c, 7, 7), [255; 3]);
}

#[test]
fn eval_point_and_a_partial_mesh_take_grid_points() {
    let mut c = context();
    map(&mut c, GL_MAP2_VERTEX_3, square());
    c.command(Cmd::MapGrid((4, 0.0, 1.0), Some((4, 0.0, 1.0))));
    // Only the grid cells (1..3, 0..1): x in [4, 12), y in [0, 4).
    c.command(Cmd::EvalMesh2(GL_FILL, (1, 3), (0, 1)));
    assert_eq!(lit(&c), 32);
    assert_eq!(at(&c, 4, 0), [255; 3]);
    assert_eq!(at(&c, 3, 0), [0; 3]);
    let mut c = context();
    map(&mut c, GL_MAP1_VERTEX_3, arch());
    c.command(Cmd::MapGrid((2, 0.0, 1.0), None));
    c.command(Cmd::Begin(GL_POINTS));
    c.command(Cmd::EvalPoint(1, None));
    c.command(Cmd::End);
    assert_eq!(at(&c, 4, 4), [255; 3]);
    assert_eq!(lit(&c), 1);
}

#[test]
fn texture_coordinate_and_normal_maps_reach_the_vertex() {
    // A 2x1 texture, red then green, across the square by a map that
    // runs s from 0 to 1 in u.
    let mut c = context();
    c.command(Cmd::BindTexture(1));
    c.command(Cmd::TexParameter(0x2801, [0x2600 as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexParameter(0x2800, [0x2600 as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexImage(0, 2, 1, vec![0xFFFF_0000, 0xFF00_FF00]));
    c.command(Cmd::Enable(0x0DE1, true));
    c.command(Cmd::TexEnv(GL_TEXTURE_ENV_MODE, [GL_REPLACE as f32, 0.0, 0.0, 0.0]));
    map(&mut c, GL_MAP2_VERTEX_3, square());
    map(&mut c, GL_MAP2_TEXTURE_COORD_2, EvalMap { domain: vec![0.0, 1.0, 0.0, 1.0], order: vec![2, 2], points: vec![0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0] });
    c.command(Cmd::EvalMesh2(GL_FILL, (0, 1), (0, 1)));
    assert_eq!((at(&c, 2, 8), at(&c, 13, 8)), ([255, 0, 0], [0, 255, 0]));
    assert_eq!(c.current.texcoord, NO_TEXCOORD, "the current coordinates stay");

    // Lit by a light along +z: a normal map facing away leaves the
    // square dark, as GL_AUTO_NORMAL does for a patch whose du x dv
    // points away; the current normal (0, 0, 1) lights it.
    let lit_square = |normal: Option<f64>, auto: bool, patch: EvalMap| {
        let mut c = context();
        c.command(Cmd::Enable(GL_LIGHTING, true));
        c.command(Cmd::Enable(GL_LIGHT0, true));
        map(&mut c, GL_MAP2_VERTEX_3, patch);
        if let Some(z) = normal {
            map(&mut c, GL_MAP2_NORMAL, EvalMap { domain: vec![0.0, 1.0, 0.0, 1.0], order: vec![1, 1], points: vec![0.0, 0.0, z] });
        }
        c.command(Cmd::Enable(GL_AUTO_NORMAL, auto));
        c.command(Cmd::EvalMesh2(GL_FILL, (0, 1), (0, 1)));
        at(&c, 8, 8)[0]
    };
    // The square's u runs along x, v along y: du x dv is +z.
    let flipped = EvalMap { domain: vec![0.0, 1.0, 0.0, 1.0], order: vec![2, 2], points: vec![0.0, 0.0, 0.0, 16.0, 0.0, 0.0, 0.0, 16.0, 0.0, 16.0, 16.0, 0.0] };
    assert!(lit_square(None, false, square()) > 150);
    assert!(lit_square(Some(-1.0), false, square()) < 30);
    assert!(lit_square(None, true, square()) > 150);
    assert!(lit_square(None, true, flipped.clone()) < 30, "u along y, v along x: -z");
    assert!(lit_square(Some(1.0), true, flipped) < 30, "the automatic normal over the map's");
}

#[test]
fn a_rational_vertex_map_is_divided_by_its_w() {
    let mut c = context();
    // The square's corners at w = 2, at twice the coordinates.
    let points = vec![0.0, 0.0, 0.0, 2.0, 0.0, 32.0, 0.0, 2.0, 32.0, 0.0, 0.0, 2.0, 32.0, 32.0, 0.0, 2.0];
    map(&mut c, GL_MAP2_VERTEX_4, EvalMap { domain: vec![0.0, 1.0, 0.0, 1.0], order: vec![2, 2], points });
    c.command(Cmd::EvalMesh2(GL_FILL, (0, 1), (0, 1)));
    assert_eq!(lit(&c), 256);
}

#[test]
fn meshes_inside_begin_are_an_error_and_lists_evaluate_when_called() {
    let mut c = context();
    map(&mut c, GL_MAP2_VERTEX_3, square());
    c.command(Cmd::Begin(GL_POINTS));
    c.command(Cmd::EvalMesh2(GL_FILL, (0, 1), (0, 1)));
    c.command(Cmd::End);
    assert_eq!(c.error, GL_INVALID_OPERATION);
    // A list keeps the command, not its vertices: the map at the call.
    let mut c = context();
    c.new_list(1, false);
    c.command(Cmd::EvalMesh2(GL_FILL, (0, 1), (0, 1)));
    c.end_list();
    assert_eq!(lit(&c), 0);
    map(&mut c, GL_MAP2_VERTEX_3, square());
    c.command(Cmd::CallList(1));
    assert_eq!(lit(&c), 256);
}

// ── Through the API ──────────────────────────────────────────────────

const OUT: u32 = 0x0060_1000;

struct Gl {
    ctx: crate::win32::ApiContext,
    memory: crate::win32::nt6::testing::Sparse,
}

impl Gl {
    fn new() -> Gl {
        let (ctx, memory) = crate::win32::nt6::testing::x64();
        let thread = memory.current_thread();
        super::api::make_current(&ctx, thread, Context::new(8, 8));
        Gl { ctx, memory }
    }

    /// By the 32-bit convention: floats are their bits a slot.
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        super::api::call(&self.ctx, &mut self.memory, name, args, false).map_or(0, |o| u64::from(o.value))
    }

    fn ints(&mut self, pname: u32, n: u32) -> Vec<i32> {
        self.call("glGetIntegerv", &[u64::from(pname), u64::from(OUT)]);
        (0..n).map(|i| self.memory.read_u32(OUT + i * 4).unwrap() as i32).collect()
    }

    fn floats(&mut self, pname: u32, n: u32) -> Vec<f32> {
        self.call("glGetFloatv", &[u64::from(pname), u64::from(OUT)]);
        (0..n).map(|i| f32::from_bits(self.memory.read_u32(OUT + i * 4).unwrap())).collect()
    }

    fn error(&mut self) -> u32 {
        self.call("glGetError", &[]) as u32
    }
}

fn f(v: f32) -> u64 {
    u64::from(v.to_bits())
}

#[test]
fn the_grid_reads_back_and_is_kept_by_gl_eval_bit() {
    let mut gl = Gl::new();
    assert_eq!(gl.ints(0x0DD1, 1), [1]);
    assert_eq!(gl.floats(0x0DD2, 4), [0.0, 1.0, 0.0, 1.0]);
    gl.call("glMapGrid1f", &[5, f(-1.0), f(2.0)]);
    gl.call("glMapGrid2f", &[4, f(0.0), f(0.5), 2, f(1.0), f(3.0)]);
    assert_eq!(gl.error(), GL_NO_ERROR);
    assert_eq!(gl.ints(0x0DD1, 1), [5]);
    assert_eq!(gl.floats(0x0DD0, 2), [-1.0, 2.0]);
    assert_eq!(gl.ints(0x0DD3, 2), [4, 2]);
    assert_eq!(gl.floats(0x0DD2, 4), [0.0, 0.5, 1.0, 3.0]);
    // GL_EVAL_BIT: the grid and the maps' enables.
    gl.call("glEnable", &[u64::from(GL_MAP2_VERTEX_3)]);
    gl.call("glEnable", &[u64::from(GL_AUTO_NORMAL)]);
    gl.call("glPushAttrib", &[0x0001_0000]);
    gl.call("glMapGrid2f", &[8, f(0.0), f(1.0), 8, f(0.0), f(1.0)]);
    gl.call("glDisable", &[u64::from(GL_MAP2_VERTEX_3)]);
    gl.call("glDisable", &[u64::from(GL_AUTO_NORMAL)]);
    gl.call("glPopAttrib", &[]);
    assert_eq!(gl.ints(0x0DD3, 2), [4, 2]);
    assert_eq!(gl.call("glIsEnabled", &[u64::from(GL_MAP2_VERTEX_3)]) & 0xFF, 1);
    assert_eq!(gl.call("glIsEnabled", &[u64::from(GL_AUTO_NORMAL)]) & 0xFF, 1);
    // No segments: GL_INVALID_VALUE, the grid kept.
    gl.call("glMapGrid1f", &[0, f(0.0), f(1.0)]);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    assert_eq!(gl.ints(0x0DD1, 1), [5]);
}

#[test]
fn gl_map1_index_is_no_error_and_reads_back() {
    const GL_MAP1_INDEX: u32 = 0x0D91;
    let mut gl = Gl::new();
    gl.memory.write_u32(OUT, 3.0f32.to_bits()).unwrap();
    gl.memory.write_u32(OUT + 4, 9.0f32.to_bits()).unwrap();
    gl.call("glMap1f", &[u64::from(GL_MAP1_INDEX), f(0.0), f(1.0), 1, 2, u64::from(OUT)]);
    gl.call("glEnable", &[u64::from(GL_MAP1_INDEX)]);
    gl.call("glMapGrid1f", &[2, f(0.0), f(1.0)]);
    gl.call("glEvalMesh1", &[u64::from(GL_LINE), 0, 2]);
    assert_eq!(gl.error(), GL_NO_ERROR);
    gl.call("glGetMapfv", &[u64::from(GL_MAP1_INDEX), 0x0A00, u64::from(OUT + 64)]); // GL_COEFF
    let coeff: Vec<f32> = (0..2).map(|i| f32::from_bits(gl.memory.read_u32(OUT + 64 + i * 4).unwrap())).collect();
    assert_eq!(coeff, [3.0, 9.0]);
    assert_eq!(gl.call("glIsEnabled", &[u64::from(GL_MAP1_INDEX)]) & 0xFF, 1);
}

#[test]
fn eval_functions_are_exported_and_reach_the_context() {
    for (name, sig) in [("glEvalCoord1f", "f"), ("glEvalCoord1d", "d"), ("glEvalCoord2f", "ff"), ("glEvalCoord2dv", "i"), ("glEvalCoord1fv", "i")] {
        assert_eq!(super::api::signature(name), Some(sig), "{name}");
        assert!(super::api::handles("opengl32.dll", name), "{name}");
    }
    let mut gl = Gl::new();
    gl.call("glMapGrid1f", &[2, f(0.0), f(1.0)]);
    gl.call("glEvalMesh1", &[u64::from(GL_FILL), 0, 2]);
    assert_eq!(gl.error(), GL_INVALID_ENUM);
    gl.call("glEvalMesh1", &[u64::from(GL_LINE), 0, 2]);
    gl.call("glEvalPoint1", &[1]);
    gl.call("glEvalCoord1f", &[f(0.5)]);
    gl.call("glEvalCoord2f", &[f(0.5), f(0.5)]);
    gl.call("glEvalMesh2", &[u64::from(GL_FILL), 0, 1, 0, 1]);
    assert_eq!(gl.error(), GL_NO_ERROR);
}
