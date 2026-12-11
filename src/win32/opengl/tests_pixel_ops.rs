//! Colour pixel rectangles and bitmaps as fragments (#342: OpenGL 2.1
//! sections 3.6.4, 3.7 and 4.3.3: the raster position's depth, through
//! the depth, alpha and stencil tests, blending and the colour mask), and
//! depth and stencil read from the read framebuffer (#343). Values
//! computed by hand.

use super::context::*;
use super::objects::Attachment;
use super::pixels::Bitmap;

const LESS: u32 = 0x0201;
const EQUAL: u32 = 0x0202;
const GREATER: u32 = 0x0204;
const BOTH_FACES: u32 = 0x0408;
const GL_BLEND: u32 = 0x0BE2;
const SRC_ALPHA: u32 = 0x0302;
const ONE_MINUS_SRC_ALPHA: u32 = 0x0303;
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: u32 = 0xFF00_FF00;
const GL_COPY_DEPTH: u32 = 0x1801;
const GL_COPY_STENCIL: u32 = 0x1802;
const GL_DEPTH_STENCIL: u32 = 0x84F9;
const DEPTH24_STENCIL8: u32 = 0x88F0;
const RGBA8: u32 = 0x8058;

/// Where window pixel (x, y) from the bottom is in a 4 x 4 context's
/// buffers.
fn at(x: u32, y: u32) -> usize {
    ((3 - y) * 4 + x) as usize
}

/// A 4 x 4 context with the raster position at window (x, y, z) in red.
fn context_at(x: f32, y: f32, z: f32) -> Context {
    let mut c = Context::new(4, 4);
    c.ensure_stencil();
    c.command(Cmd::Color(RED));
    c.command(Cmd::WindowPos([x, y, z]));
    c
}

fn one_bit() -> Bitmap {
    Bitmap { width: 1, height: 1, origin: (0.0, 0.0), advance: (1.0, 0.0), bits: vec![0x80] }
}

// #342

#[test]
fn draw_pixels_of_colour_is_depth_tested_at_the_raster_depth() {
    let mut c = context_at(0.0, 0.0, 0.5);
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    c.command(Cmd::DepthFunc(LESS));
    c.depth[at(1, 0)] = 0.25;
    c.command(Cmd::DrawPixels(2, 1, vec![GREEN, GREEN]));
    // (0, 0): 0.5 < 1, drawn and the depth written; (1, 0): 0.5 < 0.25 fails.
    assert_eq!((c.color[at(0, 0)], c.depth[at(0, 0)]), (GREEN, 0.5));
    assert_eq!((c.color[at(1, 0)], c.depth[at(1, 0)]), (0, 0.25));
}

#[test]
fn draw_pixels_of_colour_blends_and_follows_the_colour_mask() {
    let mut c = context_at(0.0, 0.0, 0.0);
    c.command(Cmd::ClearColor([0.0, 0.0, 1.0, 1.0]));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.command(Cmd::Enable(GL_BLEND, true));
    c.command(Cmd::BlendFunc(SRC_ALPHA, ONE_MINUS_SRC_ALPHA, SRC_ALPHA, ONE_MINUS_SRC_ALPHA));
    // Red at alpha 128/255 = 0.502 over blue: R 0.502 (128), B 0.498
    // (127), A 0.502 x 0.502 + 1 x 0.498 = 0.750 (191).
    c.command(Cmd::DrawPixels(1, 1, vec![0x80FF_0000]));
    assert_eq!(c.color[at(0, 0)], 0xBF80_007F);
    // The colour mask: green only.
    c.command(Cmd::Enable(GL_BLEND, false));
    c.command(Cmd::ColorMask([false, true, false, false]));
    c.command(Cmd::DrawPixels(1, 1, vec![0xFFFF_FFFF]));
    assert_eq!(c.color[at(0, 0)], 0xBF80_FF7F);
}

#[test]
fn copy_pixels_of_colour_meets_the_stencil_test() {
    let mut c = context_at(2.0, 0.0, 0.0);
    c.color[at(0, 0)] = GREEN;
    c.color[at(1, 0)] = GREEN;
    c.stencil[at(3, 0)] = 1;
    c.command(Cmd::Enable(super::fixed::GL_STENCIL_TEST, true));
    c.command(Cmd::StencilFunc(BOTH_FACES, EQUAL, 1, 0xFF));
    c.command(Cmd::CopyPixels(0, 0, 2, 1, 0x1800));
    // Only (3, 0) has stencil 1.
    assert_eq!([c.color[at(2, 0)], c.color[at(3, 0)]], [0, GREEN]);
}

#[test]
fn bitmaps_meet_the_alpha_and_depth_tests() {
    // Raster alpha 0.25, alpha test GREATER 0.5: nothing.
    let mut c = Context::new(4, 4);
    c.command(Cmd::Color([1.0, 0.0, 0.0, 0.25]));
    c.command(Cmd::WindowPos([0.0, 0.0, 0.0]));
    c.command(Cmd::Enable(GL_ALPHA_TEST, true));
    c.command(Cmd::AlphaFunc(GREATER, 0.5));
    c.command(Cmd::Bitmap(one_bit()));
    assert_eq!(c.color[at(0, 0)], 0);
    // The raster position still moved by the advance.
    assert_eq!(c.raster_pos.map(|p| p.0[0]), Some(1.0));
    // Raster depth 0.5 behind a stored 0.25: hidden; at 1.0: drawn.
    let mut c = context_at(0.0, 0.0, 0.5);
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    c.command(Cmd::DepthFunc(LESS));
    c.depth[at(0, 0)] = 0.25;
    c.command(Cmd::Bitmap(one_bit()));
    assert_eq!((c.color[at(0, 0)], c.color[at(1, 0)]), (0, 0));
    c.command(Cmd::Bitmap(one_bit()));
    assert_eq!((c.color[at(1, 0)], c.depth[at(1, 0)]), (0xFFFF_0000, 0.5));
}

#[test]
fn a_pixel_rectangle_starts_at_the_pixel_whose_centre_it_covers() {
    // From x = 0.7 the first pixel's span [0.7, 1.7) holds the centre
    // 1.5: window pixel 1, not 0.
    let mut c = context_at(0.7, 0.0, 0.0);
    c.command(Cmd::DrawPixels(1, 1, vec![GREEN]));
    assert_eq!([c.color[at(0, 0)], c.color[at(1, 0)]], [0, GREEN]);
}

// #343

/// Framebuffer object 1 with a colour (1) and a depth-and-stencil (2)
/// renderbuffer of 4 x 4, bound for drawing; the window's buffers kept.
fn object_bound(c: &mut Context) {
    c.renderbuffer = 1;
    c.renderbuffer_storage(RGBA8, 4, 4);
    c.attach(1, 0x8CE0, Attachment::Renderbuffer(1));
    c.renderbuffer = 2;
    c.renderbuffer_storage(DEPTH24_STENCIL8, 4, 4);
    c.attach(1, 0x821A, Attachment::Renderbuffer(2));
    c.bind_draw_framebuffer(1);
}

#[test]
fn depth_and_stencil_come_from_the_read_framebuffer() {
    let mut c = context_at(0.0, 0.0, 0.0);
    // The window: depth 0.25 and stencil 7 at (0, 0).
    c.depth[at(0, 0)] = 0.25;
    c.stencil[at(0, 0)] = 7;
    object_bound(&mut c);
    c.read_framebuffer = 0;
    assert_eq!(c.read_depth_stencil(0, 0), Some((0.25, 7)));
    // glCopyPixels of depth and stencil, window to the object at (1, 0).
    c.command(Cmd::WindowPos([1.0, 0.0, 0.0]));
    c.command(Cmd::CopyPixels(0, 0, 1, 1, GL_DEPTH_STENCIL));
    assert_eq!((c.depth[at(1, 0)], c.stencil[at(1, 0)]), (0.25, 7));
    // Stencil alone at (2, 0), depth fragments at (3, 0) (test on, ALWAYS).
    c.command(Cmd::WindowPos([2.0, 0.0, 0.0]));
    c.command(Cmd::CopyPixels(0, 0, 1, 1, GL_COPY_STENCIL));
    assert_eq!((c.depth[at(2, 0)], c.stencil[at(2, 0)]), (1.0, 7));
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    c.command(Cmd::DepthFunc(0x0207));
    c.command(Cmd::WindowPos([3.0, 0.0, 0.0]));
    c.command(Cmd::CopyPixels(0, 0, 1, 1, GL_COPY_DEPTH));
    assert_eq!(c.depth[at(3, 0)], 0.25);
    // Reading the object itself: its own values.
    c.read_framebuffer = 1;
    assert_eq!(c.read_depth_stencil(1, 0), Some((0.25, 7)));
    assert_eq!(c.read_depth_stencil(0, 0), Some((1.0, 0)));
    assert_eq!(c.read_depth_stencil(4, 0), None);
}

#[test]
fn a_framebuffer_object_read_while_the_window_is_drawn() {
    let mut c = context_at(0.0, 0.0, 0.0);
    object_bound(&mut c);
    // The object: depth 0.5 and stencil 3 at (2, 1), then the window
    // drawn into again (the object's buffers stored in its renderbuffer).
    c.depth[at(2, 1)] = 0.5;
    c.stencil[at(2, 1)] = 3;
    c.bind_draw_framebuffer(0);
    c.read_framebuffer = 1;
    assert_eq!(c.read_depth_stencil(2, 1), Some((0.5, 3)));
    c.command(Cmd::WindowPos([0.0, 0.0, 0.0]));
    c.command(Cmd::CopyPixels(2, 1, 1, 1, GL_DEPTH_STENCIL));
    assert_eq!((c.depth[at(0, 0)], c.stencil[at(0, 0)]), (0.5, 3));
    // glCopyTexImage2D into a depth-and-stencil texture reads it too.
    c.command(Cmd::BindTexture(5));
    c.textures.entry(5).or_default();
    c.copy_to_target(0x0DE1, 0, Some(DEPTH24_STENCIL8), None, 2, 1, 1, 1, 0);
    let t = &c.textures[&5];
    assert_eq!((t.level_floats(0).map(|f| f[0][0]), t.stencil_of(0)), (Some(0.5), Some(&[3u8][..])));
}
