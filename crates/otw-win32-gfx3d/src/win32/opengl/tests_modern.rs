//! OpenGL 2.0-3.3 on the context: programs, generic attributes, texture
//! units, framebuffer objects, mipmaps, and the GL 1.x state added with
//! them (polygon offset, wide lines, glCopyTexImage).

use super::context::*;
use super::objects::{decode_attrib, Attachment, Attrib, ProgramObject, ShaderObject, GL_FRAGMENT_SHADER, GL_VERTEX_SHADER};
use super::shading::ShadedVertex;

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// A context with a 2D projection of [0, w] x [0, h] (y up).
fn context(w: u32, h: u32) -> Context {
    let mut c = Context::new(w, h);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(ortho(0.0, w as f64, 0.0, h as f64, -1.0, 1.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c
}

fn quad(c: &mut Context, x0: f32, y0: f32, x1: f32, y1: f32, color: [f32; 4]) {
    c.command(Cmd::Color(color));
    c.command(Cmd::Begin(GL_QUADS));
    for (i, (x, y)) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].into_iter().enumerate() {
        let (s, t) = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)][i];
        c.command(Cmd::TexCoord([s, t, 0.0, 1.0]));
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
}

/// A program of `vs` and `fs` (either may be empty: that stage stays the
/// fixed function's), in use on `c`.
fn use_program(c: &mut Context, vs: &str, fs: &str) -> u32 {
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
    name
}

fn uniform(c: &mut Context, name: &str, kind: char, values: &[u32]) {
    let p = c.objects.programs.get_mut(&c.program).unwrap();
    let location = p.uniform_location(name);
    assert!(location >= 0, "{name}");
    assert!(p.set_uniform(location, values.len() as u32, kind, 1, values));
}

fn uniform_f(c: &mut Context, name: &str, values: &[f32]) {
    let bits: Vec<u32> = values.iter().map(|v| v.to_bits()).collect();
    uniform(c, name, 'f', &bits);
}

fn rgb(c: &Context, x: i32, y: i32) -> [u8; 3] {
    let p = c.read(x, y).unwrap();
    [p[0], p[1], p[2]].map(|v| (v * 255.0 + 0.5) as u8)
}

/// A `w` x `h` texture of `texels` (ARGB, bottom row first) bound on the
/// active unit as `name`.
fn texture(c: &mut Context, name: u32, w: u32, h: u32, texels: Vec<u32>) {
    c.command(Cmd::BindTexture(name));
    c.command(Cmd::TexParameter(0x2801, [0x2600 as f32, 0.0, 0.0, 0.0])); // MIN_FILTER: NEAREST
    c.command(Cmd::TexParameter(0x2800, [0x2600 as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexImage(0, w, h, texels));
}

#[test]
fn a_context_of_wglcreatecontext_is_a_3_3_compatibility_one() {
    let c = Context::new(4, 4);
    assert!(!c.core);
    assert!(super::api::VERSION.starts_with("3.3"));
    let major_minor = [0x821B, 0x821C].map(|name| super::modern::get_values(&c, name).unwrap()[0]);
    assert_eq!(major_minor, [3.0, 3.0]);
}

#[test]
fn a_fragment_shader_colours_what_the_fixed_function_transforms() {
    let mut c = context(16, 16);
    use_program(&mut c, "", "uniform vec4 tint; void main() { gl_FragColor = tint * vec4(1.0, 0.5, 1.0, 1.0); }");
    uniform_f(&mut c, "tint", &[1.0, 1.0, 0.0, 1.0]);
    quad(&mut c, 4.0, 4.0, 12.0, 12.0, RED);
    assert_eq!(rgb(&c, 8, 8), [255, 128, 0]);
    assert_eq!(rgb(&c, 2, 2), [0, 0, 0]);
    // glUseProgram(0): the fixed function's colour again.
    c.program = 0;
    quad(&mut c, 0.0, 0.0, 3.0, 3.0, BLUE);
    assert_eq!(rgb(&c, 1, 1), [0, 0, 255]);
}

#[test]
fn compatibility_built_ins_carry_the_fixed_functions_state() {
    let mut c = context(16, 16);
    c.command(Cmd::MultMatrix(translate(8.0, 0.0, 0.0)));
    use_program(
        &mut c,
        "varying vec4 col; void main() { col = gl_Color; gl_Position = gl_ModelViewProjectionMatrix * gl_Vertex; }",
        "varying vec4 col; void main() { gl_FragColor = col.bgra; }",
    );
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, RED);
    // Moved by the modelview matrix, its colour's channels swapped.
    assert_eq!(rgb(&c, 10, 2), [0, 0, 255]);
    assert_eq!(rgb(&c, 2, 2), [0, 0, 0]);
}

#[test]
fn ftransform_and_gl_texcoord_sample_the_unit_a_sampler_names() {
    let mut c = context(16, 16);
    // A red texture on unit 0, a 2x1 green|blue one on unit 1.
    texture(&mut c, 1, 1, 1, vec![0xFFFF_0000]);
    c.command(Cmd::ActiveTexture(0x84C1));
    texture(&mut c, 2, 2, 1, vec![0xFF00_FF00, 0xFF00_00FF]);
    c.command(Cmd::ActiveTexture(0x84C0));
    assert_eq!(c.bound_texture, 1);
    use_program(
        &mut c,
        "void main() { gl_TexCoord[0] = gl_MultiTexCoord0; gl_Position = ftransform(); }",
        "uniform sampler2D tex; void main() { gl_FragColor = texture2D(tex, gl_TexCoord[0].st); }",
    );
    uniform(&mut c, "tex", 'i', &[1]);
    quad(&mut c, 0.0, 0.0, 16.0, 16.0, RED);
    assert_eq!(rgb(&c, 3, 8), [0, 255, 0]);
    assert_eq!(rgb(&c, 12, 8), [0, 0, 255]);
    uniform(&mut c, "tex", 'i', &[0]);
    quad(&mut c, 0.0, 0.0, 16.0, 16.0, RED);
    assert_eq!(rgb(&c, 12, 8), [255, 0, 0]);
}

#[test]
fn generic_attributes_feed_a_core_vertex_shader() {
    let mut c = Context::new(16, 16);
    use_program(
        &mut c,
        "#version 330 core\nlayout(location = 0) in vec2 pos; layout(location = 3) in vec3 col; out vec3 v;\n\
         void main() { v = col; gl_Position = vec4(pos + vec2(float(gl_InstanceID), 0.0), 0.0, 1.0); }",
        "#version 330 core\nin vec3 v; out vec4 o; void main() { o = vec4(v, 1.0); }",
    );
    let vertex = |x: f32, y: f32, instance: u32| {
        let mut generic = c.generic;
        generic[0] = [x.to_bits(), y.to_bits(), 0, 1.0f32.to_bits()];
        generic[3] = [0, 1.0f32.to_bits(), 0, 1.0f32.to_bits()];
        ShadedVertex { fixed: c.current, generic, id: 0, instance }
    };
    let strip = |instance| vec![vertex(-1.0, -1.0, instance), vertex(-0.5, -1.0, instance), vertex(-1.0, 1.0, instance), vertex(-0.5, 1.0, instance)];
    let (a, b) = (strip(0), strip(1));
    c.draw_program(GL_TRIANGLE_STRIP, &a);
    c.draw_program(GL_TRIANGLE_STRIP, &b);
    assert_eq!(rgb(&c, 2, 8), [0, 255, 0]); // instance 0
    assert_eq!(rgb(&c, 10, 8), [0, 255, 0]); // instance 1, moved right by 1.0
    assert_eq!(rgb(&c, 6, 8), [0, 0, 0]);
}

#[test]
fn vertex_attributes_decode_from_buffer_bytes() {
    let float = Attrib { size: 3, kind: 0x1406, ..Attrib::default() };
    let bytes: Vec<u8> = [1.5f32, -2.0, 0.25].iter().flat_map(|f| f.to_le_bytes()).collect();
    assert_eq!(decode_attrib(&bytes, 0, &float).map(f32::from_bits), [1.5, -2.0, 0.25, 1.0]);
    // Normalized unsigned bytes (a colour), and integers kept as they are.
    let ubyte = Attrib { size: 4, kind: 0x1401, normalized: true, ..Attrib::default() };
    assert_eq!(decode_attrib(&[255, 0, 51, 255], 0, &ubyte).map(f32::from_bits), [1.0, 0.0, 0.2, 1.0]);
    let int = Attrib { size: 2, kind: 0x1403, integer: true, ..Attrib::default() };
    assert_eq!(decode_attrib(&[7, 0, 0, 1], 0, &int)[..2], [7, 256]);
    // Short of the data: zeros, not a panic.
    assert_eq!(decode_attrib(&[], 0, &float).map(f32::from_bits), [0.0, 0.0, 0.0, 1.0]);
}

#[test]
fn a_framebuffer_object_renders_into_its_texture_and_leaves_the_window_alone() {
    let mut c = context(16, 16);
    c.command(Cmd::ClearColor(BLUE));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    texture(&mut c, 5, 4, 4, vec![0; 16]);
    c.objects.framebuffers.entry(1).or_default();
    assert_eq!(c.framebuffer_status(1), super::framebuffer::GL_FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT);
    c.bind_draw_framebuffer(1);
    c.attach(1, 0x8CE0, Attachment::Texture(5, 0));
    assert_eq!(c.framebuffer_status(1), super::framebuffer::GL_FRAMEBUFFER_COMPLETE);
    assert_eq!((c.width, c.height), (4, 4));
    // Window resizes wait while it is bound.
    c.resize(32, 32);
    assert_eq!((c.width, c.height), (4, 4));
    c.command(Cmd::ClearColor(RED));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.command(Cmd::LoadIdentity);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::LoadIdentity);
    c.command(Cmd::Viewport([0, 0, 4, 4]));
    // The top half green (texture rows are bottom first).
    quad(&mut c, -1.0, 0.0, 1.0, 1.0, [0.0, 1.0, 0.0, 1.0]);
    c.bind_draw_framebuffer(0);
    assert_eq!((c.width, c.height), (16, 16));
    assert_eq!(rgb(&c, 8, 8), [0, 0, 255]);
    let t = &c.textures[&5];
    assert_eq!(t.texels[0] & 0xFF_FFFF, 0xFF_0000);
    assert_eq!(t.texels[15] & 0xFF_FFFF, 0x00_FF00);
    // Bound again: what it holds comes back.
    c.bind_draw_framebuffer(1);
    assert_eq!(rgb(&c, 0, 0), [255, 0, 0]);
    assert_eq!(rgb(&c, 0, 3), [0, 255, 0]);
}

#[test]
fn a_depth_renderbuffer_keeps_its_depth_between_binds() {
    let mut c = Context::new(8, 8);
    c.objects.framebuffers.entry(1).or_default();
    c.renderbuffer = 2;
    c.objects.renderbuffers.entry(2).or_default();
    c.renderbuffer_storage(0x81A6, 4, 4);
    c.objects.renderbuffers.entry(3).or_default();
    c.renderbuffer = 3;
    c.renderbuffer_storage(0x8058, 4, 4); // GL_RGBA8
    c.bind_draw_framebuffer(1);
    c.attach(1, 0x8CE0, Attachment::Renderbuffer(3));
    c.attach(1, 0x8D00, Attachment::Renderbuffer(2));
    assert_eq!(c.framebuffer_status(1), super::framebuffer::GL_FRAMEBUFFER_COMPLETE);
    c.command(Cmd::ClearDepth(0.25));
    c.command(Cmd::Clear(GL_DEPTH_BUFFER_BIT));
    c.bind_draw_framebuffer(0);
    assert_eq!(c.objects.renderbuffers[&2].depth[0], 0.25);
    assert_eq!(c.read_depth(0, 0), Some(1.0));
}

#[test]
fn blits_and_copies_read_the_read_framebuffer() {
    let mut c = context(8, 8);
    c.command(Cmd::ClearColor(RED));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    quad(&mut c, 4.0, 0.0, 8.0, 8.0, BLUE);
    // glCopyTexImage2D of the right half.
    c.command(Cmd::BindTexture(9));
    c.copy_to_texture(0, 0, 0, 4, 0, 4, 8, true);
    let t = &c.textures[&9];
    assert_eq!((t.width, t.height), (4, 8));
    assert!(t.texels.iter().all(|&p| p & 0xFF_FFFF == 0xFF));
    // glBlitFramebuffer of the left half over the right one.
    c.blit([0, 0, 4, 8], [4, 0, 8, 8], GL_COLOR_BUFFER_BIT);
    assert_eq!(rgb(&c, 6, 4), [255, 0, 0]);
}

#[test]
fn generate_mipmap_halves_each_level_down_to_one_texel() {
    let mut c = Context::new(4, 4);
    texture(&mut c, 1, 4, 2, vec![0xFFFF_FFFF, 0xFF00_0000, 0xFFFF_FFFF, 0xFF00_0000, 0xFFFF_FFFF, 0xFF00_0000, 0xFFFF_FFFF, 0xFF00_0000]);
    c.generate_mipmap();
    let t = &c.textures[&1];
    let sizes: Vec<(u32, u32)> = t.levels.iter().map(|(w, h, _)| (*w, *h)).collect();
    assert_eq!(sizes, [(2, 1), (1, 1)]);
    // Black and white averaged: grey.
    let grey = (t.levels[1].2[0] >> 8) & 0xFF;
    assert!((126..=129).contains(&grey), "{grey}");
}

#[test]
fn texture_sub_images_reach_mip_levels() {
    let mut c = Context::new(4, 4);
    texture(&mut c, 1, 2, 2, vec![0; 4]);
    c.command(Cmd::TexImage(1, 1, 1, vec![0]));
    c.command(Cmd::TexSubImage(1, 0, 0, 1, 1, vec![0xFF12_3456]));
    assert_eq!(c.textures[&1].levels[0].2, vec![0xFF12_3456]);
    c.command(Cmd::TexSubImage(3, 0, 0, 1, 1, vec![0]));
    assert_eq!(c.take_error(), GL_INVALID_VALUE);
}

#[test]
fn wide_lines_cover_more_than_one_row() {
    let mut c = context(16, 16);
    c.command(Cmd::LineWidth(3.0));
    c.command(Cmd::Color(RED));
    c.command(Cmd::Begin(GL_LINES));
    c.command(Cmd::Vertex([1.0, 8.5, 0.0, 1.0]));
    c.command(Cmd::Vertex([15.0, 8.5, 0.0, 1.0]));
    c.command(Cmd::End);
    for y in 7..=9 {
        assert_eq!(rgb(&c, 8, y), [255, 0, 0], "row {y}");
    }
    assert_eq!(rgb(&c, 8, 5), [0, 0, 0]);
    c.command(Cmd::LineWidth(0.0));
    assert_eq!(c.take_error(), GL_INVALID_VALUE);
}

#[test]
fn polygon_offset_pulls_coplanar_surfaces_forward() {
    let mut c = context(8, 8);
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    quad(&mut c, 0.0, 0.0, 8.0, 8.0, RED);
    // The same plane again loses the GL_LESS test...
    quad(&mut c, 0.0, 0.0, 8.0, 8.0, BLUE);
    assert_eq!(rgb(&c, 4, 4), [255, 0, 0]);
    // ...unless offset towards the viewer.
    c.command(Cmd::Enable(0x8037, true));
    c.command(Cmd::PolygonOffset(0.0, -4.0));
    quad(&mut c, 0.0, 0.0, 8.0, 8.0, BLUE);
    assert_eq!(rgb(&c, 4, 4), [0, 0, 255]);
}

#[test]
fn draw_pixels_lands_at_the_raster_position() {
    let mut c = context(8, 8);
    c.command(Cmd::RasterPos([2.0, 3.0, 0.0, 1.0]));
    assert_eq!(c.raster_pos.map(|p| p.0), Some([2.0, 3.0, 0.5]));
    c.command(Cmd::DrawPixels(2, 1, vec![0xFFFF_0000, 0xFF00_FF00]));
    assert_eq!(rgb(&c, 2, 3), [255, 0, 0]);
    assert_eq!(rgb(&c, 3, 3), [0, 255, 0]);
    // Outside the clip volume: invalid, and nothing is drawn.
    c.command(Cmd::RasterPos([20.0, 3.0, 0.0, 1.0]));
    assert_eq!(c.raster_pos, None);
    c.command(Cmd::DrawPixels(1, 1, vec![0xFF00_00FF]));
    assert!((0..8).all(|x| rgb(&c, x, 4) == [0, 0, 0]));
}

#[test]
fn bitmaps_draw_the_raster_colour_and_advance() {
    use super::pixels::Bitmap;
    let mut c = context(16, 8);
    c.command(Cmd::Color(BLUE));
    // The colour is the one current when the position was set.
    c.command(Cmd::WindowPos([1.0, 1.0, 0.0]));
    c.command(Cmd::Color(RED));
    // 3x2: bottom row 101, top row 010; origin one to the left.
    let b = Bitmap { width: 3, height: 2, origin: (1.0, 0.0), advance: (4.0, 0.0), bits: vec![0b1010_0000, 0b0100_0000] };
    c.command(Cmd::Bitmap(b.clone()));
    c.command(Cmd::Bitmap(b));
    assert_eq!(rgb(&c, 0, 1), [0, 0, 255]);
    assert_eq!(rgb(&c, 1, 1), [0, 0, 0]);
    assert_eq!(rgb(&c, 2, 1), [0, 0, 255]);
    assert_eq!(rgb(&c, 1, 2), [0, 0, 255]);
    assert_eq!(rgb(&c, 4, 1), [0, 0, 255]); // the second, 4 along
    assert_eq!(c.raster_pos.map(|p| p.0[0]), Some(9.0));
}

#[test]
fn a_fragment_shader_writing_depth_and_discarding() {
    let mut c = context(8, 8);
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    use_program(
        &mut c,
        "",
        "void main() { if (gl_FragCoord.x < 4.0) discard; gl_FragDepth = 0.25; gl_FragColor = vec4(0.0, 1.0, 0.0, 1.0); }",
    );
    quad(&mut c, 0.0, 0.0, 8.0, 8.0, RED);
    assert_eq!(rgb(&c, 2, 2), [0, 0, 0]);
    assert_eq!(rgb(&c, 6, 2), [0, 255, 0]);
    assert_eq!(c.read_depth(6, 2), Some(0.25));
    assert_eq!(c.read_depth(2, 2), Some(1.0));
}
