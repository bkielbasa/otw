//! The fixed function's per-fragment operations and texturing past one
//! unit (#154): stencil, fog, texture coordinate generation, the
//! accumulation buffer, stipples, logical operations, glCopyPixels with
//! zoom and transfer, and gl_Fog in shaders.

use super::context::*;
use super::fixed::{Fog, Stencil, TexUnit};
use super::objects::{Attachment, ProgramObject, ShaderObject, GL_FRAGMENT_SHADER, GL_VERTEX_SHADER};

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const WHITE: [f32; 4] = [1.0; 4];

const GL_STENCIL_TEST: u32 = 0x0B90;
const GL_ALWAYS: u32 = 0x0207;
const GL_EQUAL: u32 = 0x0202;
const GL_KEEP: u32 = 0x1E00;
const GL_REPLACE_OP: u32 = 0x1E01;
const GL_FRONT_AND_BACK_FACES: u32 = 0x0408;

/// A context with a 2D projection of [0, w] x [0, h] (y up) and depth
/// [-10, 10] (eye z as given).
fn context(w: u32, h: u32) -> Context {
    let mut c = Context::new(w, h);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(ortho(0.0, w as f64, 0.0, h as f64, -10.0, 10.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c
}

fn quad_at(c: &mut Context, x0: f32, y0: f32, x1: f32, y1: f32, z: f32, color: [f32; 4]) {
    c.command(Cmd::Color(color));
    c.command(Cmd::Begin(GL_QUADS));
    for (i, (x, y)) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].into_iter().enumerate() {
        let (s, t) = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)][i];
        c.command(Cmd::TexCoord([s, t, 0.0, 1.0]));
        c.command(Cmd::MultiTexCoord(1, [s, t, 0.0, 1.0]));
        c.command(Cmd::Vertex([x, y, z, 1.0]));
    }
    c.command(Cmd::End);
}

fn quad(c: &mut Context, x0: f32, y0: f32, x1: f32, y1: f32, color: [f32; 4]) {
    quad_at(c, x0, y0, x1, y1, 0.0, color);
}

fn rgb(c: &Context, x: i32, y: i32) -> [u8; 3] {
    let p = c.read(x, y).unwrap();
    [p[0], p[1], p[2]].map(|v| (v * 255.0 + 0.5) as u8)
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

fn nearest_texture(c: &mut Context, name: u32, w: u32, h: u32, texels: Vec<u32>) {
    c.command(Cmd::BindTexture(name));
    c.command(Cmd::TexParameter(0x2801, [0x2600 as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexParameter(0x2800, [0x2600 as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexImage(0, w, h, texels));
}

#[test]
fn the_stencil_test_keeps_a_second_draw_where_the_first_marked() {
    let mut c = context(8, 4);
    c.command(Cmd::ClearStencil(0));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_STENCIL_BUFFER_BIT));
    c.command(Cmd::Enable(GL_STENCIL_TEST, true));
    // The left half marks 1 where it draws.
    c.command(Cmd::StencilFunc(GL_FRONT_AND_BACK_FACES, GL_ALWAYS, 1, 0xFF));
    c.command(Cmd::StencilOp(GL_FRONT_AND_BACK_FACES, GL_KEEP, GL_KEEP, GL_REPLACE_OP));
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, RED);
    // Blue over everything, only where the stencil is 1.
    c.command(Cmd::StencilFunc(GL_FRONT_AND_BACK_FACES, GL_EQUAL, 1, 0xFF));
    c.command(Cmd::StencilOp(GL_FRONT_AND_BACK_FACES, GL_KEEP, GL_KEEP, GL_KEEP));
    quad(&mut c, 0.0, 0.0, 8.0, 4.0, BLUE);
    assert_eq!(rgb(&c, 1, 1), [0, 0, 255]);
    assert_eq!(rgb(&c, 6, 1), [0, 0, 0]);
    // The stencil buffer holds 1 on the left, 0 on the right (top row
    // first, as the colour).
    assert_eq!(c.stencil[0], 1);
    assert_eq!(c.stencil[7], 0);
}

#[test]
fn stencil_operations_count_wrap_and_respect_the_write_mask() {
    let mut s = Stencil::default();
    s.ops[0] = [0x1E02, 0x8508, 0x150A]; // INCR, DECR_WRAP, INVERT
    s.reference[0] = 5;
    assert_eq!(s.update(true, 0, 255), 255, "INCR saturates");
    assert_eq!(s.update(true, 1, 0), 255, "DECR_WRAP wraps");
    assert_eq!(s.update(true, 2, 0x0F), 0xF0);
    s.write_mask[0] = 0x0F;
    assert_eq!(s.update(true, 2, 0x0F), 0x00, "only the low bits change");
    // Back faces have their own state.
    s.func[1] = 0x0200; // NEVER
    assert!(s.test(true, 0));
    assert!(!s.test(false, 0));
    // LESS: the reference less than the stored value, both masked.
    s.func[0] = 0x0201;
    s.value_mask[0] = 0x0F;
    assert!(s.test(true, 0x16)); // 5 < 6
    assert!(!s.test(true, 0x15));
}

#[test]
fn separate_stencil_state_sets_one_face() {
    let mut c = context(2, 2);
    c.command(Cmd::StencilFunc(0x0405, 0x0201, 3, 0x7F)); // GL_BACK
    c.command(Cmd::StencilOp(0x0404, 0, 0x1E01, 0x1E02)); // GL_FRONT
    c.command(Cmd::StencilMask(0x0405, 0x0F));
    assert_eq!(c.stencil_state.func, [GL_ALWAYS, 0x0201]);
    assert_eq!(c.stencil_state.reference, [0, 3]);
    assert_eq!(c.stencil_state.ops[0], [0, 0x1E01, 0x1E02]);
    assert_eq!(c.stencil_state.ops[1], [GL_KEEP; 3]);
    assert_eq!(c.stencil_state.write_mask, [u32::MAX, 0x0F]);
}

#[test]
fn buffers_larger_than_may_be_made_are_refused() {
    // #351: a renderbuffer of 16384 x 16384 at the most samples, and a window
    // resized to 64 Ki a side.
    let mut c = context(4, 4);
    c.renderbuffer = 2;
    c.renderbuffer_storage_multisample(super::textures::MAX_SAMPLES, 0x8058, 16384, 16384);
    assert_eq!(c.error, 0x0505); // GL_OUT_OF_MEMORY
    assert!(c.objects.renderbuffers.get(&2).is_none_or(|rb| rb.color.is_empty()));
    c.resize(0x1_0000, 0x1_0000);
    assert_eq!((c.width, c.height, c.color.len()), (4, 4, 16));
    c.resize(8, 2);
    assert_eq!((c.width, c.height, c.color.len()), (8, 2, 16));
}

#[test]
fn a_depth_stencil_renderbuffer_keeps_its_stencil_between_binds() {
    let mut c = context(4, 4);
    c.renderbuffer = 2;
    c.renderbuffer_storage(0x88F0, 4, 4); // GL_DEPTH24_STENCIL8
    c.renderbuffer = 3;
    c.renderbuffer_storage(0x8058, 4, 4); // GL_RGBA8
    c.attach(1, 0x8CE0, Attachment::Renderbuffer(3));
    c.attach(1, 0x821A, Attachment::Renderbuffer(2)); // GL_DEPTH_STENCIL_ATTACHMENT
    c.bind_draw_framebuffer(1);
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_STENCIL_BUFFER_BIT));
    c.command(Cmd::Enable(GL_STENCIL_TEST, true));
    c.command(Cmd::StencilFunc(GL_FRONT_AND_BACK_FACES, GL_ALWAYS, 7, 0xFF));
    c.command(Cmd::StencilOp(GL_FRONT_AND_BACK_FACES, GL_KEEP, GL_KEEP, GL_REPLACE_OP));
    quad(&mut c, 0.0, 0.0, 2.0, 4.0, RED);
    c.bind_draw_framebuffer(0);
    let rb = &c.objects.renderbuffers[&2];
    assert_eq!(rb.stencil.iter().filter(|&&s| s == 7).count(), 8);
    // The window's stencil is its own.
    assert!(c.stencil.iter().all(|&s| s == 0));
    c.bind_draw_framebuffer(1);
    c.command(Cmd::StencilFunc(GL_FRONT_AND_BACK_FACES, GL_EQUAL, 7, 0xFF));
    c.command(Cmd::StencilOp(GL_FRONT_AND_BACK_FACES, GL_KEEP, GL_KEEP, GL_KEEP));
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, BLUE);
    assert_eq!(rgb(&c, 0, 0), [0, 0, 255]);
    assert_eq!(rgb(&c, 3, 0), [0, 0, 0]);
}

#[test]
fn stencil_fails_before_the_depth_test_and_counts_depth_failures() {
    let mut c = context(2, 2);
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT | GL_STENCIL_BUFFER_BIT));
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    quad_at(&mut c, 0.0, 0.0, 2.0, 2.0, 5.0, RED); // near (eye z 5: window depth 0.25)
    c.command(Cmd::Enable(GL_STENCIL_TEST, true));
    // A farther quad: it fails the depth test, which counts 2 (REPLACE).
    c.command(Cmd::StencilFunc(GL_FRONT_AND_BACK_FACES, GL_ALWAYS, 2, 0xFF));
    c.command(Cmd::StencilOp(GL_FRONT_AND_BACK_FACES, GL_KEEP, GL_REPLACE_OP, GL_KEEP));
    quad_at(&mut c, 0.0, 0.0, 2.0, 2.0, -5.0, BLUE);
    assert_eq!(rgb(&c, 0, 0), [255, 0, 0]);
    assert!(c.stencil.iter().all(|&s| s == 2));
}

#[test]
fn linear_fog_mixes_the_fog_colour_by_eye_distance() {
    let mut c = context(4, 4);
    c.command(Cmd::Enable(GL_FOG, true));
    c.command(Cmd::Fog(0x0B65, [0x2601 as f32, 0.0, 0.0, 0.0])); // GL_FOG_MODE: GL_LINEAR
    c.command(Cmd::Fog(0x0B63, [0.0; 4])); // start
    c.command(Cmd::Fog(0x0B64, [10.0, 0.0, 0.0, 0.0])); // end
    c.command(Cmd::Fog(0x0B66, WHITE)); // colour
    // Eye z -5: halfway.
    quad_at(&mut c, 0.0, 0.0, 4.0, 4.0, -5.0, RED);
    assert_eq!(rgb(&c, 1, 1), [255, 128, 128]);
}

#[test]
fn fog_can_take_the_fog_coordinate() {
    let mut c = context(4, 4);
    c.command(Cmd::Enable(GL_FOG, true));
    c.command(Cmd::Fog(0x0B65, [0x2601 as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::Fog(0x0B64, [4.0, 0.0, 0.0, 0.0]));
    c.command(Cmd::Fog(0x0B66, BLUE));
    c.command(Cmd::Fog(0x8450, [0x8451 as f32, 0.0, 0.0, 0.0])); // GL_FOG_COORD_SRC: GL_FOG_COORD
    c.command(Cmd::FogCoord(4.0)); // all fog
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, RED);
    assert_eq!(rgb(&c, 1, 1), [0, 0, 255]);
}

#[test]
fn exponential_fog_factors() {
    let fog = Fog { mode: 0x0800, density: 0.5, ..Fog::default() }; // GL_EXP
    assert!((fog.factor(2.0) - (-1.0f32).exp()).abs() < 1e-6);
    let fog = Fog { mode: 0x0801, density: 0.5, ..Fog::default() }; // GL_EXP2
    assert!((fog.factor(2.0) - (-1.0f32).exp()).abs() < 1e-6);
    assert!((fog.factor(4.0) - (-4.0f32).exp()).abs() < 1e-6);
    // Alpha stays.
    assert_eq!(fog.apply([1.0, 1.0, 1.0, 0.25], 1000.0), [0.0, 0.0, 0.0, 0.25]);
}

#[test]
fn shaders_read_the_fog_parameters_from_gl_fog() {
    let mut c = context(2, 2);
    c.command(Cmd::Fog(0x0B66, [0.5, 1.0, 0.25, 1.0]));
    c.command(Cmd::Fog(0x0B63, [1.0, 0.0, 0.0, 0.0]));
    c.command(Cmd::Fog(0x0B64, [3.0, 0.0, 0.0, 0.0]));
    use_program(&mut c, "", "void main() { gl_FragColor = vec4(gl_Fog.color.rgb * gl_Fog.scale, 1.0); }");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0, RED);
    assert_eq!(rgb(&c, 0, 0), [64, 128, 32]);
}

#[test]
fn object_linear_texgen_makes_coordinates_from_positions() {
    let mut c = context(8, 2);
    // Red on the left texel, blue on the right.
    nearest_texture(&mut c, 1, 2, 1, vec![0xFFFF_0000, 0xFF00_00FF]);
    c.command(Cmd::Enable(GL_TEXTURE_2D, true));
    c.command(Cmd::TexEnv(GL_TEXTURE_ENV_MODE, [GL_REPLACE as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::Enable(0x0C60, true)); // GL_TEXTURE_GEN_S
    c.command(Cmd::TexGen(0x2000, 0x2500, [0x2401 as f32, 0.0, 0.0, 0.0])); // S: OBJECT_LINEAR
    c.command(Cmd::TexGen(0x2000, 0x2501, [1.0 / 8.0, 0.0, 0.0, 0.0])); // s = x / 8
    // Texture coordinates given all 0: generated ones win.
    c.command(Cmd::Color(WHITE));
    c.command(Cmd::TexCoord([0.0, 0.0, 0.0, 1.0]));
    c.command(Cmd::Begin(GL_QUADS));
    for (x, y) in [(0.0, 0.0), (8.0, 0.0), (8.0, 2.0), (0.0, 2.0)] {
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
    assert_eq!(rgb(&c, 1, 0), [255, 0, 0]);
    assert_eq!(rgb(&c, 6, 0), [0, 0, 255]);
}

#[test]
fn eye_planes_are_taken_in_the_eye_space_of_their_time() {
    let mut c = context(2, 2);
    c.command(Cmd::MultMatrix(translate(10.0, 0.0, 0.0)));
    c.command(Cmd::TexGen(0x2000, 0x2502, [1.0, 0.0, 0.0, 0.0])); // GL_EYE_PLANE
    // The plane times the inverse modelview: x - 10.
    assert_eq!(c.texgen[0].eye_plane, [1.0, 0.0, 0.0, -10.0]);
}

#[test]
fn sphere_maps_face_on_land_in_the_middle() {
    let mut unit = TexUnit::default();
    unit.caps[5] = true;
    unit.caps[6] = true;
    unit.texgen[0].mode = 0x2402;
    unit.texgen[1].mode = 0x2402;
    let t = unit.generate([0.0, 0.0, 0.0, 1.0], [0.0; 4], [0.0, 0.0, -1.0, 1.0], [0.0, 0.0, 1.0]);
    assert_eq!(t, [0.5, 0.5, 0.0, 1.0]);
    // A normal tilted along x moves s.
    let n = [0.6f32, 0.0, 0.8];
    let t = unit.generate([0.0, 0.0, 0.0, 1.0], [0.0; 4], [0.0, 0.0, -1.0, 1.0], n);
    assert!(t[0] > 0.5 && (t[1] - 0.5).abs() < 1e-6, "{t:?}");
}

#[test]
fn the_accumulation_buffer_loads_accumulates_and_returns() {
    let mut c = context(2, 2);
    c.command(Cmd::ClearColor(RED));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.command(Cmd::Accum(0x0101, 0.5)); // GL_LOAD
    c.command(Cmd::ClearColor(BLUE));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.command(Cmd::Accum(0x0100, 0.5)); // GL_ACCUM
    c.command(Cmd::Accum(0x0102, 1.0)); // GL_RETURN
    assert_eq!(rgb(&c, 0, 0), [128, 0, 128]);
    // MULT and ADD, then a clear to glClearAccum's value.
    c.command(Cmd::Accum(0x0103, 2.0)); // GL_MULT: (1, 0, 1)
    c.command(Cmd::Accum(0x0104, -0.5)); // GL_ADD: (0.5, -0.5, 0.5)
    c.command(Cmd::Accum(0x0102, 1.0));
    assert_eq!(rgb(&c, 0, 0), [128, 0, 128]);
    c.command(Cmd::ClearAccum([0.0, 1.0, 0.0, 1.0]));
    c.command(Cmd::Clear(0x0200)); // GL_ACCUM_BUFFER_BIT
    c.command(Cmd::Accum(0x0102, 1.0));
    assert_eq!(rgb(&c, 1, 1), [0, 255, 0]);
}

#[test]
fn a_line_stipple_leaves_out_its_zero_bits() {
    let mut c = context(16, 1);
    c.command(Cmd::Enable(0x0B24, true)); // GL_LINE_STIPPLE
    c.command(Cmd::LineStipple(2, 0x00F0));
    c.command(Cmd::Color(WHITE));
    c.command(Cmd::Begin(GL_LINES));
    c.command(Cmd::Vertex([0.0, 0.5, 0.0, 1.0]));
    c.command(Cmd::Vertex([16.0, 0.5, 0.0, 1.0]));
    c.command(Cmd::End);
    // Each bit twice: pixels 8-15 drawn (bits 4-7), 0-7 not.
    let lit: Vec<bool> = (0..16).map(|x| rgb(&c, x, 0) == [255; 3]).collect();
    assert_eq!(lit, (0..16).map(|x| x >= 8).collect::<Vec<_>>());
}

#[test]
fn a_polygon_stipple_masks_window_pixels() {
    let mut c = context(4, 2);
    c.command(Cmd::Enable(0x0B42, true)); // GL_POLYGON_STIPPLE
    // Rows from the bottom: 1010..., 0101...
    let rows = (0..32).map(|r| if r % 2 == 0 { 0xAAAA_AAAA } else { 0x5555_5555 }).collect();
    c.command(Cmd::PolygonStipple(rows));
    quad(&mut c, 0.0, 0.0, 4.0, 2.0, WHITE);
    assert_eq!(rgb(&c, 0, 0), [255; 3]);
    assert_eq!(rgb(&c, 1, 0), [0; 3]);
    assert_eq!(rgb(&c, 0, 1), [0; 3]);
    assert_eq!(rgb(&c, 1, 1), [255; 3]);
}

#[test]
fn a_logical_operation_replaces_blending() {
    let mut c = context(2, 2);
    c.command(Cmd::ClearColor([1.0, 0.0, 1.0, 1.0]));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.command(Cmd::Enable(0x0BF2, true)); // GL_COLOR_LOGIC_OP
    c.command(Cmd::LogicOp(0x1506)); // GL_XOR
    quad(&mut c, 0.0, 0.0, 2.0, 2.0, WHITE);
    assert_eq!(rgb(&c, 0, 0), [0, 255, 0]);
    assert_eq!(super::fixed::logic_op(0x150C, 0x0F, 0), !0x0F); // GL_COPY_INVERTED
}

#[test]
fn copy_pixels_zooms_and_scales_what_it_copies() {
    let mut c = context(8, 8);
    quad(&mut c, 0.0, 0.0, 2.0, 2.0, RED);
    c.command(Cmd::WindowPos([4.0, 4.0, 0.0]));
    c.command(Cmd::PixelZoom(2.0, 2.0));
    c.command(Cmd::PixelTransfer(0x0D14, 0.5)); // GL_RED_SCALE
    c.command(Cmd::CopyPixels(0, 0, 2, 2, 0x1800));
    for (x, y) in [(4, 4), (7, 7), (5, 6)] {
        assert_eq!(rgb(&c, x, y), [128, 0, 0], "({x}, {y})");
    }
    assert_eq!(rgb(&c, 3, 4), [0, 0, 0]);
    assert_eq!(rgb(&c, 1, 1), [255, 0, 0], "the source stays");
}

#[test]
fn a_second_texture_unit_modulates_the_first() {
    let mut c = context(2, 2);
    nearest_texture(&mut c, 1, 1, 1, vec![0xFFFF_80FF]); // (1, 0.5, 1)
    c.command(Cmd::Enable(GL_TEXTURE_2D, true));
    c.command(Cmd::ActiveTexture(0x84C1));
    nearest_texture(&mut c, 2, 1, 1, vec![0xFF80_FFFF]); // (0.5, 1, 1)
    c.command(Cmd::Enable(GL_TEXTURE_2D, true));
    c.command(Cmd::ActiveTexture(0x84C0));
    quad(&mut c, 0.0, 0.0, 2.0, 2.0, WHITE);
    assert_eq!(rgb(&c, 0, 0), [128, 128, 255]);
    // Unit 1 off: unit 0 alone.
    c.command(Cmd::ActiveTexture(0x84C1));
    c.command(Cmd::Enable(GL_TEXTURE_2D, false));
    c.command(Cmd::ActiveTexture(0x84C0));
    quad(&mut c, 0.0, 0.0, 2.0, 2.0, WHITE);
    assert_eq!(rgb(&c, 0, 0), [255, 128, 255]);
}

#[test]
fn each_unit_reads_its_own_coordinates_through_its_own_matrix() {
    let mut c = context(2, 2);
    // Unit 1: red left, blue right; its matrix moves s by a half.
    c.command(Cmd::ActiveTexture(0x84C1));
    nearest_texture(&mut c, 2, 2, 1, vec![0xFFFF_0000, 0xFF00_00FF]);
    c.command(Cmd::Enable(GL_TEXTURE_2D, true));
    c.command(Cmd::TexEnv(GL_TEXTURE_ENV_MODE, [GL_REPLACE as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::MatrixMode(GL_TEXTURE));
    c.command(Cmd::MultMatrix(translate(0.5, 0.0, 0.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c.command(Cmd::ActiveTexture(0x84C0));
    // Unit 0's matrix is its own (identity).
    assert_eq!(c.texture_matrix.last(), Some(&IDENTITY));
    c.command(Cmd::Color(WHITE));
    c.command(Cmd::Begin(GL_QUADS));
    for (x, y) in [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)] {
        c.command(Cmd::MultiTexCoord(1, [0.25, 0.5, 0.0, 1.0]));
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
    // 0.25 + 0.5: the right texel.
    assert_eq!(rgb(&c, 0, 0), [0, 0, 255]);
}

#[test]
fn the_combiner_adds_the_previous_colour_and_a_texel() {
    let mut c = context(2, 2);
    nearest_texture(&mut c, 1, 1, 1, vec![0xFF40_0000]); // (0.25, 0, 0)
    c.command(Cmd::Enable(GL_TEXTURE_2D, true));
    c.command(Cmd::TexEnv(GL_TEXTURE_ENV_MODE, [0x8570 as f32, 0.0, 0.0, 0.0])); // GL_COMBINE
    c.command(Cmd::TexEnv(0x8571, [0x0104 as f32, 0.0, 0.0, 0.0])); // COMBINE_RGB: ADD
    c.command(Cmd::TexEnv(0x8581, [0x8577 as f32, 0.0, 0.0, 0.0])); // SOURCE1_RGB: PRIMARY_COLOR
    quad(&mut c, 0.0, 0.0, 2.0, 2.0, [0.5, 0.0, 0.5, 1.0]);
    assert_eq!(rgb(&c, 0, 0), [192, 0, 128]);
    // Unit 0's combiner state stays with unit 0.
    c.command(Cmd::ActiveTexture(0x84C1));
    assert_eq!(c.combine, super::fixed::Combine::default());
    c.command(Cmd::ActiveTexture(0x84C0));
    assert_eq!(c.combine.rgb, 0x0104);
}

#[test]
fn display_lists_record_the_new_state() {
    let mut c = context(4, 4);
    c.new_list(1, false);
    c.command(Cmd::Fog(0x0B66, BLUE));
    c.command(Cmd::StencilFunc(GL_FRONT_AND_BACK_FACES, GL_EQUAL, 3, 0xFF));
    c.end_list();
    assert_ne!(c.fog.color, BLUE);
    c.command(Cmd::CallList(1));
    assert_eq!(c.fog.color, BLUE);
    assert_eq!(c.stencil_state.reference, [3, 3]);
}
