//! egui's shader pair through wgpu's OpenGL backend (#2054): a frame
//! like an egui program's (text, panels with feathered edges, scissored
//! meshes, premultiplied alpha), drawn the way draws go now and as they
//! went before (the interpreter, a fragment at a time), pixel for pixel
//! the same; and what a frame costs (`gl_egui_bench`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use super::objects::{Buffer, ProgramObject, ShaderObject, GL_FRAGMENT_SHADER, GL_VERTEX_SHADER};
use super::shading::{ShadedVertex, FRAGMENT_AT_A_TIME};

/// egui's vertex shader as naga writes it for GLSL 3.30, as FigCraft
/// 0.21.0 gave it to glShaderSource (egui-wgpu's `egui.wgsl`).
pub(super) const EGUI_VS: &str = include_str!("testdata/egui_vs.glsl");

/// Its fragment shader for a framebuffer that is not sRGB
/// (`fs_main_gamma_framebuffer`): the texture sampled by the sampler, or
/// with `predictable_texture_filtering` by texelFetch and its own wrap
/// modes and filtering; times the vertex colour; dithered.
pub(super) const EGUI_FS: &str = include_str!("testdata/egui_fs.glsl");

/// The same with egui's sRGB-framebuffer ending
/// (`fs_main_linear_framebuffer`): the colour taken back to linear by
/// `pow`, `lessThan` and `mix`.
pub(super) fn egui_linear_fs() -> String {
    let linear = "vec3 linear_from_gamma_rgb(vec3 srgb) {
    bvec3 cutoff = lessThan(srgb, vec3(0.04045));
    vec3 lower = (srgb / vec3(12.92));
    vec3 higher = pow(((srgb + vec3(0.055)) / vec3(1.055)), vec3(2.4));
    return mix(higher, lower, cutoff);
}

void main() {";
    let fs = EGUI_FS.replacen("void main() {", linear, 1);
    let out = "_fs2p_location0 = vec4(linear_from_gamma_rgb(_e18.xyz), _e18.w);";
    assert!(fs.contains("_fs2p_location0 = _e18;"));
    fs.replacen("_fs2p_location0 = _e18;", out, 1)
}

fn program(vs: &str, fs: &str) -> ProgramObject {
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
    p
}

/// A made-up font atlas: `w` x `h` premultiplied white texels whose alpha
/// is a glyph-like coverage pattern, the top-left texel opaque white
/// (egui's "white" texel for untextured shapes).
pub(super) fn atlas(w: u32, h: u32) -> Vec<u32> {
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let a = if x == 0 && y == 0 { 255 } else { ((x * 37 + y * 91) ^ (x * y)) % 256 };
            let a = if a < 96 { 0 } else { a };
            a << 24 | a << 16 | a << 8 | a
        })
        .collect()
}

/// How egui's uniforms and sampler are set for a frame.
#[derive(Clone, Copy, Debug)]
pub(super) struct Settings {
    pub dithering: bool,
    /// `predictable_texture_filtering`, and `r_tex_flags.x` (bit 0
    /// nearest, bits 1 on the wrap mode: 0 clamp, 1 repeat, 2 mirrored).
    pub predictable: Option<u32>,
    /// The sampler's filters and wrap mode (GL enums).
    pub filter: u32,
    pub wrap: u32,
}

impl Default for Settings {
    /// As FigCraft draws: dithered, the sampler's linear filtering,
    /// clamped to the edge.
    fn default() -> Self {
        Settings { dithering: true, predictable: None, filter: 0x2601, wrap: 0x812F }
    }
}

fn block(c: &mut Context, binding: usize, name: u32, words: [u32; 4]) {
    let data = words.iter().flat_map(|v| v.to_le_bytes()).collect();
    c.objects.buffers.insert(name, Buffer { data, usage: 0, mapped: None });
    c.uniform_buffers[binding] = (name, 0, 16);
}

/// A context drawing egui's way into a `w` x `h` window: the program
/// (`fs`), its uniform blocks (screen size, dithering, filtering; the
/// texture flags), the atlas on unit 0 with a sampler object,
/// premultiplied alpha; through the interpreter when `interpret`.
pub(super) fn egui_context(w: u32, h: u32, fs: &str, interpret: bool, s: Settings) -> Context {
    let mut c = Context::new(w, h);
    c.interpret = interpret;
    let (aw, ah) = (256, 128);
    c.command(Cmd::BindTexture(1));
    c.command(Cmd::TexImage(0, aw, ah, atlas(aw, ah)));
    // wgpu's sampler: the mipmap filter nearest, one level.
    let min = if s.filter == 0x2601 { 0x2701 } else { 0x2700 };
    let sampler = super::textures::SamplerParams { min_filter: min, mag_filter: s.filter, wrap: [s.wrap; 3], lod: [0.0, 32.0, 0.0], ..Default::default() };
    c.objects.samplers.insert(1, sampler);
    c.unit_samplers[0] = 1;
    block(&mut c, 0, 7, [(w as f32).to_bits(), (h as f32).to_bits(), u32::from(s.dithering), u32::from(s.predictable.is_some())]);
    block(&mut c, 1, 8, [s.predictable.unwrap_or(0), 0, 0, 0]);
    let mut p = program(EGUI_VS, fs);
    // The blocks' bindings by name, as wgpu sets them
    // (glUniformBlockBinding): the locals at 0, the texture flags at 1.
    let blocks = p.linked.as_ref().unwrap().layout.blocks.clone();
    assert_eq!(blocks.len(), 3, "{blocks:?}");
    for (b, block) in p.block_bindings.iter_mut().zip(&blocks) {
        *b = u32::from(block.name.starts_with("type_7"));
    }
    c.objects.next_shader += 1;
    let name = c.objects.next_shader;
    c.objects.programs.insert(name, p);
    c.program = name;
    c.command(Cmd::Enable(GL_BLEND, true));
    // ONE, ONE_MINUS_SRC_ALPHA; ONE_MINUS_DST_ALPHA, ONE.
    c.command(Cmd::BlendFunc(1, 0x0303, 0x0305, 1));
    c
}

/// A vertex of egui's mesh: position in points, texture coordinate,
/// colour as egui packs it (r in the low byte).
pub(super) fn vertex(c: &Context, (x, y): (f32, f32), (u, v): (f32, f32), rgba: u32) -> ShadedVertex {
    let mut generic = c.generic;
    generic[0] = [x.to_bits(), y.to_bits(), 0, 1.0f32.to_bits()];
    generic[1] = [u.to_bits(), v.to_bits(), 0, 1.0f32.to_bits()];
    generic[2] = [rgba, 0, 0, 1];
    ShadedVertex { fixed: c.current, generic, id: 0, instance: 0 }
}

/// A rectangle as two triangles (a mesh's six indices).
pub(super) fn rect(c: &Context, out: &mut Vec<ShadedVertex>, (x0, y0, x1, y1): (f32, f32, f32, f32), (u0, v0, u1, v1): (f32, f32, f32, f32), colors: [u32; 4]) {
    let corners = [((x0, y0), (u0, v0), colors[0]), ((x1, y0), (u1, v0), colors[1]), ((x1, y1), (u1, v1), colors[2]), ((x0, y1), (u0, v1), colors[3])];
    for i in [0, 1, 2, 0, 2, 3] {
        let (p, t, k) = corners[i];
        out.push(vertex(c, p, t, k));
    }
}

/// A frame like an egui program's home screen into a `w` x `h` window:
/// a background, cards with feathered (1-pixel, alpha fading) edges, rows
/// of glyphs, and an image whose coordinates run past the texture's edge
/// (for the wrap modes), as meshes each with its own scissor rectangle.
/// The meshes' vertices and their scissors (x, y from the bottom, w, h).
pub(super) fn egui_frame(c: &Context, w: u32, h: u32, glyphs: usize) -> Vec<(Vec<ShadedVertex>, [i32; 4])> {
    let (wf, hf) = (w as f32, h as f32);
    let white = (0.0, 0.0, 0.0, 0.0);
    let mut meshes = Vec::new();
    // The background panel.
    let mut m = Vec::new();
    rect(c, &mut m, (0.0, 0.0, wf, hf), white, [0xFF1B_1B1B; 4]);
    meshes.push((m, [0, 0, w as i32, h as i32]));
    // Cards: their fill, then a feathered ring a pixel wide around them.
    let mut m = Vec::new();
    for k in 0..6 {
        let (x0, y0) = (40.0 + (k % 3) as f32 * (wf - 80.0) / 3.0, 80.0 + (k / 3) as f32 * 200.0 + 0.37);
        let (x1, y1) = (x0 + (wf - 80.0) / 3.0 - 24.5, y0 + 170.25);
        rect(c, &mut m, (x0, y0, x1, y1), white, [0xFF30_2A28 + k; 4]);
        let ring = [0xFF50_4A48, 0xFF50_4A48, 0, 0];
        for (a, b) in [((x0, y0), (x1, y0)), ((x1, y0), (x1, y1)), ((x1, y1), (x0, y1)), ((x0, y1), (x0, y0))] {
            // A sliver from the edge outwards, its outer side clear.
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = (dx * dx + dy * dy).sqrt();
            let (nx, ny) = (dy / len, -dx / len);
            let q = [(a, ring[0]), (b, ring[1]), ((b.0 + nx, b.1 + ny), ring[2]), ((a.0 + nx, a.1 + ny), ring[3])];
            for i in [0, 1, 2, 0, 2, 3] {
                m.push(vertex(c, q[i].0, (0.0, 0.0), q[i].1));
            }
        }
    }
    meshes.push((m, [0, 0, w as i32, h as i32]));
    // Text: rows of 7 x 13 glyphs in a scissored panel.
    let mut m = Vec::new();
    let per_row = ((wf - 60.0) / 7.5) as usize;
    for g in 0..glyphs {
        let (x, y) = (30.0 + (g % per_row) as f32 * 7.5 + 0.25, 40.0 + (g / per_row) as f32 * 16.0 + 0.6);
        let (u, v) = ((g * 7 % 240) as f32 / 256.0, (g * 13 % 112) as f32 / 128.0);
        rect(c, &mut m, (x, y, x + 7.0, y + 13.0), (u, v, u + 7.0 / 256.0, v + 13.0 / 128.0), [0xFFE0_E0E0; 4]);
    }
    meshes.push((m, [20, 20, w as i32 - 40, h as i32 - 60]));
    // An image, tinted half transparent, its coordinates from -1.3 to 2.2.
    let mut m = Vec::new();
    rect(c, &mut m, (wf * 0.55, hf * 0.5, wf * 0.95, hf * 0.9), (-1.3, -0.7, 2.2, 1.9), [0x80FF_C080, 0x8080_FFC0, 0x80C0_80FF, 0xFFFF_FFFF]);
    meshes.push((m, [0, 0, w as i32, h as i32]));
    meshes
}

/// Draw `meshes` into `c` as wgpu does: each mesh with its scissor.
pub(super) fn draw_frame(c: &mut Context, meshes: &[(Vec<ShadedVertex>, [i32; 4])]) {
    c.command(Cmd::Enable(GL_SCISSOR_TEST, true));
    for (vertices, scissor) in meshes {
        c.command(Cmd::Scissor(*scissor));
        c.draw_program(GL_TRIANGLES, vertices);
    }
}

/// egui's frame drawn into a `w` x `h` window: through the interpreter a
/// fragment at a time (as before #2054), or the way draws go now.
pub(super) fn egui_picture(fs: &str, s: Settings, w: u32, h: u32, glyphs: usize, before: bool) -> Vec<u32> {
    FRAGMENT_AT_A_TIME.with(|f| f.set(before));
    let mut c = egui_context(w, h, fs, before, s);
    let meshes = egui_frame(&c, w, h, glyphs);
    draw_frame(&mut c, &meshes);
    FRAGMENT_AT_A_TIME.with(|f| f.set(false));
    c.color
}

/// The pixels of two pictures that differ.
fn differ(a: &[u32], b: &[u32]) -> usize {
    a.iter().zip(b).filter(|(x, y)| x != y).count()
}

#[test]
fn eguis_shaders_run_a_quad_at_a_time() {
    // naga makes each WGSL function a GLSL one: subroutines (#2054).
    for fs in [EGUI_FS.to_string(), egui_linear_fs()] {
        let p = program(EGUI_VS, &fs);
        let shader = &p.linked.as_ref().unwrap().fragment.as_ref().unwrap().shader;
        assert!(shader.program.instructions.iter().any(|i| i.opcode == crate::win32::d3d11::dxbc::op::CALL));
        assert!(shader.runs_quads());
    }
}

#[test]
fn eguis_draws_run_straight_and_draw_as_the_quads_runs_did() {
    // #2202: the uniforms decide every branch of egui's shader, so each
    // draw's quads run straight; the picture is the one the quads' runs
    // drew, for each of its settings.
    use super::shading::{NO_STRAIGHT, STRAIGHT_DRAWS};
    let (w, h) = (96, 72);
    let mut settings: Vec<Settings> = [true, false].map(|dithering| Settings { dithering, ..Settings::default() }).to_vec();
    settings.extend((0..6).map(|flags| Settings { predictable: Some(flags), ..Settings::default() }));
    settings.extend([(0x2600, 0x812F), (0x2601, 0x2901), (0x2601, 0x8370)].map(|(filter, wrap)| Settings { filter, wrap, ..Settings::default() }));
    for fs in [EGUI_FS.to_string(), egui_linear_fs()] {
        for &s in &settings {
            STRAIGHT_DRAWS.with(|n| n.set(0));
            let straight = egui_picture(&fs, s, w, h, 60, false);
            assert_eq!(STRAIGHT_DRAWS.with(core::cell::Cell::get), 4, "{s:?}: the frame's four draws");
            NO_STRAIGHT.with(|n| n.set(true));
            let quads = egui_picture(&fs, s, w, h, 60, false);
            NO_STRAIGHT.with(|n| n.set(false));
            assert_eq!(STRAIGHT_DRAWS.with(core::cell::Cell::get), 4, "{s:?}");
            assert_eq!(differ(&straight, &quads), 0, "{s:?}");
        }
    }
}

#[test]
fn vertices_four_at_a_time_come_out_as_one_by_one() {
    // #2202: the vertex stage's four lanes against a run a vertex, bit
    // for bit: egui's shader, one whose flow each vertex decides (its
    // lanes part), and one whose loop runs away for some vertices only
    // (they alone get zeros), for counts that fill the last four or not.
    use super::shading::lanes::VERTICES;
    let parts = "#version 330
        layout(location = 0) in vec2 a_pos;
        layout(location = 1) in vec2 a_tc;
        layout(location = 2) in uint a_color;
        out vec4 v;
        void main() {
            float s = 0.0;
            for (int i = 0; i < gl_VertexID % 5; i++) { s += a_pos.x / float(i + 1); }
            if (a_pos.y > 20.0) { v = vec4(s, sqrt(-a_tc.x), a_tc.y / 0.0, 1.0); } else { v = vec4(a_color & 255u) * s; }
            gl_Position = vec4(a_pos / 48.0 - 1.0, s * 0.01, 1.0 + a_tc.x);
        }";
    let runs_away = "#version 330
        layout(location = 0) in vec2 a_pos;
        out vec4 v;
        void main() {
            float s = 0.0;
            while (gl_VertexID % 7 == 3) { s += 1.0; }
            v = vec4(s, a_pos, 1.0);
            gl_Position = vec4(a_pos, 0.0, 1.0);
        }";
    let plain_fs = "#version 330
        in vec4 v;
        out vec4 colour;
        void main() { colour = v; }";
    for (vs, fs) in [(EGUI_VS, EGUI_FS), (parts, plain_fs), (runs_away, plain_fs)] {
        // (A run away takes millions of steps: one draw of it.)
        let counts: &[u32] = if vs == runs_away { &[5] } else { &[1, 2, 3, 5, 23, 24, 30, 63] };
        for &count in counts {
            let mut c = egui_context(96, 72, EGUI_FS, false, Settings::default());
            if vs != EGUI_VS {
                let name = c.program;
                c.objects.programs.insert(name, program(vs, fs));
            }
            let vertices: Vec<ShadedVertex> = (0..count)
                .map(|i| {
                    let special = [0.0, -0.0, f32::NAN, f32::from_bits(1), f32::INFINITY, 7.25];
                    let at = i as f32;
                    ShadedVertex { id: i, ..vertex(&c, (at * 3.7, 72.0 - at * 1.3), (special[i as usize % 6], at / 9.0), 0x8040_2010u32.wrapping_mul(i + 1)) }
                })
                .collect();
            let mut stage = |one_by_one: bool| {
                FRAGMENT_AT_A_TIME.with(|f| f.set(one_by_one));
                VERTICES.with(|n| n.set(0));
                let pass = c.begin_program(GL_TRIANGLES, &vertices).expect("a program");
                FRAGMENT_AT_A_TIME.with(|f| f.set(false));
                let bits: Vec<(Vec<u32>, Vec<u32>)> =
                    pass.vertices().iter().map(|v| (v.position.iter().map(|x| x.to_bits()).collect(), v.values.iter().map(|x| x.to_bits()).collect())).collect();
                pass.finish(&mut c);
                (bits, VERTICES.with(core::cell::Cell::get))
            };
            let (alone, none) = stage(true);
            let (together, four) = stage(false);
            assert_eq!(none, 0);
            assert_eq!(alone.len(), count as usize);
            assert_eq!(together, alone, "{count} vertices");
            if vs != runs_away {
                assert_eq!(four, if count > 1 { count } else { 0 }, "{count} vertices");
            }
        }
    }
}

#[test]
fn eguis_fragment_shader_leaves_its_copies_out() {
    // Most of what a quad ran of it were the compiler's copies.
    let p = program(EGUI_VS, EGUI_FS);
    let shader = &p.linked.as_ref().unwrap().fragment.as_ref().unwrap().shader;
    let (all, planned, left_out) = (shader.program.instructions.len(), shader.planned_instructions(), shader.copies_left_out());
    eprintln!("{all} instructions, {planned} planned, {left_out} copies left out");
    assert!(planned * 4 > all * 3, "{planned} of {all} planned");
    // FigCraft 0.21.0's: 252 instructions, 201 planned, 36 copies left out.
    assert!(left_out >= 30, "{left_out} copies left out");
}

#[test]
fn eguis_frame_draws_as_it_did_through_the_interpreter() {
    let (w, h) = (160, 120);
    for fs in [EGUI_FS.to_string(), egui_linear_fs()] {
        let mut pictures = Vec::new();
        for dithering in [true, false] {
            let s = Settings { dithering, ..Settings::default() };
            let now = egui_picture(&fs, s, w, h, 300, false);
            let before = egui_picture(&fs, s, w, h, 300, true);
            let drawn = now.iter().filter(|&&p| p != 0).count();
            assert!(drawn > 15_000, "{drawn} pixels drawn");
            assert_eq!(differ(&now, &before), 0, "{s:?}");
            pictures.push(now);
        }
        assert!(differ(&pictures[0], &pictures[1]) > 1000, "dithering changed nothing");
    }
}

#[test]
fn eguis_own_filtering_and_wrap_modes_draw_as_before() {
    // `predictable_texture_filtering`: texelFetch, integer wrap maths
    // (`%` of negative coordinates, min, max) in nested functions with
    // early returns; nearest and linear, each wrap mode.
    let (w, h) = (96, 72);
    let mut pictures = Vec::new();
    for flags in [0, 1, 2, 3, 4, 5] {
        let s = Settings { predictable: Some(flags), ..Settings::default() };
        let now = egui_picture(EGUI_FS, s, w, h, 60, false);
        let before = egui_picture(EGUI_FS, s, w, h, 60, true);
        assert_eq!(differ(&now, &before), 0, "{s:?}");
        pictures.push(now);
    }
    // The flags took: nearest against linear, each wrap mode its own.
    for (a, b) in [(0, 1), (0, 2), (2, 4), (1, 3)] {
        assert!(differ(&pictures[a], &pictures[b]) > 50, "flags {a} and {b} drew alike");
    }
}

#[test]
fn eguis_frame_with_each_sampler_draws_as_before() {
    let (w, h) = (96, 72);
    for (filter, wrap) in [(0x2600, 0x812F), (0x2601, 0x2901), (0x2600, 0x8370), (0x2601, 0x8370)] {
        let s = Settings { filter, wrap, ..Settings::default() };
        let now = egui_picture(EGUI_FS, s, w, h, 60, false);
        let before = egui_picture(EGUI_FS, s, w, h, 60, true);
        assert_eq!(differ(&now, &before), 0, "{s:?}");
    }
}

/// egui's frame at FigCraft's window size, now and as before
/// (`cargo test --profile profiling gl_egui_bench -- --ignored
/// --nocapture`; OTW_TRACE_GL_FRAMES=1 for the breakdown).
#[test]
#[ignore = "a benchmark: `cargo test --profile profiling gl_egui_bench -- --ignored --nocapture`"]
fn gl_egui_bench() {
    let (w, h) = (1024, 652);
    // (name, program, settings, as before #2054): each the fastest of
    // its frames, the frames taken in turns (the host's other work and
    // clock changes spread over all of them alike).
    let mut variants: Vec<(String, String, Settings, bool)> = Vec::new();
    for (name, fs) in [("gamma framebuffer", EGUI_FS.to_string()), ("linear framebuffer", egui_linear_fs())] {
        variants.push((format!("{name}, before"), fs.clone(), Settings::default(), true));
        variants.push((format!("{name}, now"), fs, Settings::default(), false));
    }
    variants.push(("gamma, not dithered".into(), EGUI_FS.to_string(), Settings { dithering: false, ..Settings::default() }, false));
    variants.push(("gamma, own filtering".into(), EGUI_FS.to_string(), Settings { predictable: Some(0), ..Settings::default() }, false));
    let mut best: Vec<Option<(f64, String, Vec<u32>)>> = vec![None; variants.len()];
    for round in 0..5 {
        for (k, (_, fs, settings, before)) in variants.iter().enumerate() {
            if *before && round > 0 {
                continue;
            }
            FRAGMENT_AT_A_TIME.with(|f| f.set(*before));
            let mut c = egui_context(w, h, fs, *before, *settings);
            let meshes = egui_frame(&c, w, h, 3000);
            let _ = super::profile::take();
            let started = std::time::Instant::now();
            draw_frame(&mut c, &meshes);
            let ms = started.elapsed().as_secs_f64() * 1e3;
            FRAGMENT_AT_A_TIME.with(|f| f.set(false));
            let line = super::profile::take();
            if best[k].as_ref().is_none_or(|b| ms < b.0) {
                best[k] = Some((ms, line, c.color.clone()));
            }
        }
    }
    for (k, (name, ..)) in variants.iter().enumerate() {
        let (ms, line, picture) = best[k].as_ref().unwrap();
        let same = k % 2 == 1 && k < 4 && best[k - 1].as_ref().is_some_and(|b| &b.2 == picture);
        eprintln!("{name:28} {ms:7.1} ms{}{line}", if same { " (the same picture as before)" } else { "" });
    }
}
