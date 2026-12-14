//! Multisampling (#199): framebuffers of 2 or 4 samples a pixel, each
//! sample covered at its standard position and depth-tested on its
//! own, glSampleMaski, GL_SAMPLE_COVERAGE and alpha to coverage, and
//! resolves that average the samples.

use super::context::*;
use super::objects::{Attachment, ProgramObject, ShaderObject, GL_FRAGMENT_SHADER, GL_VERTEX_SHADER};
use super::textures::{multisample_upload, GL_TEXTURE_2D_MULTISAMPLE};

const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const RGBA8: u32 = 0x8058;
const DEPTH24: u32 = 0x81A6;

fn context(w: u32, h: u32) -> Context {
    let mut c = Context::new(w, h);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(ortho(0.0, w as f64, 0.0, h as f64, -1.0, 1.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c
}

/// Framebuffer object 1 with a colour renderbuffer (1) of `samples`
/// samples, and a depth one (2) of as many when `depth`, bound.
fn multisample_framebuffer(c: &mut Context, samples: u32, depth: bool) {
    let (w, h) = (c.width, c.height);
    c.renderbuffer = 1;
    c.renderbuffer_storage_multisample(samples, RGBA8, w, h);
    c.attach(1, 0x8CE0, Attachment::Renderbuffer(1));
    if depth {
        c.renderbuffer = 2;
        c.renderbuffer_storage_multisample(samples, DEPTH24, w, h);
        c.attach(1, 0x8D00, Attachment::Renderbuffer(2));
    }
    c.bind_draw_framebuffer(1);
}

/// Resolve framebuffer object 1 into the window (a blit).
fn resolve(c: &mut Context) {
    c.bind_draw_framebuffer(0);
    c.command(Cmd::ClearColor([0.0; 4]));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.read_framebuffer = 1;
    let (w, h) = (c.width as i32, c.height as i32);
    c.blit([0, 0, w, h], [0, 0, w, h], GL_COLOR_BUFFER_BIT);
}

fn triangle(c: &mut Context, color: [f32; 4], corners: [(f32, f32); 3], z: f32) {
    c.command(Cmd::Color(color));
    c.command(Cmd::Begin(GL_TRIANGLES));
    for (x, y) in corners {
        c.command(Cmd::Vertex([x, y, z, 1.0]));
    }
    c.command(Cmd::End);
}

/// The lower-left half of a 4 x 4 window, cut by the diagonal x + y = 4
/// through the centres of the pixels whose x + y is 3.
fn half(c: &mut Context, color: [f32; 4]) {
    triangle(c, color, [(0.0, 0.0), (4.0, 0.0), (0.0, 4.0)], 0.0);
}

fn green(c: &Context, x: i32, y: i32) -> u8 {
    (c.read(x, y).unwrap()[1] * 255.0 + 0.5) as u8
}

fn use_program(c: &mut Context, vs: &str, fs: &str) {
    let mut units = Vec::new();
    for (kind, source) in [(GL_VERTEX_SHADER, vs), (GL_FRAGMENT_SHADER, fs)] {
        if source.is_empty() {
            continue;
        }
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

#[test]
fn an_edge_through_a_pixel_covers_some_of_its_samples_and_resolves_to_their_share() {
    let mut c = context(4, 4);
    multisample_framebuffer(&mut c, 4, false);
    assert_eq!(c.raster_samples(), 4);
    half(&mut c, GREEN);
    resolve(&mut c);
    // Inside, on the diagonal (two samples of four), outside.
    assert_eq!(green(&c, 0, 0), 255);
    assert_eq!(green(&c, 1, 1), 255);
    for (x, y) in [(0, 3), (1, 2), (2, 1), (3, 0)] {
        assert_eq!(green(&c, x, y), 128, "({x}, {y})");
    }
    assert_eq!(green(&c, 3, 3), 0);
    assert_eq!(green(&c, 2, 2), 0);
}

#[test]
fn two_samples_and_one_sampled_framebuffers() {
    let mut c = context(4, 4);
    multisample_framebuffer(&mut c, 2, false);
    // Up to x 1.5, through column 1's centres: of its samples at x 0.75
    // and 0.25 of the pixel, one is in.
    triangle(&mut c, GREEN, [(0.0, 0.0), (1.5, 0.0), (1.5, 4.0)], 0.0);
    triangle(&mut c, GREEN, [(0.0, 0.0), (1.5, 4.0), (0.0, 4.0)], 0.0);
    resolve(&mut c);
    assert_eq!([green(&c, 0, 2), green(&c, 1, 2), green(&c, 2, 2)], [255, 128, 0]);
    // A single-sampled one: the centre decides (the top-left rule).
    let mut c = context(4, 4);
    half(&mut c, GREEN);
    assert!([0, 255].contains(&green(&c, 1, 2)));
}

#[test]
fn with_gl_multisample_off_a_pixel_is_all_or_nothing() {
    let mut c = context(4, 4);
    multisample_framebuffer(&mut c, 4, false);
    c.command(Cmd::Enable(GL_MULTISAMPLE, false));
    assert_eq!(c.raster_samples(), 1);
    half(&mut c, GREEN);
    resolve(&mut c);
    for (x, y) in [(0, 3), (1, 2), (2, 1), (3, 0)] {
        assert!([0, 255].contains(&green(&c, x, y)), "({x}, {y})");
    }
}

#[test]
fn texel_fetch_reads_each_sample_of_a_multisample_texture() {
    let mut c = context(4, 4);
    c.command(Cmd::BindTextureTo(GL_TEXTURE_2D_MULTISAMPLE, 5));
    multisample_upload(c.textures.get_mut(&5).unwrap(), GL_TEXTURE_2D_MULTISAMPLE, 4, RGBA8, [4, 4, 1], true).unwrap();
    c.attach(1, 0x8CE0, Attachment::Texture(5, 0));
    c.bind_draw_framebuffer(1);
    half(&mut c, GREEN);
    c.bind_draw_framebuffer(0);
    let t = &c.textures[&5];
    assert_eq!(t.sample_texels.len(), 3 * 16);
    // Pixel (1, 2) on the diagonal: in the 4x pattern, samples 0 and 3
    // (top-down y) or 1 and 2 are the ones below the line.
    let covered: Vec<bool> = (0..4).map(|s| t.fetch_sample(1, 2, 0, s).is_some_and(|v| f32::from_bits(v[1]) > 0.5)).collect();
    assert_eq!(covered.iter().filter(|&&on| on).count(), 2, "{covered:?}");
    assert!(t.fetch_sample(1, 2, 0, 4).is_none(), "past the samples");
    // A shader that averages them itself (a custom resolve).
    let fs = "#version 330\nuniform sampler2DMS s; out vec4 o;\nvoid main() { ivec2 p = ivec2(gl_FragCoord.xy); vec4 sum = vec4(0.0); for (int i = 0; i < 4; i++) sum += texelFetch(s, p, i); o = sum / 4.0; }";
    use_program(&mut c, "", fs);
    c.command(Cmd::Begin(GL_QUADS));
    for (x, y) in [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)] {
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
    assert_eq!(green(&c, 1, 2), 128);
    assert_eq!(green(&c, 0, 0), 255);
}

#[test]
fn the_sample_mask_and_coverage_limit_the_samples_written() {
    let mut c = context(4, 4);
    multisample_framebuffer(&mut c, 4, false);
    // glSampleMaski: sample 0 only.
    c.command(Cmd::Enable(GL_SAMPLE_MASK, true));
    c.sample_mask = 0b0001;
    half(&mut c, GREEN);
    resolve(&mut c);
    assert_eq!(green(&c, 0, 0), 64);
    // GL_SAMPLE_COVERAGE 0.5: two samples; inverted, the other two.
    let mut c = context(4, 4);
    multisample_framebuffer(&mut c, 4, false);
    c.command(Cmd::Enable(GL_SAMPLE_COVERAGE, true));
    c.sample_coverage = (0.5, false);
    assert_eq!(c.coverage_mask(), 0b0011);
    c.sample_coverage = (0.5, true);
    assert_eq!(c.coverage_mask(), 0b1100);
    c.sample_coverage = (0.75, false);
    half(&mut c, GREEN);
    resolve(&mut c);
    assert_eq!(green(&c, 0, 0), 191);
}

#[test]
fn alpha_to_coverage_writes_as_many_samples_as_the_alpha_says() {
    let mut c = context(4, 4);
    multisample_framebuffer(&mut c, 4, false);
    c.command(Cmd::Enable(GL_SAMPLE_ALPHA_TO_COVERAGE, true));
    c.command(Cmd::Enable(GL_SAMPLE_ALPHA_TO_ONE, true));
    half(&mut c, [0.0, 1.0, 0.0, 0.5]);
    resolve(&mut c);
    // Two samples of four, each opaque green.
    assert_eq!(green(&c, 0, 0), 128);
    assert!((c.read(0, 0).unwrap()[3] - 0.5).abs() < 0.01);
}

#[test]
fn each_sample_is_depth_tested_at_its_own_depth() {
    let mut c = context(4, 4);
    multisample_framebuffer(&mut c, 4, true);
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    c.command(Cmd::ClearDepth(1.0));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT));
    // A far green square, then a near red half: on the diagonal the red
    // covers the two samples below it, and the green stays in the other
    // two.
    triangle(&mut c, GREEN, [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0)], -0.5);
    triangle(&mut c, GREEN, [(0.0, 0.0), (4.0, 4.0), (0.0, 4.0)], -0.5);
    half(&mut c, [1.0, 0.0, 0.0, 1.0]);
    let planes = c.sample_buffers.as_ref().unwrap();
    assert_eq!((planes.count, planes.planes.len()), (4, 3));
    resolve(&mut c);
    let p = c.read(1, 2).unwrap();
    assert!((p[0] - 0.5).abs() < 0.01 && (p[1] - 0.5).abs() < 0.01, "{p:?}");
    // Then a plane tilted across x: its depth differs between samples.
    let mut c = context(4, 4);
    multisample_framebuffer(&mut c, 4, true);
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT));
    c.command(Cmd::Color(GREEN));
    c.command(Cmd::Begin(GL_QUADS));
    // Window depth 0.5 at x = 1.5 (the centre of column 1), 0.125
    // less a pixel further.
    for (x, y) in [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)] {
        c.command(Cmd::Vertex([x, y, (x - 1.5) * 0.25, 1.0]));
    }
    c.command(Cmd::End);
    let depth: Vec<f32> = core::iter::once(c.depth[(3 * 4 + 1) as usize]).chain(c.sample_buffers.as_ref().unwrap().planes.iter().map(|p| p.depth[(3 * 4 + 1) as usize])).collect();
    // Samples at x 0.375, 0.875, 0.125, 0.625 of the pixel.
    let want = [0.375f32, 0.875, 0.125, 0.625].map(|x| 0.5 - (x - 0.5) * 0.125);
    for (d, w) in depth.iter().zip(want) {
        assert!((d - w).abs() < 1e-4, "{depth:?} against {want:?}");
    }
}

#[test]
fn clears_and_blits_reach_every_sample() {
    let mut c = context(2, 2);
    multisample_framebuffer(&mut c, 4, true);
    c.command(Cmd::ClearColor([0.0, 1.0, 0.0, 1.0]));
    c.command(Cmd::ClearDepth(0.25));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT));
    let planes = c.sample_buffers.as_ref().unwrap();
    assert!(planes.planes.iter().all(|p| p.color.iter().all(|&v| v == 0xFF00_FF00)));
    assert!(planes.planes.iter().all(|p| p.depth.iter().all(|&v| v == 0.25)));
    // Stored into the renderbuffers when unbound, and loaded again.
    c.bind_draw_framebuffer(0);
    let rb = &c.objects.renderbuffers[&1];
    assert_eq!((rb.samples, rb.sample_color.len()), (4, 12));
    assert!(rb.sample_color.iter().all(|&v| v == 0xFF00_FF00));
    assert!(c.objects.renderbuffers[&2].sample_depth.iter().all(|&v| v == 0.25));
    c.bind_draw_framebuffer(1);
    assert!(c.sample_buffers.as_ref().unwrap().planes.iter().all(|p| p.color.iter().all(|&v| v == 0xFF00_FF00)));
    c.bind_draw_framebuffer(0);
    assert!(c.sample_buffers.is_none(), "the window is single-sampled");
}

#[test]
fn multisample_state_is_queried_and_set_through_the_api() {
    use crate::win32::GuestMemory;
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let thread = memory.current_thread();
    let mut c = context(4, 4);
    multisample_framebuffer(&mut c, 4, false);
    super::api::make_current(&ctx, thread, c);
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u64]| super::api::call(&ctx, memory, name, args, true).map_or(0, |o| u64::from(o.value));
    let out = 0x0060_0000u32;
    let int = |memory: &mut crate::win32::nt6::testing::Sparse, pname: u32| {
        call(memory, "glGetIntegerv", &[u64::from(pname), u64::from(out)]);
        memory.read_u32(out).unwrap()
    };
    assert_eq!(int(&mut memory, 0x80A9), 4); // GL_SAMPLES
    assert_eq!(int(&mut memory, 0x80A8), 1); // GL_SAMPLE_BUFFERS
    assert_eq!(call(&mut memory, "glIsEnabled", &[u64::from(GL_MULTISAMPLE)]), 1);
    // GL_SAMPLE_POSITION, y up.
    let mut positions = Vec::new();
    for i in 0..4 {
        call(&mut memory, "glGetMultisamplefv", &[0x8E50, i, u64::from(out)]);
        let b = memory.read_bytes(out, 8).unwrap();
        positions.push((f32::from_le_bytes([b[0], b[1], b[2], b[3]]), f32::from_le_bytes([b[4], b[5], b[6], b[7]])));
    }
    assert_eq!(positions, vec![(0.375, 0.875), (0.875, 0.625), (0.125, 0.375), (0.625, 0.125)]);
    call(&mut memory, "glGetMultisamplefv", &[0x8E50, 4, u64::from(out)]);
    assert_eq!(call(&mut memory, "glGetError", &[]), u64::from(GL_INVALID_VALUE));
    call(&mut memory, "glSampleMaski", &[0, 0b0101]);
    assert_eq!(int(&mut memory, 0x8E52), 0b0101); // GL_SAMPLE_MASK_VALUE
    // glRenderbufferStorageMultisample's samples, rounded up to a
    // pattern there is.
    call(&mut memory, "glBindRenderbuffer", &[0x8D41, 7]);
    call(&mut memory, "glRenderbufferStorageMultisample", &[0x8D41, 3, u64::from(RGBA8), 4, 4]);
    call(&mut memory, "glGetRenderbufferParameteriv", &[0x8D41, 0x8CAB, u64::from(out)]);
    assert_eq!(memory.read_u32(out), Some(4));
}

// Every buffer per sample (#209).

const DEPTH24_STENCIL8: u32 = 0x88F0;
const RGBA16F: u32 = 0x881A;
const BOTH_FACES: u32 = 0x0408;
const ALWAYS: u32 = 0x0207;
const EQUAL: u32 = 0x0202;
const KEEP: u32 = 0x1E00;
const REPLACE: u32 = 0x1E01;

/// A 4x colour renderbuffer (1) and a 4x depth and stencil one (2) on
/// framebuffer object 1, bound.
fn stencil_framebuffer(c: &mut Context) {
    let (w, h) = (c.width, c.height);
    c.renderbuffer = 1;
    c.renderbuffer_storage_multisample(4, RGBA8, w, h);
    c.attach(1, 0x8CE0, Attachment::Renderbuffer(1));
    c.renderbuffer = 2;
    c.renderbuffer_storage_multisample(4, DEPTH24_STENCIL8, w, h);
    c.attach(1, 0x821A, Attachment::Renderbuffer(2));
    c.bind_draw_framebuffer(1);
}

fn full_square(c: &mut Context, color: [f32; 4]) {
    let (w, h) = (c.width as f32, c.height as f32);
    triangle(c, color, [(0.0, 0.0), (w, 0.0), (w, h)], 0.0);
    triangle(c, color, [(0.0, 0.0), (w, h), (0.0, h)], 0.0);
}

#[test]
fn the_stencil_buffer_keeps_a_value_for_each_sample() {
    let mut c = context(4, 4);
    stencil_framebuffer(&mut c);
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_STENCIL_BUFFER_BIT));
    // The lower-left half marks the stencil (no colour), then a square
    // is drawn where it is marked: on the diagonal, the two samples
    // below it.
    c.command(Cmd::Enable(super::fixed::GL_STENCIL_TEST, true));
    c.command(Cmd::StencilFunc(BOTH_FACES, ALWAYS, 1, 0xFF));
    c.command(Cmd::StencilOp(BOTH_FACES, KEEP, KEEP, REPLACE));
    c.command(Cmd::ColorMask([false; 4]));
    half(&mut c, GREEN);
    c.command(Cmd::ColorMask([true; 4]));
    let marked: Vec<u8> = core::iter::once(c.stencil[(1 * 4 + 1) as usize]).chain(c.sample_buffers.as_ref().unwrap().planes.iter().map(|p| p.stencil[(1 * 4 + 1) as usize])).collect();
    assert_eq!(marked.iter().filter(|&&s| s == 1).count(), 2, "{marked:?}");
    c.command(Cmd::StencilFunc(BOTH_FACES, EQUAL, 1, 0xFF));
    c.command(Cmd::StencilOp(BOTH_FACES, KEEP, KEEP, KEEP));
    full_square(&mut c, GREEN);
    // The stencil samples go to the renderbuffer with the rest.
    c.bind_draw_framebuffer(0);
    let rb = &c.objects.renderbuffers[&2];
    let at = (1 * 4 + 1) as usize;
    assert_eq!(core::iter::once(rb.stencil[at]).chain((0..3).map(|k| rb.sample_stencil[k * 16 + at])).collect::<Vec<u8>>(), marked);
    resolve(&mut c);
    assert_eq!(green(&c, 0, 0), 255);
    for (x, y) in [(0, 3), (1, 2), (2, 1), (3, 0)] {
        assert_eq!(green(&c, x, y), 128, "({x}, {y})");
    }
    assert_eq!(green(&c, 3, 3), 0);
}

#[test]
fn stencil_samples_are_stored_and_cleared_each() {
    let mut c = context(2, 2);
    stencil_framebuffer(&mut c);
    c.command(Cmd::ClearStencil(7));
    c.command(Cmd::Clear(GL_STENCIL_BUFFER_BIT));
    assert!(c.sample_buffers.as_ref().unwrap().planes.iter().all(|p| p.stencil == vec![7; 4]));
    c.bind_draw_framebuffer(0);
    let rb = &c.objects.renderbuffers[&2];
    assert_eq!((rb.stencil.clone(), rb.sample_stencil.len()), (vec![7; 4], 12));
    assert!(rb.sample_stencil.iter().all(|&s| s == 7));
}

#[test]
fn every_draw_buffer_keeps_its_samples() {
    let mut c = context(4, 4);
    let (w, h) = (c.width, c.height);
    for (rb, point) in [(1, 0x8CE0), (2, 0x8CE1)] {
        c.renderbuffer = rb;
        c.renderbuffer_storage_multisample(4, RGBA8, w, h);
        c.attach(1, point, Attachment::Renderbuffer(rb));
    }
    c.bind_draw_framebuffer(1);
    c.command(Cmd::DrawBuffers(vec![0x8CE0, 0x8CE1]));
    half(&mut c, GREEN);
    assert_eq!(c.sample_buffers.as_ref().unwrap().planes[0].extra.len(), 1);
    // Attachment 1 resolved: the share of samples on the diagonal.
    c.bind_draw_framebuffer(0);
    c.objects.framebuffers.get_mut(&1).unwrap().read_buffer = 0x8CE1;
    c.read_framebuffer = 1;
    let p = c.read_framebuffer_pixel(1, 2).unwrap();
    assert!((p[1] - 0.5).abs() < 0.01, "{p:?}");
    assert_eq!(c.read_framebuffer_pixel(0, 0).unwrap()[1], 1.0);
}

#[test]
fn a_float_multisample_texture_keeps_float_samples() {
    let mut c = context(4, 4);
    c.command(Cmd::BindTextureTo(GL_TEXTURE_2D_MULTISAMPLE, 5));
    multisample_upload(c.textures.get_mut(&5).unwrap(), GL_TEXTURE_2D_MULTISAMPLE, 4, RGBA16F, [4, 4, 1], true).unwrap();
    assert_eq!(c.textures[&5].sample_floats.as_ref().map(Vec::len), Some(3 * 16));
    c.attach(1, 0x8CE0, Attachment::Texture(5, 0));
    c.bind_draw_framebuffer(1);
    // Past 1: kept as it is in a float buffer (a shader's output).
    let fs = "#version 330\nout vec4 o;\nvoid main() { o = vec4(0.0, 2.0, 0.0, 1.0); }";
    use_program(&mut c, "", fs);
    half(&mut c, GREEN);
    c.program = 0;
    c.bind_draw_framebuffer(0);
    let t = &c.textures[&5];
    let samples: Vec<f32> = (0..4).map(|s| f32::from_bits(t.fetch_sample(1, 2, 0, s).unwrap()[1])).collect();
    assert_eq!(samples.iter().filter(|&&g| g == 2.0).count(), 2, "{samples:?}");
    assert_eq!(samples.iter().filter(|&&g| g == 0.0).count(), 2, "{samples:?}");
    // Resolved, unclamped: the average.
    c.read_framebuffer = 1;
    assert_eq!(c.read_framebuffer_pixel(1, 2).unwrap()[1], 1.0);
    assert_eq!(c.read_framebuffer_pixel(0, 0).unwrap()[1], 2.0);
}

// The window's samples and pixel operations (#210).

#[test]
fn a_multisample_window_antialiases_and_reads_back_resolved() {
    let mut c = context(4, 4);
    c.set_window_samples(4);
    assert_eq!(c.raster_samples(), 4);
    half(&mut c, GREEN);
    // glReadPixels (and so the picture shown) averages the samples.
    for (x, y) in [(0, 3), (1, 2), (2, 1), (3, 0)] {
        assert_eq!(green(&c, x, y), 128, "({x}, {y})");
    }
    assert_eq!(green(&c, 0, 0), 255);
    let shown = super::framebuffer::resolve(&c.color, c.sample_buffers.as_ref().unwrap());
    let at = |x: u32, y: u32| shown[((3 - y) * 4 + x) as usize];
    assert_eq!((at(1, 2) >> 8) & 0xFF, 128);
    assert_eq!(at(0, 0), 0xFF00_FF00);
    // Its samples wait while a framebuffer object is drawn into, and
    // keep their size with the window.
    c.renderbuffer = 1;
    c.renderbuffer_storage(RGBA8, 4, 4);
    c.attach(1, 0x8CE0, Attachment::Renderbuffer(1));
    c.bind_draw_framebuffer(1);
    assert!(c.sample_buffers.is_none());
    c.read_framebuffer = 0;
    assert!((c.read_framebuffer_pixel(1, 2).unwrap()[1] - 0.5).abs() < 0.01);
    c.bind_draw_framebuffer(0);
    assert_eq!(green(&c, 1, 2), 128);
    c.resize(8, 6);
    let planes = c.sample_buffers.as_ref().unwrap();
    assert_eq!((planes.count, planes.planes.len(), planes.planes[0].color.len()), (4, 3, 48));
}

#[test]
fn wgl_offers_multisample_pixel_formats() {
    use super::api::{choose_formats, format_samples};
    assert_eq!(choose_formats(true, 1, 4), vec![3]);
    assert_eq!(choose_formats(true, 1, 2), vec![4, 3]);
    assert_eq!(choose_formats(true, 0, 0)[0], 1, "one sample unless asked");
    assert!(choose_formats(true, 1, 8).is_empty(), "more samples than there are");
    assert_eq!(choose_formats(false, 0, 0), vec![2]);
    assert_eq!([1, 2, 3, 4].map(format_samples), [1, 1, 4, 2]);
}

#[test]
fn a_context_on_a_multisample_format_reports_its_samples() {
    use crate::win32::GuestMemory;
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let thread = memory.current_thread();
    let mut c = context(4, 4);
    c.set_window_samples(super::api::format_samples(3));
    super::api::make_current(&ctx, thread, c);
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u64]| super::api::call(&ctx, memory, name, args, true).map_or(0, |o| u64::from(o.value));
    let out = 0x0060_0000u32;
    let int = |memory: &mut crate::win32::nt6::testing::Sparse, pname: u32| {
        call(memory, "glGetIntegerv", &[u64::from(pname), u64::from(out)]);
        memory.read_u32(out).unwrap()
    };
    assert_eq!(int(&mut memory, 0x80A9), 4); // GL_SAMPLES
    assert_eq!(int(&mut memory, 0x80A8), 1); // GL_SAMPLE_BUFFERS
    // wglGetPixelFormatAttribivARB of format 3: WGL_SAMPLE_BUFFERS_ARB,
    // WGL_SAMPLES_ARB, WGL_DOUBLE_BUFFER_ARB.
    let keys = 0x0061_0000u32;
    for (i, key) in [0x2041u32, 0x2042, 0x2011].iter().enumerate() {
        memory.write_u32(keys + 4 * i as u32, *key).unwrap();
    }
    call(&mut memory, "wglGetPixelFormatAttribivARB", &[0, 3, 0, 3, u64::from(keys), u64::from(out)]);
    let got: Vec<u32> = (0..3).map(|i| memory.read_u32(out + 4 * i).unwrap()).collect();
    assert_eq!(got, vec![1, 4, 1]);
    // wglChoosePixelFormatARB for 4x.
    let attribs = 0x0062_0000u32;
    for (i, v) in [0x2041u32, 1, 0x2042, 4, 0].iter().enumerate() {
        memory.write_u32(attribs + 4 * i as u32, *v).unwrap();
    }
    let count = 0x0063_0000u32;
    call(&mut memory, "wglChoosePixelFormatARB", &[0, u64::from(attribs), 0, 4, u64::from(out), u64::from(count)]);
    assert_eq!((memory.read_u32(count).unwrap(), memory.read_u32(out).unwrap()), (1, 3));
}

#[test]
fn pixel_rectangles_and_bitmaps_reach_every_sample() {
    let mut c = context(4, 4);
    multisample_framebuffer(&mut c, 4, false);
    // glDrawPixels of a green pixel at (1, 1).
    c.command(Cmd::RasterPos([1.0, 1.0, 0.0, 1.0]));
    c.command(Cmd::DrawPixels(1, 1, vec![0xFF00_FF00]));
    let at = (2 * 4 + 1) as usize;
    assert!(c.sample_buffers.as_ref().unwrap().planes.iter().all(|p| p.color[at] == 0xFF00_FF00));
    assert_eq!(green(&c, 1, 1), 255);
    // glBitmap of one bit at (2, 2), in the raster colour.
    c.command(Cmd::Color([1.0, 0.0, 0.0, 1.0]));
    c.command(Cmd::RasterPos([2.0, 2.0, 0.0, 1.0]));
    c.command(Cmd::Bitmap(super::pixels::Bitmap { width: 1, height: 1, origin: (0.0, 0.0), advance: (0.0, 0.0), bits: vec![0x80] }));
    let at = (1 * 4 + 2) as usize;
    assert!(c.sample_buffers.as_ref().unwrap().planes.iter().all(|p| p.color[at] == 0xFFFF_0000));
    // glCopyPixels: the resolved colour into every sample.
    half(&mut c, GREEN);
    c.read_framebuffer = 1;
    c.command(Cmd::RasterPos([3.0, 3.0, 0.0, 1.0]));
    c.command(Cmd::CopyPixels(1, 2, 1, 1, 0x1800));
    let at = 3usize;
    let copied: Vec<u32> = core::iter::once(c.color[at]).chain(c.sample_buffers.as_ref().unwrap().planes.iter().map(|p| p.color[at])).collect();
    assert!(copied.iter().all(|&v| v == copied[0] && (v >> 8) & 0xFF == 128), "{copied:x?}");
}

#[test]
fn stencil_pixel_operations_reach_every_sample() {
    let mut c = context(2, 2);
    stencil_framebuffer(&mut c);
    c.command(Cmd::RasterPos([0.0, 0.0, 0.0, 1.0]));
    c.command(Cmd::DrawIndices(true, 1, 1, vec![5]));
    let at = 2usize;
    assert_eq!(c.stencil[at], 5);
    assert!(c.sample_buffers.as_ref().unwrap().planes.iter().all(|p| p.stencil[at] == 5));
    // glCopyPixels of the stencil within the framebuffer (read and
    // drawn, as glBindFramebuffer(GL_FRAMEBUFFER) binds it): each sample
    // its own.
    c.read_framebuffer = 1;
    c.sample_buffers.as_mut().unwrap().planes[2].stencil[at] = 9;
    c.command(Cmd::RasterPos([1.0, 1.0, 0.0, 1.0]));
    c.command(Cmd::CopyPixels(0, 0, 1, 1, 0x1802));
    let planes = &c.sample_buffers.as_ref().unwrap().planes;
    assert_eq!([c.stencil[1], planes[0].stencil[1], planes[1].stencil[1], planes[2].stencil[1]], [5, 5, 5, 9]);
}
