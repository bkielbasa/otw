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
