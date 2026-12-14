//! glRenderMode's selection and feedback (#174): hit records with the
//! name stack and the depth range of what reached the clip volume,
//! gluPickMatrix's pick region, and the feedback buffer's tokens and
//! vertex layouts.

use super::context::*;
use super::select::*;

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

/// A context with a 2D projection of [0, w] x [0, h] (y up) and depth
/// [-10, 10]: eye z 0 is window depth 0.5, -5 is 0.75, 5 is 0.25.
fn context(w: u32, h: u32) -> Context {
    let mut c = Context::new(w, h);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(ortho(0.0, w as f64, 0.0, h as f64, -10.0, 10.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c
}

fn primitive(c: &mut Context, mode: u32, vertices: &[[f32; 3]]) {
    c.command(Cmd::Begin(mode));
    for v in vertices {
        c.command(Cmd::Vertex([v[0], v[1], v[2], 1.0]));
    }
    c.command(Cmd::End);
}

/// A counter-clockwise quad at depth z.
fn quad(c: &mut Context, x0: f32, y0: f32, x1: f32, y1: f32, z: f32) {
    primitive(c, GL_QUADS, &[[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]]);
}

fn select(c: &mut Context, size: i32) {
    c.select_buffer(size, 0x1000);
    assert_eq!(c.render_mode(GL_SELECT).value, 0, "leaving GL_RENDER returns 0");
    c.command(Cmd::InitNames);
}

fn words(leave: &Leave) -> Vec<u32> {
    let (_, bytes) = leave.write.clone().expect("the buffer written");
    bytes.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

fn values(leave: &Leave) -> Vec<f32> {
    let (_, bytes) = leave.write.clone().expect("the buffer written");
    bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

/// A hit record's depth as a window depth.
fn depth(word: u32) -> f64 {
    f64::from(word) / 4_294_967_295.0
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-5
}

fn assert_values(got: &[f32], want: &[f32]) {
    assert_eq!(got.len(), want.len(), "{got:?} against {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() < 1e-4, "{got:?} against {want:?}");
    }
}

#[test]
fn selection_records_a_hit_for_each_name_drawn_inside_the_view() {
    let mut c = context(8, 8);
    select(&mut c, 64);
    c.command(Cmd::PushName(0));
    c.command(Cmd::LoadName(7));
    quad(&mut c, 1.0, 1.0, 3.0, 3.0, 0.0);
    // Outside the clip volume: no hit.
    c.command(Cmd::LoadName(8));
    quad(&mut c, 20.0, 20.0, 30.0, 30.0, 0.0);
    c.command(Cmd::LoadName(9));
    quad(&mut c, 4.0, 4.0, 6.0, 6.0, -5.0);
    let leave = c.render_mode(GL_RENDER);
    assert_eq!(leave.value, 2, "two hit records");
    assert_eq!(leave.write.as_ref().map(|w| w.0), Some(0x1000));
    let w = words(&leave);
    assert_eq!(w.len(), 8);
    // Names on the stack, minimum and maximum depth, the names.
    assert_eq!([w[0], w[3]], [1, 7]);
    assert!(near(depth(w[1]), 0.5) && near(depth(w[2]), 0.5), "{w:?}");
    assert_eq!([w[4], w[7]], [1, 9]);
    assert!(near(depth(w[5]), 0.75) && near(depth(w[6]), 0.75), "{w:?}");
    // Nothing was drawn.
    assert!(c.color.iter().all(|&p| p == 0));
    assert_eq!(c.picking.mode, GL_RENDER);
}

#[test]
fn a_hit_spans_the_depths_of_what_is_left_after_clipping() {
    let mut c = context(8, 8);
    select(&mut c, 64);
    c.command(Cmd::PushName(1));
    // From x -8 (depth 0.25) to 8 (0.75): only x 0..8 is in the view,
    // whose depths are 0.5 to 0.75.
    primitive(&mut c, GL_LINES, &[[-8.0, 4.0, 5.0], [8.0, 4.0, -5.0]]);
    let w = words(&c.render_mode(GL_RENDER));
    assert_eq!(w[0], 1);
    assert!(near(depth(w[1]), 0.5), "{}", depth(w[1]));
    assert!(near(depth(w[2]), 0.75), "{}", depth(w[2]));
    // A tilted triangle: its corners' depths.
    select(&mut c, 64);
    c.command(Cmd::PushName(2));
    primitive(&mut c, GL_TRIANGLES, &[[1.0, 1.0, 5.0], [6.0, 1.0, 0.0], [1.0, 6.0, -5.0]]);
    let w = words(&c.render_mode(GL_RENDER));
    assert!(near(depth(w[1]), 0.25) && near(depth(w[2]), 0.75), "{w:?}");
}

#[test]
fn the_name_stack_is_written_with_each_hit_when_it_changes() {
    let mut c = context(8, 8);
    select(&mut c, 64);
    c.command(Cmd::PushName(1));
    c.command(Cmd::PushName(2));
    quad(&mut c, 1.0, 1.0, 2.0, 2.0, 0.0);
    // Popping writes the hit under [1, 2].
    c.command(Cmd::PopName);
    quad(&mut c, 1.0, 1.0, 2.0, 2.0, 0.0);
    // Pushing writes the second, under [1]; under [1, 3] nothing is hit.
    c.command(Cmd::PushName(3));
    c.command(Cmd::PopName);
    // An empty stack is a record of no names.
    c.command(Cmd::InitNames);
    primitive(&mut c, GL_POINTS, &[[4.5, 4.5, 0.0]]);
    let leave = c.render_mode(GL_RENDER);
    assert_eq!(leave.value, 3);
    let w = words(&leave);
    assert_eq!(w.len(), 5 + 4 + 3);
    assert_eq!((w[0], &w[3..5]), (2, &[1, 2][..]));
    assert_eq!((w[5], w[8]), (1, 1));
    assert_eq!(w[9], 0);
}

#[test]
fn culled_polygons_are_no_hits() {
    let mut c = context(8, 8);
    c.command(Cmd::Enable(GL_CULL_FACE, true));
    select(&mut c, 64);
    c.command(Cmd::PushName(1));
    // Clockwise: a back face, culled.
    primitive(&mut c, GL_TRIANGLES, &[[1.0, 1.0, 0.0], [1.0, 5.0, 0.0], [5.0, 1.0, 0.0]]);
    c.command(Cmd::LoadName(2));
    primitive(&mut c, GL_TRIANGLES, &[[1.0, 1.0, 0.0], [5.0, 1.0, 0.0], [1.0, 5.0, 0.0]]);
    let w = words(&c.render_mode(GL_RENDER));
    assert_eq!((w.len(), w[3]), (4, 2), "only the front face: {w:?}");
}

#[test]
fn a_valid_raster_position_is_a_hit() {
    let mut c = context(8, 8);
    select(&mut c, 64);
    c.command(Cmd::PushName(1));
    c.command(Cmd::RasterPos([20.0, 4.0, 0.0, 1.0]));
    c.command(Cmd::LoadName(2));
    c.command(Cmd::RasterPos([4.0, 4.0, -5.0, 1.0]));
    let w = words(&c.render_mode(GL_RENDER));
    assert_eq!((w.len(), w[3]), (4, 2));
    assert!(near(depth(w[1]), 0.75));
}

#[test]
fn records_that_do_not_fit_make_render_mode_return_minus_one() {
    let mut c = context(8, 8);
    select(&mut c, 5);
    c.command(Cmd::PushName(1));
    c.command(Cmd::PushName(2));
    quad(&mut c, 1.0, 1.0, 2.0, 2.0, 0.0);
    c.command(Cmd::PopName);
    quad(&mut c, 1.0, 1.0, 2.0, 2.0, 0.0);
    let leave = c.render_mode(GL_RENDER);
    assert_eq!(leave.value, -1);
    // As much as fits: the first record.
    assert_eq!(words(&leave).len(), 5);
    // The next selection starts empty again.
    select(&mut c, 5);
    assert_eq!(c.render_mode(GL_RENDER).value, 0);
}

#[test]
fn the_name_stack_and_render_mode_raise_their_errors() {
    let mut c = context(8, 8);
    // Outside selection the name stack does nothing.
    c.command(Cmd::PushName(1));
    c.command(Cmd::LoadName(2));
    c.command(Cmd::PopName);
    assert_eq!(c.take_error(), GL_NO_ERROR);
    assert!(c.picking.names.is_empty());
    // Selection without a buffer.
    assert_eq!(c.render_mode(GL_SELECT).value, 0);
    assert_eq!(c.take_error(), GL_INVALID_OPERATION);
    assert_eq!(c.picking.mode, GL_RENDER);
    assert_eq!(c.render_mode(0x1234).value, 0);
    assert_eq!(c.take_error(), GL_INVALID_ENUM);
    select(&mut c, 8);
    c.command(Cmd::LoadName(1));
    assert_eq!(c.take_error(), GL_INVALID_OPERATION, "glLoadName on an empty stack");
    c.command(Cmd::PopName);
    assert_eq!(c.take_error(), GL_STACK_UNDERFLOW);
    for i in 0..MAX_NAMES as u32 {
        c.command(Cmd::PushName(i));
    }
    assert_eq!(c.take_error(), GL_NO_ERROR);
    c.command(Cmd::PushName(99));
    assert_eq!(c.take_error(), GL_STACK_OVERFLOW);
    // glSelectBuffer while selecting.
    c.select_buffer(16, 0x2000);
    assert_eq!(c.take_error(), GL_INVALID_OPERATION);
    // Not between glBegin and glEnd.
    c.command(Cmd::Begin(GL_POINTS));
    assert_eq!(c.render_mode(GL_RENDER).value, 0);
    assert_eq!(c.take_error(), GL_INVALID_OPERATION);
    c.command(Cmd::End);
    // Leaving clears the stack.
    c.render_mode(GL_RENDER);
    assert!(c.picking.names.is_empty());
}

#[test]
fn display_lists_keep_the_name_stack_commands() {
    let mut c = context(8, 8);
    c.new_list(1, false);
    c.command(Cmd::PushName(5));
    quad(&mut c, 1.0, 1.0, 2.0, 2.0, 0.0);
    c.command(Cmd::PopName);
    c.end_list();
    select(&mut c, 16);
    c.command(Cmd::CallList(1));
    let w = words(&c.render_mode(GL_RENDER));
    assert_eq!((w.len(), w[0], w[3]), (4, 1, 5));
}

#[test]
fn a_pick_matrix_selects_what_is_under_the_cursor() {
    // gluPickMatrix(2, 2, 2, 2, viewport) before the projection: only
    // the quad around (2, 2) is in the pick region.
    let mut c = Context::new(8, 8);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(super::glu::pick_matrix(2.0, 2.0, 2.0, 2.0, [0.0, 0.0, 8.0, 8.0]).unwrap()));
    c.command(Cmd::MultMatrix(ortho(0.0, 8.0, 0.0, 8.0, -10.0, 10.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    select(&mut c, 16);
    c.command(Cmd::PushName(1));
    quad(&mut c, 1.5, 1.5, 2.5, 2.5, 0.0);
    c.command(Cmd::LoadName(2));
    quad(&mut c, 5.0, 5.0, 7.0, 7.0, 0.0);
    // Just past the region's edge (it is 1..3).
    c.command(Cmd::LoadName(3));
    quad(&mut c, 3.25, 1.0, 4.0, 2.0, 0.0);
    let leave = c.render_mode(GL_RENDER);
    assert_eq!(leave.value, 1);
    assert_eq!(words(&leave)[3], 1);
    // An empty region leaves the matrix alone.
    assert!(super::glu::pick_matrix(2.0, 2.0, 0.0, 2.0, [0.0, 0.0, 8.0, 8.0]).is_none());
}

fn feedback(c: &mut Context, kind: u32, size: i32) {
    c.feedback_buffer(size, kind, 0x3000);
    assert_eq!(c.render_mode(GL_FEEDBACK).value, 0);
}

const POLYGON: f32 = GL_POLYGON_TOKEN as f32;
const LINE: f32 = GL_LINE_TOKEN as f32;
const RESET: f32 = GL_LINE_RESET_TOKEN as f32;
const POINT: f32 = GL_POINT_TOKEN as f32;

#[test]
fn feedback_gives_polygons_in_window_coordinates() {
    let mut c = context(8, 8);
    feedback(&mut c, GL_3D, 64);
    primitive(&mut c, GL_TRIANGLES, &[[1.0, 1.0, 0.0], [5.0, 1.0, -5.0], [1.0, 5.0, 5.0]]);
    let leave = c.render_mode(GL_RENDER);
    assert_eq!(leave.value, 11, "values written");
    assert_eq!(leave.write.as_ref().map(|w| w.0), Some(0x3000));
    assert_values(&values(&leave), &[POLYGON, 3.0, 1.0, 1.0, 0.5, 5.0, 1.0, 0.75, 1.0, 5.0, 0.25]);
    // A quad stays one polygon of four vertices; GL_2D is x and y.
    feedback(&mut c, GL_2D, 64);
    quad(&mut c, 1.0, 2.0, 3.0, 4.0, 0.0);
    assert_values(&values(&c.render_mode(GL_RENDER)), &[POLYGON, 4.0, 1.0, 2.0, 3.0, 2.0, 3.0, 4.0, 1.0, 4.0]);
    assert!(c.color.iter().all(|&p| p == 0), "nothing drawn");
}

#[test]
fn feedback_clips_polygons_to_the_view() {
    let mut c = context(8, 8);
    feedback(&mut c, GL_2D, 64);
    // Its left corner is past x = 0: four vertices once clipped.
    primitive(&mut c, GL_TRIANGLES, &[[-4.0, 2.0, 0.0], [4.0, 2.0, 0.0], [4.0, 6.0, 0.0]]);
    let v = values(&c.render_mode(GL_RENDER));
    assert_eq!(&v[..2], &[POLYGON, 4.0]);
    let xs: Vec<f32> = v[2..].chunks(2).map(|p| p[0]).collect();
    assert!(xs.iter().all(|&x| x >= -1e-4), "{v:?}");
    // Wholly outside: nothing.
    feedback(&mut c, GL_2D, 64);
    primitive(&mut c, GL_TRIANGLES, &[[10.0, 2.0, 0.0], [14.0, 2.0, 0.0], [14.0, 6.0, 0.0]]);
    assert_eq!(c.render_mode(GL_RENDER).value, 0);
}

#[test]
fn feedback_vertices_carry_colour_texture_and_w_as_the_type_asks() {
    let mut c = context(8, 8);
    feedback(&mut c, GL_3D_COLOR_TEXTURE, 64);
    c.command(Cmd::Color([0.25, 0.5, 0.75, 1.0]));
    c.command(Cmd::TexCoord([0.5, 0.25, 0.0, 1.0]));
    primitive(&mut c, GL_POINTS, &[[2.0, 3.0, 0.0]]);
    let v = values(&c.render_mode(GL_RENDER));
    assert_values(&v, &[POINT, 2.0, 3.0, 0.5, 0.25, 0.5, 0.75, 1.0, 0.5, 0.25, 0.0, 1.0]);
    // GL_3D_COLOR: no texture coordinates.
    feedback(&mut c, GL_3D_COLOR, 64);
    primitive(&mut c, GL_POINTS, &[[2.0, 3.0, 0.0]]);
    assert_eq!(c.render_mode(GL_RENDER).value, 1 + 7);
    // GL_4D_COLOR_TEXTURE: w is the clip w (2 for eye z -2 under a
    // frustum).
    let mut c = Context::new(8, 8);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(frustum(-1.0, 1.0, -1.0, 1.0, 1.0, 10.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    feedback(&mut c, GL_4D_COLOR_TEXTURE, 64);
    primitive(&mut c, GL_POINTS, &[[0.0, 0.0, -2.0]]);
    let v = values(&c.render_mode(GL_RENDER));
    assert_eq!(v.len(), 1 + 12);
    assert_values(&v[1..3], &[4.0, 4.0]);
    assert_values(&v[4..5], &[2.0]);
}

#[test]
fn lines_say_where_the_stipple_starts_again() {
    let mut c = context(8, 8);
    feedback(&mut c, GL_2D, 64);
    primitive(&mut c, GL_LINE_STRIP, &[[1.0, 1.0, 0.0], [2.0, 1.0, 0.0], [2.0, 2.0, 0.0]]);
    let v = values(&c.render_mode(GL_RENDER));
    assert_values(&v, &[RESET, 1.0, 1.0, 2.0, 1.0, LINE, 2.0, 1.0, 2.0, 2.0]);
    // Each of GL_LINES' segments restarts it; a loop closes.
    feedback(&mut c, GL_2D, 64);
    primitive(&mut c, GL_LINES, &[[1.0, 1.0, 0.0], [2.0, 1.0, 0.0], [3.0, 1.0, 0.0], [4.0, 1.0, 0.0]]);
    let v = values(&c.render_mode(GL_RENDER));
    assert_eq!((v[0], v[5]), (RESET, RESET));
    feedback(&mut c, GL_2D, 64);
    primitive(&mut c, GL_LINE_LOOP, &[[1.0, 1.0, 0.0], [2.0, 1.0, 0.0], [2.0, 2.0, 0.0]]);
    let v = values(&c.render_mode(GL_RENDER));
    assert_eq!((v[0], v[5], v[10], v.len()), (RESET, LINE, LINE, 15));
    assert_values(&v[11..15], &[2.0, 2.0, 1.0, 1.0]);
    // A polygon drawn as lines: its edges, no diagonal.
    feedback(&mut c, GL_2D, 64);
    c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_LINE));
    quad(&mut c, 1.0, 1.0, 3.0, 3.0, 0.0);
    let v = values(&c.render_mode(GL_RENDER));
    assert_eq!(v.len(), 4 * 5);
    assert_eq!((v[0], v[5], v[10], v[15]), (RESET, LINE, LINE, LINE));
}

#[test]
fn points_outside_the_view_are_left_out() {
    let mut c = context(8, 8);
    feedback(&mut c, GL_2D, 64);
    primitive(&mut c, GL_POINTS, &[[1.0, 1.0, 0.0], [9.0, 1.0, 0.0], [1.0, 1.0, 20.0]]);
    assert_values(&values(&c.render_mode(GL_RENDER)), &[POINT, 1.0, 1.0]);
}

#[test]
fn pixel_rectangles_and_pass_through_give_their_tokens() {
    let mut c = context(8, 8);
    feedback(&mut c, GL_3D, 64);
    c.command(Cmd::PassThrough(42.0));
    c.command(Cmd::WindowPos([2.0, 3.0, 0.5]));
    let bitmap = super::pixels::Bitmap { width: 1, height: 1, origin: (0.0, 0.0), advance: (1.0, 0.0), bits: vec![0x80] };
    c.command(Cmd::Bitmap(bitmap));
    c.command(Cmd::DrawPixels(1, 1, vec![0xFFFF_FFFF]));
    c.command(Cmd::CopyPixels(0, 0, 1, 1, 0x1800));
    let v = values(&c.render_mode(GL_RENDER));
    assert_values(
        &v,
        &[
            GL_PASS_THROUGH_TOKEN as f32,
            42.0,
            GL_BITMAP_TOKEN as f32,
            2.0,
            3.0,
            0.5,
            // The bitmap moved the raster position on.
            GL_DRAW_PIXEL_TOKEN as f32,
            3.0,
            3.0,
            0.5,
            GL_COPY_PIXEL_TOKEN as f32,
            3.0,
            3.0,
            0.5,
        ],
    );
    assert!(c.color.iter().all(|&p| p == 0), "nothing drawn");
    // glPassThrough outside feedback: nothing.
    c.command(Cmd::PassThrough(1.0));
    assert!(c.picking.feedback.is_empty());
}

#[test]
fn feedback_that_does_not_fit_returns_minus_one() {
    let mut c = context(8, 8);
    feedback(&mut c, GL_2D, 4);
    primitive(&mut c, GL_TRIANGLES, &[[1.0, 1.0, 0.0], [5.0, 1.0, 0.0], [1.0, 5.0, 0.0]]);
    let leave = c.render_mode(GL_RENDER);
    assert_eq!(leave.value, -1);
    assert_eq!(values(&leave).len(), 4);
    // Feedback culls as drawing does, and draws nothing.
    c.command(Cmd::Enable(GL_CULL_FACE, true));
    c.command(Cmd::CullFace(GL_FRONT));
    feedback(&mut c, GL_2D, 64);
    c.command(Cmd::Color(RED));
    quad(&mut c, 1.0, 1.0, 3.0, 3.0, 0.0);
    assert_eq!(c.render_mode(GL_RENDER).value, 0);
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    // The buffer's errors.
    c.feedback_buffer(16, 0x1234, 0x3000);
    assert_eq!(c.take_error(), GL_INVALID_ENUM);
    c.feedback_buffer(-1, GL_2D, 0x3000);
    assert_eq!(c.take_error(), GL_INVALID_VALUE);
}

#[test]
fn clears_and_draws_wait_until_render_mode_is_back() {
    let mut c = context(4, 4);
    feedback(&mut c, GL_2D, 64);
    c.command(Cmd::ClearColor(RED));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, 0.0);
    assert!(c.color.iter().all(|&p| p == 0));
    c.render_mode(GL_RENDER);
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    assert!(c.color.iter().all(|&p| p == 0xFFFF_0000));
}
