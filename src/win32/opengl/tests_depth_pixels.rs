//! glDrawPixels and glCopyPixels of depth and stencil (#327): OpenGL 2.1
//! sections 3.6.4, 3.6.5 and 4.3.3 and GL 3.0 section 4.3.1. Depth alone
//! makes fragments of the raster colour that go through the per-fragment
//! operations; depth with stencil (EXT_packed_depth_stencil) and stencil
//! alone are written where they fall, through the scissor and the write
//! masks only. Values computed by hand.

use super::context::*;
use super::packing::*;
use super::pixels::{GL_DEPTH_BIAS, GL_DEPTH_SCALE, GL_INDEX_OFFSET};
use super::tests_packing::{Gl, GL_TEXTURE_2D, OUT, PIXELS};
use crate::win32::GuestMemory;

const LESS: u32 = 0x0201;
const EQUAL: u32 = 0x0202;
const GREATER: u32 = 0x0204;
const ALWAYS: u32 = 0x0207;
const BOTH_FACES: u32 = 0x0408;
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GL_COPY_DEPTH: u32 = 0x1801;
const GL_COPY_STENCIL: u32 = 0x1802;

/// Where window pixel (x, y) from the bottom is in a 4 x 4 context's
/// buffers.
fn at(x: u32, y: u32) -> usize {
    ((3 - y) * 4 + x) as usize
}

/// A 4 x 4 context drawing in red at window (x, y), its buffers black,
/// depth 1 and stencil 0.
fn context_at(x: f32, y: f32) -> Context {
    let mut c = Context::new(4, 4);
    c.ensure_stencil();
    c.command(Cmd::Color(RED));
    c.command(Cmd::WindowPos([x, y, 0.0]));
    c
}

fn depth_test(c: &mut Context, func: u32) {
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    c.command(Cmd::DepthFunc(func));
}

#[test]
fn depth_fragments_take_the_raster_colour_through_the_depth_test() {
    let mut c = context_at(0.0, 0.0);
    depth_test(&mut c, LESS);
    c.depth[at(1, 0)] = 0.25;
    c.command(Cmd::DrawDepth(2, 1, vec![0.5, 0.5], None));
    // (0, 0): 0.5 < 1 passes, red with depth 0.5; (1, 0): 0.5 < 0.25
    // fails, nothing.
    assert_eq!((c.color[at(0, 0)], c.depth[at(0, 0)]), (0xFFFF_0000, 0.5));
    assert_eq!((c.color[at(1, 0)], c.depth[at(1, 0)]), (0, 0.25));
    // Not grey: the old path drew depth 0.5 as colour 0x80.
    assert_ne!(c.color[at(0, 0)], 0xFF80_8080);
}

#[test]
fn without_the_depth_test_or_with_the_depth_mask_off_the_depth_stays() {
    // Section 4.1.6: with the test off the depth buffer is not written.
    let mut c = context_at(0.0, 0.0);
    c.command(Cmd::DrawDepth(1, 1, vec![0.5], None));
    assert_eq!((c.color[at(0, 0)], c.depth[at(0, 0)]), (0xFFFF_0000, 1.0));
    // With it on, glDepthMask(GL_FALSE): tested, not written.
    let mut c = context_at(0.0, 0.0);
    depth_test(&mut c, ALWAYS);
    c.command(Cmd::DepthMask(false));
    c.command(Cmd::DrawDepth(1, 1, vec![0.5], None));
    assert_eq!((c.color[at(0, 0)], c.depth[at(0, 0)]), (0xFFFF_0000, 1.0));
}

#[test]
fn depth_scale_and_bias_apply_then_the_depth_is_clamped() {
    let mut c = context_at(0.0, 0.0);
    depth_test(&mut c, ALWAYS);
    c.command(Cmd::PixelTransfer(GL_DEPTH_SCALE, 0.5));
    c.command(Cmd::PixelTransfer(GL_DEPTH_BIAS, 0.25));
    // 0.5 x 0.5 + 0.25 = 0.5; 1 x 0.5 + 0.25 = 0.75; -1 x 0.5 + 0.25 =
    // -0.25, clamped to 0; 4 x 0.5 + 0.25 = 2.25, clamped to 1.
    c.command(Cmd::DrawDepth(4, 1, vec![0.5, 1.0, -1.0, 4.0], None));
    let got: Vec<f32> = (0..4).map(|x| c.depth[at(x, 0)]).collect();
    assert_eq!(got, [0.5, 0.75, 0.0, 1.0]);
}

#[test]
fn depth_fragments_meet_the_alpha_and_stencil_tests_and_the_scissor() {
    // The alpha test sees the raster colour's alpha: 0.25 > 0.5 fails.
    let mut c = Context::new(4, 4);
    c.command(Cmd::Color([1.0, 0.0, 0.0, 0.25]));
    c.command(Cmd::WindowPos([0.0, 0.0, 0.0]));
    depth_test(&mut c, ALWAYS);
    c.command(Cmd::Enable(GL_ALPHA_TEST, true));
    c.command(Cmd::AlphaFunc(GREATER, 0.5));
    c.command(Cmd::DrawDepth(1, 1, vec![0.5], None));
    assert_eq!((c.color[at(0, 0)], c.depth[at(0, 0)]), (0, 1.0));
    // The stencil test: only where the stencil is 1.
    let mut c = context_at(0.0, 0.0);
    depth_test(&mut c, ALWAYS);
    c.stencil[at(1, 0)] = 1;
    c.command(Cmd::Enable(super::fixed::GL_STENCIL_TEST, true));
    c.command(Cmd::StencilFunc(BOTH_FACES, EQUAL, 1, 0xFF));
    c.command(Cmd::DrawDepth(2, 1, vec![0.5, 0.5], None));
    assert_eq!([c.depth[at(0, 0)], c.depth[at(1, 0)]], [1.0, 0.5]);
    // The scissor: only x >= 1.
    let mut c = context_at(0.0, 0.0);
    depth_test(&mut c, ALWAYS);
    c.command(Cmd::Enable(GL_SCISSOR_TEST, true));
    c.command(Cmd::Scissor([1, 0, 3, 4]));
    c.command(Cmd::DrawDepth(2, 1, vec![0.5, 0.5], None));
    assert_eq!([c.depth[at(0, 0)], c.depth[at(1, 0)]], [1.0, 0.5]);
    assert_eq!([c.color[at(0, 0)], c.color[at(1, 0)]], [0, 0xFFFF_0000]);
}

#[test]
fn depth_with_stencil_is_written_with_no_fragments_whatever_the_tests() {
    // No depth test, a stencil test that would fail everything: both are
    // bypassed (GL 3.0 section 4.3.1), and the colour stays.
    let mut c = context_at(1.0, 2.0);
    c.command(Cmd::Enable(super::fixed::GL_STENCIL_TEST, true));
    c.command(Cmd::StencilFunc(BOTH_FACES, 0x0200, 0, 0xFF)); // GL_NEVER
    c.command(Cmd::DrawDepth(2, 1, vec![0.25, 0.75], Some(vec![3, 0x1FF])));
    assert_eq!([c.depth[at(1, 2)], c.depth[at(2, 2)]], [0.25, 0.75]);
    // 0x1FF keeps its low 8 bits.
    assert_eq!([c.stencil[at(1, 2)], c.stencil[at(2, 2)]], [3, 0xFF]);
    assert_eq!([c.color[at(1, 2)], c.color[at(2, 2)]], [0, 0]);
}

#[test]
fn depth_with_stencil_follows_the_write_masks_the_scissor_and_the_index_offset() {
    let mut c = context_at(0.0, 0.0);
    c.stencil[at(0, 0)] = 0xF0;
    c.command(Cmd::StencilMask(BOTH_FACES, 0x0F));
    c.command(Cmd::DepthMask(false));
    c.command(Cmd::PixelTransfer(GL_INDEX_OFFSET, 1.0));
    c.command(Cmd::DrawDepth(1, 1, vec![0.25], Some(vec![3])));
    // 3 + 1 = 4 through mask 0x0F over 0xF0: 0xF4; the depth stays.
    assert_eq!((c.stencil[at(0, 0)], c.depth[at(0, 0)]), (0xF4, 1.0));
    // The scissor holds: x >= 1 only.
    let mut c = context_at(0.0, 0.0);
    c.command(Cmd::Enable(GL_SCISSOR_TEST, true));
    c.command(Cmd::Scissor([1, 0, 3, 4]));
    c.command(Cmd::DrawDepth(2, 1, vec![0.25, 0.5], Some(vec![7, 8])));
    assert_eq!([c.depth[at(0, 0)], c.depth[at(1, 0)]], [1.0, 0.5]);
    assert_eq!([c.stencil[at(0, 0)], c.stencil[at(1, 0)]], [0, 8]);
}

#[test]
fn stencil_and_depth_stencil_need_a_stencil_buffer() {
    let mut c = context_at(0.0, 0.0);
    c.has_stencil = false;
    c.command(Cmd::DrawDepth(1, 1, vec![0.25], Some(vec![3])));
    assert_eq!(c.take_error(), GL_INVALID_OPERATION);
    assert_eq!(c.depth[at(0, 0)], 1.0);
    c.command(Cmd::DrawIndices(true, 1, 1, vec![3]));
    assert_eq!(c.take_error(), GL_INVALID_OPERATION);
    c.command(Cmd::CopyPixels(0, 0, 1, 1, GL_COPY_STENCIL));
    assert_eq!(c.take_error(), GL_INVALID_OPERATION);
    c.command(Cmd::CopyPixels(0, 0, 1, 1, GL_DEPTH_STENCIL));
    assert_eq!(c.take_error(), GL_INVALID_OPERATION);
    // Depth alone needs none.
    c.command(Cmd::DrawDepth(1, 1, vec![0.25], None));
    assert_eq!(c.take_error(), 0);
    // Not a type glCopyPixels knows.
    c.command(Cmd::CopyPixels(0, 0, 1, 1, GL_RGBA));
    assert_eq!(c.take_error(), GL_INVALID_ENUM);
}

#[test]
fn copy_pixels_of_depth_makes_fragments_of_the_copied_depths() {
    let mut c = context_at(2.0, 0.0);
    depth_test(&mut c, ALWAYS);
    c.depth[at(0, 0)] = 0.25;
    c.depth[at(1, 0)] = 0.5;
    c.command(Cmd::PixelTransfer(GL_DEPTH_SCALE, 2.0));
    c.command(Cmd::CopyPixels(0, 0, 2, 1, GL_COPY_DEPTH));
    // 0.25 x 2 and 0.5 x 2, in the raster colour.
    assert_eq!([c.depth[at(2, 0)], c.depth[at(3, 0)]], [0.5, 1.0]);
    assert_eq!([c.color[at(2, 0)], c.color[at(3, 0)]], [0xFFFF_0000; 2]);
    // A depth test that fails: neither changes.
    let mut c = context_at(1.0, 0.0);
    depth_test(&mut c, LESS);
    c.depth[at(0, 0)] = 0.75;
    c.depth[at(1, 0)] = 0.5;
    c.command(Cmd::CopyPixels(0, 0, 1, 1, GL_COPY_DEPTH));
    assert_eq!((c.color[at(1, 0)], c.depth[at(1, 0)]), (0, 0.5));
}

#[test]
fn copy_pixels_of_depth_and_stencil_copies_both_zoomed() {
    let mut c = context_at(1.0, 1.0);
    c.depth[at(0, 0)] = 0.25;
    c.stencil[at(0, 0)] = 6;
    c.command(Cmd::PixelZoom(2.0, 1.0));
    c.command(Cmd::CopyPixels(0, 0, 1, 1, GL_DEPTH_STENCIL));
    // One pixel twice as wide: (1, 1) and (2, 1); with no depth test.
    assert_eq!([c.depth[at(1, 1)], c.depth[at(2, 1)], c.depth[at(3, 1)]], [0.25, 0.25, 1.0]);
    assert_eq!([c.stencil[at(1, 1)], c.stencil[at(2, 1)], c.stencil[at(3, 1)]], [6, 6, 0]);
    // Stencil alone leaves the depth.
    c.command(Cmd::PixelZoom(1.0, 1.0));
    c.command(Cmd::WindowPos([3.0, 3.0, 0.0]));
    c.command(Cmd::CopyPixels(0, 0, 1, 1, GL_COPY_STENCIL));
    assert_eq!((c.stencil[at(3, 3)], c.depth[at(3, 3)]), (6, 1.0));
}

// Through opengl32's entry points.

fn floats(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

fn f(v: f32) -> u64 {
    u64::from(v.to_bits())
}

impl Gl {
    /// glWindowPos2i(x, y), the depth test on with GL_ALWAYS.
    fn depth_always(&mut self, x: u32, y: u32) {
        self.call("glWindowPos2i", &[u64::from(x), u64::from(y)]);
        self.call("glEnable", &[u64::from(GL_DEPTH_TEST)]);
        self.call("glDepthFunc", &[u64::from(ALWAYS)]);
    }

    /// glDrawPixels of `bytes` at PIXELS: its error.
    fn draw(&mut self, w: i32, h: i32, format: u32, kind: u32, bytes: &[u8]) -> u32 {
        self.memory.write_bytes(PIXELS, bytes).unwrap();
        self.call("glDrawPixels", &[w as u32 as u64, h as u32 as u64, u64::from(format), u64::from(kind), u64::from(PIXELS)]);
        self.error()
    }
}

#[test]
fn gl_draw_pixels_of_float_depth_reads_back_through_gl_read_pixels() {
    let mut gl = Gl::new();
    gl.store(GL_UNPACK_ALIGNMENT, 1);
    gl.depth_always(0, 0);
    assert_eq!(gl.draw(2, 1, GL_DEPTH_COMPONENT, GL_FLOAT, &floats(&[0.25, 0.75])), 0);
    assert_eq!(gl.read(2, 1, GL_DEPTH_COMPONENT, GL_FLOAT, 8), floats(&[0.25, 0.75]));
    // 16 bits: 0.25 x 65535 = 16383.75, 16384; 0.75: 49151.25, 49151.
    assert_eq!(gl.read(2, 1, GL_DEPTH_COMPONENT, GL_UNSIGNED_SHORT, 4), [0x00, 0x40, 0xFF, 0xBF]);
    // The colour is the raster colour (white by default), not grey.
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_UNSIGNED_BYTE, 4), [255; 4]);
}

#[test]
fn gl_draw_pixels_of_unsigned_short_depth_divides_by_65535() {
    let mut gl = Gl::new();
    gl.depth_always(0, 0);
    // 0x8000 / 65535 = 0.500008, read back as 0x8000.
    assert_eq!(gl.draw(2, 1, GL_DEPTH_COMPONENT, GL_UNSIGNED_SHORT, &[0x00, 0x80, 0xFF, 0xFF]), 0);
    assert_eq!(gl.read(2, 1, GL_DEPTH_COMPONENT, GL_UNSIGNED_SHORT, 4), [0x00, 0x80, 0xFF, 0xFF]);
}

#[test]
fn gl_draw_pixels_of_depth_stencil_writes_both_words() {
    let mut gl = Gl::new();
    gl.call("glWindowPos2i", &[0, 0]);
    // 24_8: depth 0x800000 / 0xFFFFFF, stencil 5; and depth 0xFFFFFF, 0xA0.
    let words: Vec<u8> = [0x8000_0005u32, 0xFFFF_FFA0].iter().flat_map(|w| w.to_le_bytes()).collect();
    assert_eq!(gl.draw(2, 1, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, &words), 0);
    assert_eq!(gl.read(2, 1, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, 8), words);
    assert_eq!(gl.read(2, 1, GL_STENCIL_INDEX, GL_UNSIGNED_BYTE, 2), [5, 0xA0]);
    // The colour buffer is not drawn (black from the start).
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_UNSIGNED_BYTE, 4), [0, 0, 0, 0]);
    // The float and a word with the stencil in its low byte.
    let mut pair = floats(&[0.375]);
    pair.extend_from_slice(&[7, 0, 0, 0]);
    assert_eq!(gl.draw(1, 1, GL_DEPTH_STENCIL, GL_FLOAT_32_UNSIGNED_INT_24_8_REV, &pair), 0);
    assert_eq!(gl.read(1, 1, GL_DEPTH_STENCIL, GL_FLOAT_32_UNSIGNED_INT_24_8_REV, 8), pair);
}

#[test]
fn gl_draw_pixels_checks_its_sizes_formats_and_types() {
    let mut gl = Gl::new();
    gl.call("glWindowPos2i", &[0, 0]);
    assert_eq!(gl.draw(-1, 1, GL_DEPTH_COMPONENT, GL_FLOAT, &[0; 4]), GL_INVALID_VALUE);
    assert_eq!(gl.draw(1, 1, GL_DEPTH_STENCIL, GL_FLOAT, &[0; 4]), GL_INVALID_ENUM);
    assert_eq!(gl.draw(1, 1, GL_DEPTH_COMPONENT, GL_UNSIGNED_INT_24_8, &[0; 4]), GL_INVALID_OPERATION);
    assert_eq!(gl.draw(1, 1, 0x1234, GL_FLOAT, &[0; 4]), GL_INVALID_ENUM);
    gl.call("glCopyPixels", &[0, 0, u64::from(u32::MAX), 1, 0x1801]);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
}

#[test]
fn depth_scale_and_bias_read_back_and_apply_to_gl_read_pixels() {
    let mut gl = Gl::new();
    gl.call("glPixelTransferf", &[u64::from(GL_DEPTH_SCALE), f(0.5)]);
    gl.call("glPixelTransferf", &[u64::from(GL_DEPTH_BIAS), f(0.125)]);
    gl.call("glGetFloatv", &[u64::from(GL_DEPTH_SCALE), u64::from(OUT)]);
    assert_eq!(f32::from_bits(gl.memory.read_u32(OUT).unwrap()), 0.5);
    gl.call("glGetFloatv", &[u64::from(GL_DEPTH_BIAS), u64::from(OUT)]);
    assert_eq!(f32::from_bits(gl.memory.read_u32(OUT).unwrap()), 0.125);
    // The depth buffer's 1 reads as 1 x 0.5 + 0.125.
    assert_eq!(gl.read(1, 1, GL_DEPTH_COMPONENT, GL_FLOAT, 4), floats(&[0.625]));
    // glPopAttrib(GL_PIXEL_MODE_BIT) restores them.
    gl.call("glPixelTransferf", &[u64::from(GL_DEPTH_SCALE), f(1.0)]);
    gl.call("glPixelTransferf", &[u64::from(GL_DEPTH_BIAS), f(0.0)]);
    gl.call("glPushAttrib", &[0x20]);
    gl.call("glPixelTransferf", &[u64::from(GL_DEPTH_BIAS), f(-0.5)]);
    gl.call("glPopAttrib", &[]);
    assert_eq!(gl.read(1, 1, GL_DEPTH_COMPONENT, GL_FLOAT, 4), floats(&[1.0]));
}

#[test]
fn gl_copy_tex_image_into_a_depth_texture_copies_depth_and_stencil() {
    const GL_DEPTH_COMPONENT24: u32 = 0x81A6;
    const GL_DEPTH24_STENCIL8: u32 = 0x88F0;
    let mut gl = Gl::new();
    gl.depth_always(0, 0);
    gl.store(GL_UNPACK_ALIGNMENT, 1);
    let words: Vec<u8> = [0x4000_0002u32, 0xC000_0009].iter().flat_map(|w| w.to_le_bytes()).collect();
    assert_eq!(gl.draw(2, 1, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, &words), 0);
    // A shadow map's copy: the depth, not the (black) colour.
    gl.call("glCopyTexImage2D", &[GL_TEXTURE_2D, 0, GL_DEPTH_COMPONENT24, 0, 0, 2, 1, 0].map(u64::from));
    assert_eq!(gl.error(), 0);
    gl.store(GL_PACK_ALIGNMENT, 1);
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_DEPTH_COMPONENT, GL_UNSIGNED_SHORT, 4), [0x00, 0x40, 0xFF, 0xBF], "0x400000 and 0xC00000 of 2^24 - 1, in 16 bits");
    // Depth and stencil, then a part of it again.
    gl.call("glCopyTexImage2D", &[GL_TEXTURE_2D, 0, GL_DEPTH24_STENCIL8, 0, 0, 2, 1, 0].map(u64::from));
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, 8), words);
    gl.call("glCopyTexSubImage2D", &[GL_TEXTURE_2D, 0, 1, 0, 0, 0, 1, 1].map(u64::from));
    assert_eq!(gl.error(), 0);
    let both: Vec<u8> = [0x4000_0002u32, 0x4000_0002].iter().flat_map(|w| w.to_le_bytes()).collect();
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, 8), both);
}

#[test]
fn ext_packed_depth_stencil_is_advertised() {
    assert!(super::modern::EXTENSIONS.contains(&"GL_EXT_packed_depth_stencil"));
}
