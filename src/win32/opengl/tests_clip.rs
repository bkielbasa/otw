//! User clip planes (#196), edge flags (#197) and glGetPointerv
//! (#198): planes kept in eye coordinates, clipping in the rasterizer
//! and in selection and feedback, gl_ClipDistance and gl_ClipVertex,
//! polygons outlined by their boundary edges, and the pointers a
//! program can read back.

use super::clip::*;
use super::context::*;
use super::objects::{ProgramObject, ShaderObject, GL_FRAGMENT_SHADER, GL_VERTEX_SHADER};
use super::select::*;

const WHITE: [f32; 4] = [1.0; 4];

/// A context with a 2D projection of [0, w] x [0, h] (y up), depth
/// [-10, 10].
fn context(w: u32, h: u32) -> Context {
    let mut c = Context::new(w, h);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(ortho(0.0, w as f64, 0.0, h as f64, -10.0, 10.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c
}

/// A primitive of (x, y, edge flag) vertices at depth 0.
fn primitive(c: &mut Context, mode: u32, vertices: &[(f32, f32, bool)]) {
    c.command(Cmd::Color(WHITE));
    c.command(Cmd::Begin(mode));
    for &(x, y, edge) in vertices {
        c.command(Cmd::EdgeFlag(edge));
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
    c.command(Cmd::EdgeFlag(true));
}

fn quad(c: &mut Context, x0: f32, y0: f32, x1: f32, y1: f32) {
    primitive(c, GL_QUADS, &[(x0, y0, true), (x1, y0, true), (x1, y1, true), (x0, y1, true)]);
}

fn lit(c: &Context, x: i32, y: i32) -> bool {
    c.read(x, y).is_some_and(|p| p[0] > 0.5)
}

/// The columns of row `y` drawn.
fn row(c: &Context, y: i32) -> Vec<i32> {
    (0..c.width as i32).filter(|&x| lit(c, x, y)).collect()
}

fn feedback(c: &mut Context, kind: u32) {
    c.feedback_buffer(256, kind, 0x2000);
    assert_eq!(c.render_mode(GL_FEEDBACK).value, 0);
}

fn values(leave: &Leave) -> Vec<f32> {
    let (_, bytes) = leave.write.clone().expect("the buffer written");
    bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

fn assert_values(got: &[f32], want: &[f32]) {
    assert_eq!(got.len(), want.len(), "{got:?} against {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() < 1e-4, "{got:?} against {want:?}");
    }
}

fn use_program(c: &mut Context, vs: &str, fs: &str) {
    let mut units = Vec::new();
    for (kind, source) in [(GL_VERTEX_SHADER, vs), (GL_FRAGMENT_SHADER, fs)] {
        let mut s = ShaderObject { kind, source: source.to_string(), ..ShaderObject::default() };
        s.compile();
        assert!(s.status, "{}", s.log);
        units.push((s.stage(), s.compiled.clone()));
    }
    let mut p = ProgramObject::default();
    p.link(&units);
    assert!(p.status, "{}", p.log);
    c.objects.next_shader += 1;
    let name = c.objects.next_shader;
    c.objects.programs.insert(name, p);
    c.program = name;
}

const P: f32 = GL_POLYGON_TOKEN as f32;
const L: f32 = GL_LINE_TOKEN as f32;
const R: f32 = GL_LINE_RESET_TOKEN as f32;
const PT: f32 = GL_POINT_TOKEN as f32;

// ── #196: user clip planes ──────────────────────────────────────────

#[test]
fn a_clip_plane_keeps_what_is_on_its_positive_side() {
    let mut c = context(8, 8);
    // x <= 4 (-x + 4 >= 0).
    c.command(Cmd::ClipPlane(GL_CLIP_PLANE0, [-1.0, 0.0, 0.0, 4.0]));
    quad(&mut c, 0.0, 0.0, 8.0, 8.0);
    assert_eq!(row(&c, 3).len(), 8, "a plane not enabled clips nothing");
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.command(Cmd::Enable(GL_CLIP_PLANE0, true));
    quad(&mut c, 0.0, 0.0, 8.0, 8.0);
    assert_eq!(row(&c, 3), vec![0, 1, 2, 3]);
    // A second plane, y >= 2: both apply.
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.command(Cmd::ClipPlane(GL_CLIP_PLANE0 + 5, [0.0, 1.0, 0.0, -2.0]));
    c.command(Cmd::Enable(GL_CLIP_PLANE0 + 5, true));
    quad(&mut c, 0.0, 0.0, 8.0, 8.0);
    assert!(row(&c, 1).is_empty() && row(&c, 2) == vec![0, 1, 2, 3], "{:?}", row(&c, 2));
}

#[test]
fn a_plane_is_fixed_in_eye_coordinates_by_the_modelview_of_the_moment() {
    let mut c = context(8, 8);
    // Given under a translation by 2: object x <= 4 is eye x <= 6.
    c.command(Cmd::MultMatrix(translate(2.0, 0.0, 0.0)));
    c.command(Cmd::ClipPlane(GL_CLIP_PLANE0, [-1.0, 0.0, 0.0, 4.0]));
    assert_eq!(c.clip_planes[0], [-1.0, 0.0, 0.0, 6.0]);
    c.command(Cmd::LoadIdentity);
    c.command(Cmd::Enable(GL_CLIP_PLANE0, true));
    quad(&mut c, 0.0, 0.0, 8.0, 8.0);
    assert_eq!(row(&c, 4), vec![0, 1, 2, 3, 4, 5]);
    // A plane past the last is GL_INVALID_ENUM.
    c.command(Cmd::ClipPlane(GL_CLIP_PLANE0 + MAX_CLIP_PLANES as u32, [1.0; 4]));
    assert_eq!(c.take_error(), GL_INVALID_ENUM);
}

#[test]
fn clip_planes_clip_lines_and_points_too() {
    let mut c = context(8, 8);
    c.command(Cmd::ClipPlane(GL_CLIP_PLANE0, [-1.0, 0.0, 0.0, 4.0]));
    c.command(Cmd::Enable(GL_CLIP_PLANE0, true));
    primitive(&mut c, GL_LINES, &[(0.0, 4.5, true), (8.0, 4.5, true)]);
    assert_eq!(row(&c, 4), vec![0, 1, 2, 3]);
    primitive(&mut c, GL_POINTS, &[(2.5, 1.5, true), (6.5, 1.5, true)]);
    assert_eq!(row(&c, 1), vec![2]);
}

#[test]
fn feedback_returns_the_polygon_a_plane_cut() {
    let mut c = context(8, 8);
    c.command(Cmd::ClipPlane(GL_CLIP_PLANE0, [-1.0, 0.0, 0.0, 4.0]));
    c.command(Cmd::Enable(GL_CLIP_PLANE0, true));
    feedback(&mut c, GL_2D);
    primitive(&mut c, GL_TRIANGLES, &[(0.0, 0.0, true), (8.0, 0.0, true), (0.0, 8.0, true)]);
    let got = values(&c.render_mode(GL_RENDER));
    assert_values(&got, &[P, 4.0, 0.0, 0.0, 4.0, 0.0, 4.0, 4.0, 0.0, 8.0]);
}

#[test]
fn selection_records_no_hit_for_what_a_plane_clips_away() {
    let mut c = context(8, 8);
    c.command(Cmd::ClipPlane(GL_CLIP_PLANE0, [-1.0, 0.0, 0.0, 4.0]));
    c.command(Cmd::Enable(GL_CLIP_PLANE0, true));
    c.select_buffer(64, 0x1000);
    c.render_mode(GL_SELECT);
    c.command(Cmd::InitNames);
    c.command(Cmd::PushName(1));
    quad(&mut c, 5.0, 1.0, 7.0, 3.0);
    c.command(Cmd::LoadName(2));
    quad(&mut c, 1.0, 1.0, 3.0, 3.0);
    let leave = c.render_mode(GL_RENDER);
    assert_eq!(leave.value, 1, "only the square left of the plane is a hit");
    let (_, bytes) = leave.write.unwrap();
    assert_eq!(u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]), 2);
}

#[test]
fn gl_clip_distance_clips_a_programs_primitives() {
    let mut c = context(8, 8);
    use_program(
        &mut c,
        "#version 130\nvoid main() { gl_Position = gl_ModelViewProjectionMatrix * gl_Vertex; gl_ClipDistance[0] = 4.0 - gl_Vertex.x; gl_ClipDistance[1] = gl_Vertex.y - 2.0; }",
        "#version 130\nvoid main() { gl_FragColor = vec4(1.0); }",
    );
    // Only the distances of enabled planes count.
    c.command(Cmd::Enable(GL_CLIP_PLANE0, true));
    quad(&mut c, 0.0, 0.0, 8.0, 8.0);
    assert_eq!(row(&c, 1), vec![0, 1, 2, 3]);
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.command(Cmd::Enable(GL_CLIP_PLANE0 + 1, true));
    quad(&mut c, 0.0, 0.0, 8.0, 8.0);
    assert!(row(&c, 1).is_empty());
    assert_eq!(row(&c, 2), vec![0, 1, 2, 3]);
    // Redeclared with the size the program uses.
    use_program(
        &mut c,
        "#version 130\nout float gl_ClipDistance[1];\nvoid main() { gl_Position = gl_ModelViewProjectionMatrix * gl_Vertex; gl_ClipDistance[0] = gl_Vertex.x - 5.0; }",
        "#version 130\nvoid main() { gl_FragColor = vec4(1.0); }",
    );
    c.command(Cmd::Enable(GL_CLIP_PLANE0 + 1, false));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    quad(&mut c, 0.0, 0.0, 8.0, 8.0);
    assert_eq!(row(&c, 1), vec![5, 6, 7]);
}

#[test]
fn gl_clip_vertex_is_tested_against_the_eye_planes() {
    let mut c = context(8, 8);
    c.command(Cmd::ClipPlane(GL_CLIP_PLANE0, [-1.0, 0.0, 0.0, 4.0]));
    c.command(Cmd::Enable(GL_CLIP_PLANE0, true));
    // gl_ClipVertex shifted by 2: eye x <= 4 is drawn x <= 2.
    use_program(
        &mut c,
        "#version 120\nvoid main() { gl_Position = ftransform(); gl_ClipVertex = gl_ModelViewMatrix * gl_Vertex + vec4(2.0, 0.0, 0.0, 0.0); }",
        "#version 120\nvoid main() { gl_FragColor = vec4(1.0); }",
    );
    quad(&mut c, 0.0, 0.0, 8.0, 8.0);
    assert_eq!(row(&c, 3), vec![0, 1]);
    // Neither: gl_Position against the plane taken into clip space.
    use_program(&mut c, "#version 120\nvoid main() { gl_Position = ftransform(); }", "#version 120\nvoid main() { gl_FragColor = vec4(1.0); }");
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    quad(&mut c, 0.0, 0.0, 8.0, 8.0);
    assert_eq!(row(&c, 3), vec![0, 1, 2, 3]);
}

#[test]
fn clipping_a_polygon_keeps_its_edge_flags_and_flags_the_new_edge() {
    // Inside the view volume (w 4), cut by a user plane x <= 1.
    let v = |x: f32, y: f32, edge: bool| {
        let mut v = ClipVertex { edge, ..ClipVertex::new([x, y, 0.0, 4.0], vec![]) };
        v.user[0] = 1.0 - x;
        v
    };
    let planes = Planes { volume: true, user: 1 };
    // (1, 0) starts the edge along the plane (a boundary); (1, 1) starts
    // what is left of the hidden edge.
    let triangle = [v(0.0, 0.0, true), v(2.0, 0.0, false), v(0.0, 2.0, true)];
    let clipped = clip_polygon(&triangle, planes);
    let got: Vec<([f32; 2], bool)> = clipped.iter().map(|v| ([v.clip[0], v.clip[1]], v.edge)).collect();
    assert_eq!(got, vec![([0.0, 0.0], true), ([1.0, 0.0], true), ([1.0, 1.0], false), ([0.0, 2.0], true)]);
    // A user plane by its distances.
    let mut a = ClipVertex::new([0.0, 0.0, 0.0, 1.0], vec![]);
    let mut b = ClipVertex::new([0.5, 0.0, 0.0, 1.0], vec![]);
    a.user[3] = 1.0;
    b.user[3] = -1.0;
    let (p, q) = clip_line(&a, &b, Planes { volume: false, user: 1 << 3 }).unwrap();
    assert_eq!((p.clip[0], q.clip[0]), (0.0, 0.25));
    assert!(clip_line(&a, &b, Planes { volume: false, user: 0 }).is_some_and(|(_, q)| q.clip[0] == 0.5));
}

// ── #197: edge flags ────────────────────────────────────────────────

/// A square as two triangles sharing the diagonal A-C, with `flags` for
/// A, B, C (first) and A, C, D (second).
fn square_of_triangles(c: &mut Context, flags: [bool; 6]) {
    let (a, b, cc, d) = ((1.5, 1.5), (6.5, 1.5), (6.5, 6.5), (1.5, 6.5));
    let corners = [a, b, cc, a, cc, d];
    let vertices: Vec<(f32, f32, bool)> = corners.iter().zip(flags).map(|(&(x, y), f)| (x, y, f)).collect();
    primitive(c, GL_TRIANGLES, &vertices);
}

fn interior_drawn(c: &Context) -> bool {
    (2..=5).any(|y| (2..=5).any(|x| lit(c, x, y)))
}

#[test]
fn line_mode_draws_the_boundary_edges_only() {
    let mut c = context(8, 8);
    c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_LINE));
    square_of_triangles(&mut c, [true; 6]);
    assert!(interior_drawn(&c), "with every flag on the diagonal is drawn");
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    // C's flag off in the first, A's in the second: A-C is inner.
    square_of_triangles(&mut c, [true, true, false, false, true, true]);
    assert!(!interior_drawn(&c));
    assert_eq!(row(&c, 1), vec![1, 2, 3, 4, 5, 6], "the outline is drawn");
    assert!(lit(&c, 1, 4) && lit(&c, 6, 4));
}

#[test]
fn a_quad_in_line_mode_is_four_edges_not_two_triangles() {
    let mut c = context(8, 8);
    c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_LINE));
    quad(&mut c, 1.5, 1.5, 6.5, 6.5);
    assert!(!interior_drawn(&c), "no diagonal");
    assert_eq!(row(&c, 1), vec![1, 2, 3, 4, 5, 6]);
    // Through a display list, edge flags included.
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.new_list(1, false);
    square_of_triangles(&mut c, [true, true, false, false, true, true]);
    c.end_list();
    c.command(Cmd::CallList(1));
    assert!(!interior_drawn(&c) && lit(&c, 3, 1));
}

#[test]
fn point_mode_draws_the_vertices_that_start_a_boundary_edge() {
    let mut c = context(8, 8);
    c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_POINT));
    primitive(&mut c, GL_QUADS, &[(1.5, 1.5, true), (6.5, 1.5, false), (6.5, 6.5, true), (1.5, 6.5, true)]);
    assert_eq!(row(&c, 1), vec![1]);
    assert_eq!(row(&c, 6), vec![1, 6]);
}

#[test]
fn front_and_back_faces_take_their_own_polygon_mode() {
    let mut c = context(8, 8);
    c.command(Cmd::PolygonMode(GL_BACK, GL_LINE));
    // Counter-clockwise: the front, filled.
    quad(&mut c, 1.5, 1.5, 6.5, 6.5);
    assert!(interior_drawn(&c));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    // Clockwise: the back, outlined.
    primitive(&mut c, GL_QUADS, &[(1.5, 1.5, true), (1.5, 6.5, true), (6.5, 6.5, true), (6.5, 1.5, true)]);
    assert!(!interior_drawn(&c) && lit(&c, 3, 1));
}

#[test]
fn feedback_in_line_mode_skips_the_hidden_edges() {
    let mut c = context(8, 8);
    c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_LINE));
    feedback(&mut c, GL_2D);
    primitive(&mut c, GL_TRIANGLES, &[(0.0, 0.0, true), (4.0, 0.0, false), (0.0, 4.0, true)]);
    let got = values(&c.render_mode(GL_RENDER));
    // B-C hidden: A-B (the first, a reset), then C-A.
    assert_values(&got, &[R, 0.0, 0.0, 4.0, 0.0, L, 0.0, 4.0, 0.0, 0.0]);
    // In point mode, the vertices whose flag is on.
    c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_POINT));
    feedback(&mut c, GL_2D);
    primitive(&mut c, GL_TRIANGLES, &[(0.0, 0.0, true), (4.0, 0.0, false), (0.0, 4.0, true)]);
    let got = values(&c.render_mode(GL_RENDER));
    assert_values(&got, &[PT, 0.0, 0.0, PT, 0.0, 4.0]);
    // A clipped hidden edge stays hidden; the edge along the plane shows.
    c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_LINE));
    c.command(Cmd::ClipPlane(GL_CLIP_PLANE0, [-1.0, 0.0, 0.0, 2.0]));
    c.command(Cmd::Enable(GL_CLIP_PLANE0, true));
    feedback(&mut c, GL_2D);
    primitive(&mut c, GL_TRIANGLES, &[(0.0, 0.0, true), (4.0, 0.0, false), (0.0, 4.0, true)]);
    let got = values(&c.render_mode(GL_RENDER));
    assert_values(&got, &[R, 0.0, 0.0, 2.0, 0.0, L, 2.0, 0.0, 2.0, 2.0, L, 0.0, 4.0, 0.0, 0.0]);
}

// ── #196-#198 through the API ───────────────────────────────────────

#[test]
fn edge_flag_arrays_clip_planes_and_pointers_through_the_api() {
    use crate::win32::GuestMemory;
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let thread = memory.current_thread();
    super::api::make_current(&ctx, thread, context(8, 8));
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u64]| super::api::call(&ctx, memory, name, args, true).map_or(0, |o| u64::from(o.value));
    let (vertices, flags, select, fb, out) = (0x0060_0000u32, 0x0060_1000u32, 0x0060_2000u32, 0x0060_3000u32, 0x0060_4000u32);
    // glClipPlane reads four doubles; glGetClipPlane gives the eye plane.
    let plane: Vec<u8> = [-1.0f64, 0.0, 0.0, 4.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    memory.write_bytes(out, &plane).unwrap();
    call(&mut memory, "glClipPlane", &[u64::from(GL_CLIP_PLANE0), u64::from(out)]);
    memory.write_bytes(out, &[0; 32]).unwrap();
    call(&mut memory, "glGetClipPlane", &[u64::from(GL_CLIP_PLANE0), u64::from(out)]);
    assert_eq!(memory.read_bytes(out, 32).unwrap(), plane);
    // The planes are GL_TRANSFORM_BIT state: glPopAttrib brings them back.
    call(&mut memory, "glPushAttrib", &[0x1000]);
    memory.write_bytes(out, &[0; 32]).unwrap();
    call(&mut memory, "glClipPlane", &[u64::from(GL_CLIP_PLANE0), u64::from(out)]);
    call(&mut memory, "glPopAttrib", &[]);
    call(&mut memory, "glGetClipPlane", &[u64::from(GL_CLIP_PLANE0), u64::from(out)]);
    assert_eq!(memory.read_bytes(out, 32).unwrap(), plane);
    call(&mut memory, "glGetIntegerv", &[0x0D32, u64::from(out)]);
    assert_eq!(memory.read_u32(out), Some(MAX_CLIP_PLANES as u32));
    // A triangle from arrays, its second vertex's edge flag off, fed
    // back in line mode.
    let xy: Vec<u8> = [0.0f32, 0.0, 4.0, 0.0, 0.0, 4.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    memory.write_bytes(vertices, &xy).unwrap();
    memory.write_bytes(flags, &[1, 0, 1]).unwrap();
    call(&mut memory, "glVertexPointer", &[2, 0x1406, 0, u64::from(vertices)]);
    call(&mut memory, "glEdgeFlagPointer", &[0, u64::from(flags)]);
    call(&mut memory, "glEnableClientState", &[0x8074]);
    call(&mut memory, "glEnableClientState", &[0x8079]);
    assert_eq!(call(&mut memory, "glIsEnabled", &[0x8079]), 1);
    call(&mut memory, "glPolygonMode", &[u64::from(GL_FRONT_AND_BACK), u64::from(GL_LINE)]);
    call(&mut memory, "glFeedbackBuffer", &[64, u64::from(GL_2D), u64::from(fb)]);
    call(&mut memory, "glSelectBuffer", &[16, u64::from(select)]);
    call(&mut memory, "glRenderMode", &[u64::from(GL_FEEDBACK)]);
    call(&mut memory, "glDrawArrays", &[u64::from(GL_TRIANGLES), 0, 3]);
    assert_eq!(call(&mut memory, "glRenderMode", &[u64::from(GL_RENDER)]), 10);
    let got: Vec<f32> = memory.read_bytes(fb, 40).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    assert_values(&got, &[R, 0.0, 0.0, 4.0, 0.0, L, 0.0, 4.0, 0.0, 0.0]);
    // glGetPointerv: eight bytes in a 64-bit program.
    let pointer = |memory: &mut crate::win32::nt6::testing::Sparse, pname: u32| {
        memory.write_bytes(out, &[0xEE; 8]).unwrap();
        call(memory, "glGetPointerv", &[u64::from(pname), u64::from(out)]);
        u64::from_le_bytes(memory.read_bytes(out, 8).unwrap().try_into().unwrap())
    };
    assert_eq!(pointer(&mut memory, 0x0DF3), u64::from(select)); // GL_SELECTION_BUFFER_POINTER
    assert_eq!(pointer(&mut memory, 0x0DF0), u64::from(fb)); // GL_FEEDBACK_BUFFER_POINTER
    assert_eq!(pointer(&mut memory, 0x808E), u64::from(vertices)); // GL_VERTEX_ARRAY_POINTER
    assert_eq!(pointer(&mut memory, 0x8093), u64::from(flags)); // GL_EDGE_FLAG_ARRAY_POINTER
    assert_eq!(pointer(&mut memory, 0x0B71), 0xEEEE_EEEE_EEEE_EEEE, "not a pointer: nothing written");
    assert_eq!(call(&mut memory, "glGetError", &[]), u64::from(GL_INVALID_ENUM));
    // glEdgeFlag between glBegin and glEnd.
    call(&mut memory, "glDisableClientState", &[0x8079]);
    call(&mut memory, "glBegin", &[u64::from(GL_TRIANGLES)]);
    call(&mut memory, "glEdgeFlag", &[0]);
    assert_eq!(call(&mut memory, "glGetError", &[]), 0);
    let edge = super::api::with_current(&ctx, thread, |c, _| c.current.edge).unwrap();
    assert!(!edge);
}

#[test]
fn outlines_keep_their_colour() {
    // As GLPICK draws them: cyan, at pixel centres.
    let mut c = context(16, 16);
    c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_LINE));
    c.command(Cmd::Color([0.0, 1.0, 1.0, 1.0]));
    c.command(Cmd::Begin(GL_TRIANGLES));
    for (x, y, edge) in [(1.5, 1.5, true), (6.5, 1.5, true), (6.5, 6.5, false), (1.5, 1.5, false), (6.5, 6.5, true), (1.5, 6.5, true)] {
        c.command(Cmd::EdgeFlag(edge));
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
    for (x, y) in [(3, 1), (1, 3), (6, 3), (3, 6)] {
        let p = c.read(x, y).unwrap();
        assert!(p[0] < 0.1 && p[1] > 0.9 && p[2] > 0.9, "({x}, {y}): {p:?}");
    }
    assert!(!(2..=5).any(|y| (2..=5).any(|x| c.read(x, y).is_some_and(|p| p[1] > 0.5))));
}

// Polygon offset and facing of polygons drawn as lines and points
// (#211).

const OFFSET_FILL: u32 = 0x8037;
const OFFSET_LINE: u32 = 0x2A02;
const OFFSET_POINT: u32 = 0x2A01;
const ALWAYS: u32 = 0x0207;

/// Depth written everywhere (the test always passes).
fn depth_context(w: u32, h: u32) -> Context {
    let mut c = context(w, h);
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    c.command(Cmd::DepthFunc(ALWAYS));
    c
}

/// The window depth at (x, y) from the bottom left.
fn depth_at(c: &Context, x: i32, y: i32) -> f32 {
    c.read_depth(x, y).unwrap()
}

/// A quad over [1.5, 6.5] x [1.5, 6.5] whose object z is `slope` times x (the
/// window depth then falls by slope / 20 a pixel to the right).
fn tilted_quad(c: &mut Context, slope: f32) {
    c.command(Cmd::Color(WHITE));
    c.command(Cmd::Begin(GL_QUADS));
    for (x, y) in [(1.5, 1.5), (6.5, 1.5), (6.5, 6.5), (1.5, 6.5)] {
        c.command(Cmd::Vertex([x, y, slope * x, 1.0]));
    }
    c.command(Cmd::End);
}

#[test]
fn the_slope_factor_offsets_a_filled_polygon_by_its_depth_slope() {
    // Without an offset, then with factor 1: m = 1/20 (depth falls by
    // 0.05 a pixel), so every pixel is 0.05 deeper.
    let mut plain = depth_context(8, 8);
    tilted_quad(&mut plain, 1.0);
    let mut c = depth_context(8, 8);
    c.command(Cmd::Enable(OFFSET_FILL, true));
    c.command(Cmd::PolygonOffset(1.0, 0.0));
    tilted_quad(&mut c, 1.0);
    for (x, y) in [(2, 2), (4, 5), (5, 3)] {
        let d = depth_at(&c, x, y) - depth_at(&plain, x, y);
        assert!((d - 0.05).abs() < 1e-4, "({x}, {y}): {d}");
    }
    // Factor and units together; a negative factor pulls forward.
    let mut c = depth_context(8, 8);
    c.command(Cmd::Enable(OFFSET_FILL, true));
    c.command(Cmd::PolygonOffset(-2.0, 1000.0));
    tilted_quad(&mut c, 1.0);
    let d = depth_at(&c, 4, 4) - depth_at(&plain, 4, 4);
    assert!((d - (-0.1 + 1000.0 / 16_777_216.0)).abs() < 1e-4, "{d}");
}

#[test]
fn a_flat_polygon_has_no_slope_to_offset_by() {
    let mut c = depth_context(8, 8);
    c.command(Cmd::Enable(OFFSET_FILL, true));
    c.command(Cmd::PolygonOffset(5.0, 0.0));
    tilted_quad(&mut c, 0.0);
    assert!((depth_at(&c, 4, 4) - 0.5).abs() < 1e-6);
}

#[test]
fn polygons_drawn_as_lines_take_the_line_offset() {
    // The outline only: GL_POLYGON_OFFSET_FILL leaves it alone,
    // GL_POLYGON_OFFSET_LINE moves it.
    let draw = |c: &mut Context, cap: u32| {
        c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_LINE));
        c.command(Cmd::Enable(cap, true));
        c.command(Cmd::PolygonOffset(0.0, -1000.0));
        tilted_quad(c, 0.0);
    };
    let mut fill = depth_context(8, 8);
    draw(&mut fill, OFFSET_FILL);
    assert!(fill.read_depth(3, 1).is_some_and(|d| d < 1.0), "the bottom edge drawn");
    assert_eq!(depth_at(&fill, 3, 1), 0.5);
    let mut line = depth_context(8, 8);
    draw(&mut line, OFFSET_LINE);
    assert!((depth_at(&line, 3, 1) - (0.5 - 1000.0 / 16_777_216.0)).abs() < 1e-7, "{}", depth_at(&line, 3, 1));
    // The interior is not drawn, offset or not.
    assert!(!lit(&line, 4, 4));
    // The slope of the polygon, not of the line: a tilted outline's
    // bottom edge (along x) is offset by the quad's m.
    let mut plain = depth_context(8, 8);
    plain.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_LINE));
    tilted_quad(&mut plain, 1.0);
    let mut c = depth_context(8, 8);
    c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_LINE));
    c.command(Cmd::Enable(OFFSET_LINE, true));
    c.command(Cmd::PolygonOffset(1.0, 0.0));
    tilted_quad(&mut c, 1.0);
    // The left edge (along y, where the line itself is flat in depth).
    let d = depth_at(&c, 1, 4) - depth_at(&plain, 1, 4);
    assert!((d - 0.05).abs() < 1e-4, "{d}");
}

#[test]
fn polygons_drawn_as_points_take_the_point_offset() {
    let mut c = depth_context(8, 8);
    c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_POINT));
    c.command(Cmd::Enable(OFFSET_LINE, true));
    c.command(Cmd::PolygonOffset(0.0, -1000.0));
    tilted_quad(&mut c, 0.0);
    assert_eq!(depth_at(&c, 1, 1), 0.5, "the line offset is not the point one");
    let mut c = depth_context(8, 8);
    c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_POINT));
    c.command(Cmd::Enable(OFFSET_POINT, true));
    c.command(Cmd::PolygonOffset(0.0, -1000.0));
    tilted_quad(&mut c, 0.0);
    assert!(lit(&c, 1, 1));
    assert!((depth_at(&c, 1, 1) - (0.5 - 1000.0 / 16_777_216.0)).abs() < 1e-7);
}

#[test]
fn an_offset_outline_shows_over_its_own_filled_polygon() {
    // The hidden-line drawing: the model filled, then its outline in a
    // colour of its own pulled forward, the depth test GL_LESS.
    let mut c = context(8, 8);
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    c.command(Cmd::Clear(GL_DEPTH_BUFFER_BIT));
    tilted_quad(&mut c, 0.5);
    c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_LINE));
    c.command(Cmd::Enable(OFFSET_LINE, true));
    c.command(Cmd::PolygonOffset(-1.0, -1.0));
    c.command(Cmd::Color([0.0, 1.0, 0.0, 1.0]));
    c.command(Cmd::Begin(GL_QUADS));
    for (x, y) in [(1.5, 1.5), (6.5, 1.5), (6.5, 6.5), (1.5, 6.5)] {
        c.command(Cmd::Vertex([x, y, 0.5 * x, 1.0]));
    }
    c.command(Cmd::End);
    let green = |x: i32, y: i32| c.read(x, y).is_some_and(|p| p[1] > 0.5 && p[0] < 0.5);
    let outline = [(3, 1), (4, 1), (5, 1), (1, 3), (1, 4), (6, 4)];
    assert!(outline.iter().all(|&(x, y)| green(x, y)), "{:?}", outline.iter().filter(|&&(x, y)| !green(x, y)).collect::<Vec<_>>());
    assert!(!green(4, 4), "the inside stays the filled colour");
}

/// A quad over [1.5, 6.5] x [1.5, 6.5], counter-clockwise (front) or clockwise
/// (back).
fn facing_quad(c: &mut Context, front: bool) {
    let mut corners = vec![(1.5, 1.5), (6.5, 1.5), (6.5, 6.5), (1.5, 6.5)];
    if !front {
        corners.reverse();
    }
    c.command(Cmd::Begin(GL_QUADS));
    for (x, y) in corners {
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
}

fn color_at(c: &Context, x: i32, y: i32) -> [u8; 3] {
    let p = c.read(x, y).unwrap();
    [p[0], p[1], p[2]].map(|v| (v * 255.0 + 0.5) as u8)
}

#[test]
fn outlines_and_vertices_face_as_their_polygon_in_a_shader() {
    for mode in [GL_LINE, GL_POINT] {
        for front in [true, false] {
            let mut c = context(8, 8);
            use_program(&mut c, "void main() { gl_Position = ftransform(); }", "void main() { gl_FragColor = gl_FrontFacing ? vec4(0.0, 1.0, 0.0, 1.0) : vec4(1.0, 0.0, 0.0, 1.0); }");
            c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, mode));
            facing_quad(&mut c, front);
            let want = if front { [0, 255, 0] } else { [255, 0, 0] };
            let (x, y) = if mode == GL_POINT { (1, 1) } else { (3, 1) };
            assert_eq!(color_at(&c, x, y), want, "mode {mode:x}, front {front}");
        }
    }
}

/// Lighting with no light on: a vertex's colour is its material's
/// emission (plus the scene's ambient times the material's).
fn two_sided(c: &mut Context, two_side: bool) {
    c.command(Cmd::Enable(GL_LIGHTING, true));
    c.command(Cmd::LightModel(GL_LIGHT_MODEL_AMBIENT, [0.0; 4]));
    c.command(Cmd::LightModel(GL_LIGHT_MODEL_TWO_SIDE, [f32::from(u8::from(two_side)), 0.0, 0.0, 0.0]));
    c.command(Cmd::Material(GL_FRONT, GL_EMISSION, [0.0, 1.0, 0.0, 1.0]));
    c.command(Cmd::Material(GL_BACK, GL_EMISSION, [1.0, 0.0, 0.0, 1.0]));
}

#[test]
fn two_sided_lighting_colours_back_faces_by_the_back_material() {
    for mode in [GL_FILL, GL_LINE] {
        for front in [true, false] {
            let mut c = context(8, 8);
            two_sided(&mut c, true);
            c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, mode));
            facing_quad(&mut c, front);
            let want = if front { [0, 255, 0] } else { [255, 0, 0] };
            // On the outline (row 1, a fill leaves it out) or inside.
            let (x, y) = if mode == GL_LINE { (3, 1) } else { (4, 4) };
            assert_eq!(color_at(&c, x, y), want, "mode {mode:x}, front {front}");
        }
    }
    // One-sided: the back face lit as the front.
    let mut c = context(8, 8);
    two_sided(&mut c, false);
    facing_quad(&mut c, false);
    assert_eq!(color_at(&c, 4, 4), [0, 255, 0]);
}

#[test]
fn two_sided_lighting_turns_the_back_faces_normal_around() {
    // A light along +z; the quad's normal +z. The front is lit by the
    // diffuse term; seen from the back the normal turns away from the
    // light, so the back is dark.
    let light = |c: &mut Context, front: bool| {
        c.command(Cmd::Enable(GL_LIGHTING, true));
        c.command(Cmd::LightModel(GL_LIGHT_MODEL_AMBIENT, [0.0; 4]));
        c.command(Cmd::LightModel(GL_LIGHT_MODEL_TWO_SIDE, [1.0, 0.0, 0.0, 0.0]));
        c.command(Cmd::Enable(GL_LIGHT0, true));
        c.command(Cmd::Light(GL_LIGHT0, GL_DIFFUSE, [1.0; 4]));
        c.command(Cmd::Light(GL_LIGHT0, GL_POSITION, [0.0, 0.0, 1.0, 0.0]));
        c.command(Cmd::Material(GL_FRONT_AND_BACK, GL_DIFFUSE, [1.0; 4]));
        c.command(Cmd::Material(GL_FRONT_AND_BACK, GL_AMBIENT, [0.0, 0.0, 0.0, 1.0]));
        c.command(Cmd::Normal([0.0, 0.0, 1.0]));
        facing_quad(c, front);
    };
    let mut c = context(8, 8);
    light(&mut c, true);
    assert_eq!(color_at(&c, 4, 4), [255, 255, 255]);
    let mut c = context(8, 8);
    light(&mut c, false);
    assert_eq!(color_at(&c, 4, 4), [0, 0, 0]);
}

// ── #222: gl_BackColor and GL_VERTEX_PROGRAM_TWO_SIDE ────────────────

/// A program of a vertex shader alone (the fixed function colours).
fn use_vertex_program(c: &mut Context, vs: &str) {
    let mut s = ShaderObject { kind: GL_VERTEX_SHADER, source: vs.to_string(), ..ShaderObject::default() };
    s.compile();
    assert!(s.status, "{}", s.log);
    let mut p = ProgramObject::default();
    p.link(&[(s.stage(), s.compiled.clone())]);
    assert!(p.status, "{}", p.log);
    c.objects.next_shader += 1;
    let name = c.objects.next_shader;
    c.objects.programs.insert(name, p);
    c.program = name;
}

/// A program of a fragment shader alone (the fixed function's vertices).
fn use_fragment_program(c: &mut Context, fs: &str) {
    let mut s = ShaderObject { kind: GL_FRAGMENT_SHADER, source: fs.to_string(), ..ShaderObject::default() };
    s.compile();
    assert!(s.status, "{}", s.log);
    let mut p = ProgramObject::default();
    p.link(&[(s.stage(), s.compiled.clone())]);
    assert!(p.status, "{}", p.log);
    c.objects.next_shader += 1;
    let name = c.objects.next_shader;
    c.objects.programs.insert(name, p);
    c.program = name;
}

const FRONT_GREEN_BACK_RED: &str = "void main() { gl_Position = ftransform(); gl_FrontColor = vec4(0.0, 1.0, 0.0, 1.0); gl_BackColor = vec4(1.0, 0.0, 0.0, 1.0); }";
const FRAGMENT_COLOUR: &str = "void main() { gl_FragColor = gl_Color; }";

#[test]
fn a_back_facing_polygon_takes_the_vertex_shaders_back_colour() {
    for mode in [GL_FILL, GL_LINE] {
        for front in [true, false] {
            let mut c = context(8, 8);
            use_program(&mut c, FRONT_GREEN_BACK_RED, FRAGMENT_COLOUR);
            c.command(Cmd::Enable(GL_VERTEX_PROGRAM_TWO_SIDE, true));
            c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, mode));
            facing_quad(&mut c, front);
            let want = if front { [0, 255, 0] } else { [255, 0, 0] };
            let (x, y) = if mode == GL_LINE { (3, 1) } else { (4, 4) };
            assert_eq!(color_at(&c, x, y), want, "mode {mode:x}, front {front}");
        }
    }
}

#[test]
fn without_vertex_program_two_side_both_faces_take_the_front_colour() {
    for front in [true, false] {
        let mut c = context(8, 8);
        use_program(&mut c, FRONT_GREEN_BACK_RED, FRAGMENT_COLOUR);
        facing_quad(&mut c, front);
        assert_eq!(color_at(&c, 4, 4), [0, 255, 0], "front {front}");
    }
}

#[test]
fn two_sided_lighting_alone_does_not_choose_a_shaders_back_colour() {
    // GL_LIGHT_MODEL_TWO_SIDE is the fixed function's: with a vertex
    // shader GL_VERTEX_PROGRAM_TWO_SIDE decides.
    let mut c = context(8, 8);
    two_sided(&mut c, true);
    use_program(&mut c, FRONT_GREEN_BACK_RED, FRAGMENT_COLOUR);
    facing_quad(&mut c, false);
    assert_eq!(color_at(&c, 4, 4), [0, 255, 0]);
}

#[test]
fn a_back_facing_polygon_takes_the_back_secondary_colour() {
    let vs = "void main() { gl_Position = ftransform(); gl_FrontColor = vec4(0.0); gl_BackColor = vec4(0.0); \
              gl_FrontSecondaryColor = vec4(0.0, 0.0, 1.0, 1.0); gl_BackSecondaryColor = vec4(1.0, 1.0, 0.0, 1.0); }";
    for front in [true, false] {
        let mut c = context(8, 8);
        use_program(&mut c, vs, "void main() { gl_FragColor = vec4(gl_Color.rgb + gl_SecondaryColor.rgb, 1.0); }");
        c.command(Cmd::Enable(GL_VERTEX_PROGRAM_TWO_SIDE, true));
        facing_quad(&mut c, front);
        let want = if front { [0, 0, 255] } else { [255, 255, 0] };
        assert_eq!(color_at(&c, 4, 4), want, "front {front}");
    }
}

#[test]
fn the_back_colour_reaches_the_fixed_functions_fragments() {
    // A vertex shader with no fragment shader: the fixed function's
    // colour is gl_BackColor on a back face.
    for front in [true, false] {
        let mut c = context(8, 8);
        use_vertex_program(&mut c, FRONT_GREEN_BACK_RED);
        c.command(Cmd::Enable(GL_VERTEX_PROGRAM_TWO_SIDE, true));
        facing_quad(&mut c, front);
        let want = if front { [0, 255, 0] } else { [255, 0, 0] };
        assert_eq!(color_at(&c, 4, 4), want, "front {front}");
    }
}

#[test]
fn back_colours_are_interpolated_per_vertex() {
    // gl_BackColor from gl_Color: a back face red on its left corners
    // and blue on its right shades from one to the other.
    let vs = "void main() { gl_Position = ftransform(); gl_FrontColor = vec4(0.0, 1.0, 0.0, 1.0); gl_BackColor = gl_Color; }";
    let mut c = context(8, 8);
    use_program(&mut c, vs, FRAGMENT_COLOUR);
    c.command(Cmd::Enable(GL_VERTEX_PROGRAM_TWO_SIDE, true));
    c.command(Cmd::Begin(GL_QUADS));
    // Clockwise: a back face.
    for (x, y) in [(0.0, 0.0), (0.0, 8.0), (8.0, 8.0), (8.0, 0.0)] {
        c.command(Cmd::Color(if x == 0.0 { [1.0, 0.0, 0.0, 1.0] } else { [0.0, 0.0, 1.0, 1.0] }));
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
    let (left, right) = (color_at(&c, 0, 4), color_at(&c, 7, 4));
    assert!(left[0] > 200 && left[2] < 55 && left[1] == 0, "{left:?}");
    assert!(right[2] > 200 && right[0] < 55 && right[1] == 0, "{right:?}");
}

#[test]
fn back_colours_offsets_follow_the_values_they_are_given() {
    let extras = |two_side: bool, back: Vec<(usize, usize)>| Extras { two_side, back, ..Extras::default() };
    // The fixed function's: the last four over the first four.
    assert_eq!(extras(true, Vec::new()).back_colours(12), vec![(0, 8)]);
    assert_eq!(extras(true, Vec::new()).back_colours(4), vec![]);
    // A shader's, where its outputs are; ones past the values left out.
    assert_eq!(extras(true, vec![(4, 12), (8, 16)]).back_colours(16), vec![(4, 12)]);
    assert_eq!(extras(false, vec![(4, 12)]).back_colours(16), vec![]);
}

// ── #230: glShadeModel(GL_FLAT) with a vertex shader ─────────────────

const PASS_COLOUR: &str = "void main() { gl_Position = ftransform(); gl_FrontColor = gl_Color; }";

/// A quad over the context with a colour a corner (red, green, blue,
/// white), counter-clockwise (`front`) or clockwise, drawn flat or
/// smooth; its colours at the four corner pixels.
fn four_colour_quad(c: &mut Context, flat: bool, front: bool) -> [[u8; 3]; 4] {
    c.command(Cmd::ShadeModel(if flat { GL_FLAT } else { 0x1D01 }));
    let mut corners = vec![(0.0, 0.0), (8.0, 0.0), (8.0, 8.0), (0.0, 8.0)];
    if !front {
        corners.reverse();
    }
    let colours = [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], [1.0; 4]];
    c.command(Cmd::Begin(GL_QUADS));
    for ((x, y), colour) in corners.into_iter().zip(colours) {
        c.command(Cmd::Color(colour));
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
    [(0, 0), (7, 0), (7, 7), (0, 7)].map(|(x, y)| color_at(c, x, y))
}

/// The provoking vertex of a quad is its last: white throughout.
const FLAT_QUAD: [[u8; 3]; 4] = [[255, 255, 255]; 4];

#[test]
fn flat_shading_takes_a_vertex_shaders_colour_from_the_provoking_vertex() {
    // The fixed function, then a vertex and a fragment shader, a vertex
    // shader alone and a fragment shader alone: the same quad, the same
    // colours.
    let programs: [(&str, Option<&str>, Option<&str>); 4] = [
        ("fixed", None, None),
        ("both", Some(PASS_COLOUR), Some(FRAGMENT_COLOUR)),
        ("vertex", Some(PASS_COLOUR), None),
        ("fragment", None, Some(FRAGMENT_COLOUR)),
    ];
    for (what, vs, fs) in programs {
        for flat in [true, false] {
            let mut c = context(8, 8);
            match (vs, fs) {
                (Some(vs), Some(fs)) => use_program(&mut c, vs, fs),
                (Some(vs), None) => use_vertex_program(&mut c, vs),
                (None, Some(fs)) => use_fragment_program(&mut c, fs),
                (None, None) => {}
            }
            let got = four_colour_quad(&mut c, flat, true);
            if flat {
                assert_eq!(got, FLAT_QUAD, "{what}");
            } else {
                // Smooth: each corner near its own vertex's colour.
                assert!(got[0][0] > 200 && got[0][1] < 60 && got[0][2] < 60, "{what} {got:?}");
                assert!(got[1][1] > 200 && got[1][0] < 60, "{what} {got:?}");
            }
        }
    }
}

#[test]
fn flat_shading_leaves_user_varyings_to_their_qualifiers() {
    // A user varying is the shader's to qualify: glShadeModel leaves it
    // smooth, and a `flat` one stays flat under GL_SMOOTH.
    let vs = "varying vec4 v; flat varying vec4 f; void main() { gl_Position = ftransform(); v = gl_Color; f = gl_Color; gl_FrontColor = gl_Color; }";
    let mut c = context(8, 8);
    use_program(&mut c, vs, "varying vec4 v; void main() { gl_FragColor = v; }");
    let got = four_colour_quad(&mut c, true, true);
    assert!(got[0][0] > 200 && got[0][1] < 60, "{got:?}");
    let mut c = context(8, 8);
    use_program(&mut c, vs, "flat varying vec4 f; void main() { gl_FragColor = f; }");
    assert_eq!(four_colour_quad(&mut c, false, true), FLAT_QUAD);
}

#[test]
fn flat_shading_takes_the_back_colours_from_the_provoking_vertex() {
    let vs = "void main() { gl_Position = ftransform(); gl_FrontColor = vec4(0.0); gl_BackColor = gl_Color; \
              gl_FrontSecondaryColor = vec4(0.0); gl_BackSecondaryColor = gl_Color; }";
    let mut c = context(8, 8);
    use_program(&mut c, vs, "void main() { gl_FragColor = vec4(gl_SecondaryColor.rgb, 1.0); }");
    c.command(Cmd::Enable(GL_VERTEX_PROGRAM_TWO_SIDE, true));
    assert_eq!(four_colour_quad(&mut c, true, false), FLAT_QUAD);
    let mut c = context(8, 8);
    use_program(&mut c, vs, FRAGMENT_COLOUR);
    c.command(Cmd::Enable(GL_VERTEX_PROGRAM_TWO_SIDE, true));
    assert_eq!(four_colour_quad(&mut c, true, false), FLAT_QUAD);
    // A vertex shader alone: the fixed function's back colour.
    let mut c = context(8, 8);
    use_vertex_program(&mut c, vs);
    c.command(Cmd::Enable(GL_VERTEX_PROGRAM_TWO_SIDE, true));
    assert_eq!(four_colour_quad(&mut c, true, false), FLAT_QUAD);
}

// ── #224: glGetMaterial and the light model through glGet ───────────

#[test]
fn a_material_read_back_is_the_one_drawn_with() {
    let mut c = context(8, 8);
    c.command(Cmd::Material(GL_FRONT_AND_BACK, GL_AMBIENT_AND_DIFFUSE, [0.1, 0.2, 0.3, 0.4]));
    c.command(Cmd::Material(GL_BACK, GL_SHININESS, [12.0, 0.0, 0.0, 0.0]));
    for face in [GL_FRONT, GL_BACK] {
        assert_eq!(c.material_values(face, GL_AMBIENT), Some(vec![0.1, 0.2, 0.3, 0.4]));
        assert_eq!(c.material_values(face, GL_DIFFUSE), Some(vec![0.1, 0.2, 0.3, 0.4]));
    }
    assert_eq!(c.material_values(GL_FRONT, GL_SHININESS), Some(vec![0.0]));
    assert_eq!(c.material_values(GL_BACK, GL_SHININESS), Some(vec![12.0]));
    assert_eq!(c.material_values(GL_FRONT_AND_BACK, GL_AMBIENT), None);
    assert_eq!(c.material_values(GL_FRONT, GL_AMBIENT_AND_DIFFUSE), None);
}

type Mem = crate::win32::nt6::testing::Sparse;

#[test]
fn materials_and_the_light_model_read_back_through_the_api() {
    use crate::win32::GuestMemory;
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let thread = memory.current_thread();
    super::api::make_current(&ctx, thread, context(8, 8));
    let call = |memory: &mut Mem, name: &str, args: &[u64]| super::api::call(&ctx, memory, name, args, true).map_or(0, |o| u64::from(o.value));
    let (input, out) = (0x0060_0000u32, 0x0060_1000u32);
    let floats = |memory: &mut Mem, n: u32| -> Vec<f32> { (0..n).map(|i| f32::from_bits(memory.read_u32(out + i * 4).unwrap())).collect() };
    let ints = |memory: &mut Mem, n: u32| -> Vec<i32> { (0..n).map(|i| memory.read_u32(out + i * 4).unwrap() as i32).collect() };
    let write = |memory: &mut Mem, v: &[f32]| {
        let bytes: Vec<u8> = v.iter().flat_map(|f| f.to_le_bytes()).collect();
        memory.write_bytes(input, &bytes).unwrap();
    };
    let material = |memory: &mut Mem, name: &str, face: u32, pname: u32| {
        memory.write_bytes(out, &[0xAB; 16]).unwrap();
        call(memory, name, &[u64::from(face), u64::from(pname), u64::from(out)]);
    };
    let state = |memory: &mut Mem, name: &str, pname: u32| {
        memory.write_bytes(out, &[0xAB; 16]).unwrap();
        call(memory, name, &[u64::from(pname), u64::from(out)]);
    };
    // Defaults: the front and back materials alike.
    for face in [GL_FRONT, GL_BACK] {
        material(&mut memory, "glGetMaterialfv", face, GL_AMBIENT);
        assert_eq!(floats(&mut memory, 4), [0.2, 0.2, 0.2, 1.0]);
        material(&mut memory, "glGetMaterialfv", face, GL_DIFFUSE);
        assert_eq!(floats(&mut memory, 4), [0.8, 0.8, 0.8, 1.0]);
        material(&mut memory, "glGetMaterialfv", face, GL_COLOR_INDEXES);
        assert_eq!(floats(&mut memory, 3), [0.0, 1.0, 1.0]);
    }
    // Set one face: the other keeps its own.
    write(&mut memory, &[1.0, 0.0, 0.5, 1.0]);
    call(&mut memory, "glMaterialfv", &[u64::from(GL_BACK), u64::from(GL_EMISSION), u64::from(input)]);
    call(&mut memory, "glMateriali", &[u64::from(GL_FRONT), u64::from(GL_SHININESS), 40]);
    write(&mut memory, &[0.0, 0.0, 1.0, 1.0]);
    call(&mut memory, "glMaterialfv", &[u64::from(GL_FRONT_AND_BACK), u64::from(GL_SPECULAR), u64::from(input)]);
    write(&mut memory, &[3.0, 7.0, 9.0]);
    call(&mut memory, "glMaterialfv", &[u64::from(GL_FRONT), u64::from(GL_COLOR_INDEXES), u64::from(input)]);
    material(&mut memory, "glGetMaterialfv", GL_BACK, GL_EMISSION);
    assert_eq!(floats(&mut memory, 4), [1.0, 0.0, 0.5, 1.0]);
    material(&mut memory, "glGetMaterialfv", GL_FRONT, GL_EMISSION);
    assert_eq!(floats(&mut memory, 4), [0.0, 0.0, 0.0, 1.0]);
    material(&mut memory, "glGetMaterialfv", GL_FRONT, GL_SHININESS);
    assert_eq!(floats(&mut memory, 1), [40.0]);
    material(&mut memory, "glGetMaterialfv", GL_BACK, GL_SHININESS);
    assert_eq!(floats(&mut memory, 1), [0.0]);
    for face in [GL_FRONT, GL_BACK] {
        material(&mut memory, "glGetMaterialfv", face, GL_SPECULAR);
        assert_eq!(floats(&mut memory, 4), [0.0, 0.0, 1.0, 1.0]);
    }
    material(&mut memory, "glGetMaterialfv", GL_FRONT, GL_COLOR_INDEXES);
    assert_eq!(floats(&mut memory, 3), [3.0, 7.0, 9.0]);
    // As integers: colours over the whole range, the rest rounded.
    material(&mut memory, "glGetMaterialiv", GL_BACK, GL_EMISSION);
    assert_eq!(ints(&mut memory, 4), [i32::MAX, 0, 1_073_741_824, i32::MAX]);
    material(&mut memory, "glGetMaterialiv", GL_FRONT, GL_SHININESS);
    assert_eq!(ints(&mut memory, 1), [40]);
    material(&mut memory, "glGetMaterialiv", GL_FRONT, GL_COLOR_INDEXES);
    assert_eq!(ints(&mut memory, 3), [3, 7, 9]);
    assert_eq!(call(&mut memory, "glGetError", &[]), 0);
    // Both faces at once, or a parameter one can only set:
    // GL_INVALID_ENUM, nothing written.
    for (face, pname) in [(GL_FRONT_AND_BACK, GL_AMBIENT), (GL_FRONT, GL_AMBIENT_AND_DIFFUSE), (GL_FRONT, GL_POSITION)] {
        material(&mut memory, "glGetMaterialfv", face, pname);
        assert_eq!(call(&mut memory, "glGetError", &[]), u64::from(GL_INVALID_ENUM), "{face:x} {pname:x}");
        assert_eq!(memory.read_u32(out), Some(0xABAB_ABAB));
    }
    // GL_LIGHT_MODEL_TWO_SIDE.
    state(&mut memory, "glGetBooleanv", GL_LIGHT_MODEL_TWO_SIDE);
    assert_eq!(memory.read_bytes(out, 1).unwrap(), [0]);
    call(&mut memory, "glLightModeli", &[u64::from(GL_LIGHT_MODEL_TWO_SIDE), 1]);
    state(&mut memory, "glGetBooleanv", GL_LIGHT_MODEL_TWO_SIDE);
    assert_eq!(memory.read_bytes(out, 1).unwrap(), [1]);
    state(&mut memory, "glGetIntegerv", GL_LIGHT_MODEL_TWO_SIDE);
    assert_eq!(ints(&mut memory, 1), [1]);
    // GL_LIGHT_MODEL_AMBIENT: floats as set, integers over the range.
    state(&mut memory, "glGetFloatv", GL_LIGHT_MODEL_AMBIENT);
    assert_eq!(floats(&mut memory, 4), [0.2, 0.2, 0.2, 1.0]);
    write(&mut memory, &[0.5, 0.0, 1.0, 1.0]);
    call(&mut memory, "glLightModelfv", &[u64::from(GL_LIGHT_MODEL_AMBIENT), u64::from(input)]);
    state(&mut memory, "glGetFloatv", GL_LIGHT_MODEL_AMBIENT);
    assert_eq!(floats(&mut memory, 4), [0.5, 0.0, 1.0, 1.0]);
    state(&mut memory, "glGetIntegerv", GL_LIGHT_MODEL_AMBIENT);
    assert_eq!(ints(&mut memory, 4), [1_073_741_824, 0, i32::MAX, i32::MAX]);
    // GL_VERTEX_PROGRAM_TWO_SIDE is a capability.
    state(&mut memory, "glGetBooleanv", GL_VERTEX_PROGRAM_TWO_SIDE);
    assert_eq!(memory.read_bytes(out, 1).unwrap(), [0]);
    call(&mut memory, "glEnable", &[u64::from(GL_VERTEX_PROGRAM_TWO_SIDE)]);
    state(&mut memory, "glGetBooleanv", GL_VERTEX_PROGRAM_TWO_SIDE);
    assert_eq!(memory.read_bytes(out, 1).unwrap(), [1]);
    assert_eq!(call(&mut memory, "glIsEnabled", &[u64::from(GL_VERTEX_PROGRAM_TWO_SIDE)]), 1);
    assert_eq!(call(&mut memory, "glGetError", &[]), 0);
}
