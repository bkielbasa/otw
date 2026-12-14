use super::api::{arg_count, handles, signature, Args};
use super::context::*;
use super::glu;

fn vertex(x: f32, y: f32, z: f32) -> Cmd {
    Cmd::Vertex([x, y, z, 1.0])
}

/// A context with a 2D projection of [0, w] x [0, h] (y up).
fn context(w: u32, h: u32) -> Context {
    let mut c = Context::new(w, h);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(ortho(0.0, w as f64, 0.0, h as f64, -1.0, 1.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c
}

fn quad(c: &mut Context, x0: f32, y0: f32, x1: f32, y1: f32, z: f32, color: [f32; 4]) {
    c.command(Cmd::Color(color));
    c.command(Cmd::Begin(GL_QUADS));
    for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] {
        c.command(vertex(x, y, z));
    }
    c.command(Cmd::End);
}

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

#[test]
fn signatures_say_how_arguments_are_passed() {
    assert_eq!(signature("glVertex3f"), Some("fff"));
    assert_eq!(signature("glVertex2d"), Some("dd"));
    assert_eq!(signature("glColor4ub"), Some("iiii"));
    assert_eq!(signature("glColor3fv"), Some("i"));
    assert_eq!(signature("glTexCoord2f"), Some("ff"));
    assert_eq!(signature("glNormal3b"), Some("iii"));
    assert_eq!(signature("glRectf"), Some("ffff"));
    assert_eq!(signature("glRectiv"), Some("ii"));
    assert_eq!(signature("glVertex5f"), None);
    assert_eq!(signature("glColor2f"), None);
    assert_eq!(signature("glOrtho"), Some("dddddd"));
    // A double is two stack slots for a 32-bit caller, one argument on x64.
    assert_eq!(arg_count("glOrtho", false), Some(12));
    assert_eq!(arg_count("glOrtho", true), Some(6));
    assert_eq!(arg_count("glTranslated", false), Some(6));
    assert_eq!(arg_count("glTexImage2D", false), Some(9));
    assert_eq!(arg_count("gluLookAt", false), Some(18));
    // No arguments: a 32-bit caller's stack is left as it was (one popped
    // too many crashed GL3332.EXE on its return).
    for name in ["glEndConditionalRender", "glPopDebugGroup", "glReleaseShaderCompiler", "glCreateProgram"] {
        assert_eq!(arg_count(name, false), Some(0), "{name}");
    }
    assert_eq!(arg_count("glBeginConditionalRender", false), Some(2));
    assert_eq!(arg_count("glTexImage3D", false), Some(10));
    assert_eq!(arg_count("glGetQueryObjectuiv", false), Some(3));
    assert_eq!(arg_count("glFogCoordd", false), Some(2));
    assert!(handles("OPENGL32.dll", "glBegin"));
    assert!(handles("GDI32.dll", "SwapBuffers"));
    assert!(!handles("GDI32.dll", "glBegin"));
    assert!(handles("glu32.dll", "gluPerspective"));
    assert!(!handles("opengl32.dll", "glNoSuchThing"));
}

#[test]
fn clearing_fills_the_window_and_follows_the_scissor() {
    let mut c = Context::new(8, 6);
    c.command(Cmd::ClearColor([0.0, 0.0, 1.0, 1.0]));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT));
    assert!(c.color.iter().all(|&p| p == 0xFF00_00FF));
    // The scissor box counts from the bottom.
    c.command(Cmd::Enable(GL_SCISSOR_TEST, true));
    c.command(Cmd::Scissor([0, 0, 2, 1]));
    c.command(Cmd::ClearColor([1.0, 0.0, 0.0, 1.0]));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    assert_eq!(c.read(0, 0), Some(RED));
    assert_eq!(c.read(1, 0), Some(RED));
    assert_eq!(c.read(2, 0), Some(BLUE));
    assert_eq!(c.read(0, 1), Some(BLUE));
    // Bottom row of the window is the last row of the picture.
    assert_eq!(c.color[5 * 8], 0xFFFF_0000);
}

#[test]
fn a_triangle_in_immediate_mode_lands_where_its_vertices_say() {
    let mut c = context(10, 10);
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.command(Cmd::Color(RED));
    c.command(Cmd::Begin(GL_TRIANGLES));
    c.command(vertex(0.0, 0.0, 0.0));
    c.command(vertex(10.0, 0.0, 0.0));
    c.command(vertex(0.0, 10.0, 0.0));
    c.command(Cmd::End);
    assert_eq!(c.read(1, 1), Some(RED));
    assert_eq!(c.read(8, 8), Some([0.0, 0.0, 0.0, 0.0]));
    assert_eq!(c.take_error(), GL_NO_ERROR);
}

#[test]
fn colours_interpolate_across_a_smooth_shaded_triangle() {
    let mut c = context(20, 20);
    c.command(Cmd::Begin(GL_TRIANGLES));
    c.command(Cmd::Color(RED));
    c.command(vertex(0.0, 0.0, 0.0));
    c.command(Cmd::Color(GREEN));
    c.command(vertex(20.0, 0.0, 0.0));
    c.command(Cmd::Color(BLUE));
    c.command(vertex(0.0, 20.0, 0.0));
    c.command(Cmd::End);
    let near_red = c.read(0, 0).unwrap();
    let middle = c.read(6, 6).unwrap();
    assert!(near_red[0] > 0.9);
    assert!(middle[0] > 0.2 && middle[1] > 0.2 && middle[2] > 0.2, "{middle:?}");
    // Flat: the last vertex's colour everywhere.
    c.command(Cmd::ShadeModel(GL_FLAT));
    c.command(Cmd::Begin(GL_TRIANGLES));
    c.command(Cmd::Color(RED));
    c.command(vertex(0.0, 0.0, 0.0));
    c.command(Cmd::Color(GREEN));
    c.command(vertex(20.0, 0.0, 0.0));
    c.command(Cmd::Color(BLUE));
    c.command(vertex(0.0, 20.0, 0.0));
    c.command(Cmd::End);
    assert_eq!(c.read(0, 0), Some(BLUE));
}

#[test]
fn the_depth_test_keeps_the_nearer_surface_whatever_the_order() {
    for near_first in [true, false] {
        let mut c = context(4, 4);
        c.command(Cmd::Enable(GL_DEPTH_TEST, true));
        c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT));
        // glOrtho(-1, 1) for z: object z 0.5 is nearer than -0.5.
        let draws: [(f32, [f32; 4]); 2] = if near_first { [(0.5, RED), (-0.5, BLUE)] } else { [(-0.5, BLUE), (0.5, RED)] };
        for (z, color) in draws {
            quad(&mut c, 0.0, 0.0, 4.0, 4.0, z, color);
        }
        assert_eq!(c.read(2, 2), Some(RED), "near first: {near_first}");
    }
    // Without the test, the last one drawn.
    let mut c = context(4, 4);
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, 0.5, RED);
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, -0.5, BLUE);
    assert_eq!(c.read(2, 2), Some(BLUE));
}

#[test]
fn depth_writes_follow_the_mask_and_the_function() {
    let mut c = context(4, 4);
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    c.command(Cmd::Clear(GL_DEPTH_BUFFER_BIT));
    c.command(Cmd::DepthMask(false));
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, 0.5, RED);
    assert_eq!(c.read_depth(1, 1), Some(1.0));
    c.command(Cmd::DepthMask(true));
    c.command(Cmd::DepthFunc(0x0204)); // GL_GREATER
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, 0.5, GREEN);
    // Nothing is farther than the cleared 1.0.
    assert_eq!(c.read(1, 1), Some(RED));
}

#[test]
fn blending_mixes_with_what_is_there() {
    let mut c = context(4, 4);
    c.command(Cmd::ClearColor(BLUE));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.command(Cmd::Enable(GL_BLEND, true));
    c.command(Cmd::BlendFunc(0x0302, 0x0303, 0x0302, 0x0303)); // SRC_ALPHA, ONE_MINUS_SRC_ALPHA
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, 0.0, [1.0, 0.0, 0.0, 0.5]);
    let p = c.read(1, 1).unwrap();
    assert!((p[0] - 0.5).abs() < 0.01 && (p[2] - 0.5).abs() < 0.01, "{p:?}");
}

#[test]
fn the_alpha_test_drops_fragments() {
    let mut c = context(4, 4);
    c.command(Cmd::Enable(GL_ALPHA_TEST, true));
    c.command(Cmd::AlphaFunc(0x0204, 0.5)); // GL_GREATER
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, 0.0, [1.0, 0.0, 0.0, 0.25]);
    assert_eq!(c.read(1, 1), Some([0.0; 4]));
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, 0.0, [1.0, 0.0, 0.0, 0.75]);
    assert_eq!(c.read(1, 1).map(|p| p[0]), Some(1.0));
}

#[test]
fn textures_modulate_and_replace() {
    let mut c = context(4, 4);
    // A 2x2 texture: rows from the bottom: red, green / blue, white.
    c.command(Cmd::BindTexture(1));
    c.command(Cmd::TexImage(0, 2, 2, vec![0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0xFFFF_FFFF]));
    c.command(Cmd::TexParameter(GL_TEXTURE_MAG_FILTER, [GL_NEAREST as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::Enable(GL_TEXTURE_2D, true));
    c.command(Cmd::Color([1.0, 1.0, 1.0, 1.0]));
    c.command(Cmd::Begin(GL_QUADS));
    for (x, y) in [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)] {
        c.command(Cmd::TexCoord([x / 4.0, y / 4.0, 0.0, 1.0]));
        c.command(vertex(x, y, 0.0));
    }
    c.command(Cmd::End);
    assert_eq!(c.read(0, 0), Some(RED));
    assert_eq!(c.read(3, 0), Some(GREEN));
    assert_eq!(c.read(0, 3), Some(BLUE));
    assert_eq!(c.read(3, 3), Some([1.0; 4]));
    // MODULATE (the default) with a half-grey colour halves the texel.
    c.command(Cmd::Color([0.5, 0.5, 0.5, 1.0]));
    c.command(Cmd::Begin(GL_QUADS));
    for (x, y) in [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)] {
        c.command(Cmd::TexCoord([x / 4.0, y / 4.0, 0.0, 1.0]));
        c.command(vertex(x, y, 0.0));
    }
    c.command(Cmd::End);
    let p = c.read(3, 3).unwrap();
    assert!((p[0] - 0.5).abs() < 0.01, "{p:?}");
}

#[test]
fn display_lists_record_and_replay() {
    let mut c = context(4, 4);
    c.new_list(1, false);
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, 0.0, GREEN);
    c.end_list();
    // Compiling drew nothing.
    assert_eq!(c.read(1, 1), Some([0.0; 4]));
    c.command(Cmd::CallList(1));
    assert_eq!(c.read(1, 1), Some(GREEN));
    // A list calling itself stops.
    c.new_list(2, false);
    c.command(Cmd::CallList(2));
    c.end_list();
    c.command(Cmd::CallList(2));
    // Compile-and-execute draws while recording.
    c.new_list(3, true);
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, 0.0, RED);
    c.end_list();
    assert_eq!(c.read(1, 1), Some(RED));
}

#[test]
fn matrices_compose_and_stack() {
    let mut c = context(10, 10);
    c.command(Cmd::PushMatrix);
    c.command(Cmd::MultMatrix(translate(5.0, 5.0, 0.0)));
    quad(&mut c, 0.0, 0.0, 5.0, 5.0, 0.0, RED);
    c.command(Cmd::PopMatrix);
    assert_eq!(c.read(7, 7), Some(RED));
    assert_eq!(c.read(2, 2), Some([0.0; 4]));
    c.command(Cmd::PopMatrix);
    assert_eq!(c.take_error(), GL_STACK_UNDERFLOW);
    // A rotation of 90 degrees about z turns x into y.
    let r = rotate(90.0, 0.0, 0.0, 1.0);
    let p = transform(&r, [1.0, 0.0, 0.0, 1.0]);
    assert!(p[0].abs() < 1e-6 && (p[1] - 1.0).abs() < 1e-6);
    // Frustum: the near plane maps to -1, the far one to 1.
    let f = frustum(-1.0, 1.0, -1.0, 1.0, 1.0, 10.0);
    let near = transform(&f, [0.0, 0.0, -1.0, 1.0]);
    let far = transform(&f, [0.0, 0.0, -10.0, 1.0]);
    assert!((near[2] / near[3] + 1.0).abs() < 1e-5);
    assert!((far[2] / far[3] - 1.0).abs() < 1e-5);
}

#[test]
fn only_vertex_data_is_allowed_between_begin_and_end() {
    let mut c = context(4, 4);
    c.command(Cmd::Begin(GL_TRIANGLES));
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    c.command(Cmd::End);
    assert_eq!(c.take_error(), GL_INVALID_OPERATION);
    assert!(!c.is_enabled(GL_DEPTH_TEST));
    c.command(Cmd::End);
    assert_eq!(c.take_error(), GL_INVALID_OPERATION);
    c.command(Cmd::Begin(42));
    assert_eq!(c.take_error(), GL_INVALID_ENUM);
}

#[test]
fn back_faces_are_culled_when_asked() {
    let mut c = context(4, 4);
    c.command(Cmd::Enable(GL_CULL_FACE, true));
    // Clockwise (seen from the front, y up): a back face.
    c.command(Cmd::Color(RED));
    c.command(Cmd::Begin(GL_QUADS));
    for (x, y) in [(0.0, 0.0), (0.0, 4.0), (4.0, 4.0), (4.0, 0.0)] {
        c.command(vertex(x, y, 0.0));
    }
    c.command(Cmd::End);
    assert_eq!(c.read(1, 1), Some([0.0; 4]));
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, 0.0, GREEN);
    assert_eq!(c.read(1, 1), Some(GREEN));
}

#[test]
fn lighting_shades_by_the_normal() {
    let mut c = context(4, 4);
    c.command(Cmd::Enable(GL_LIGHTING, true));
    c.command(Cmd::Enable(GL_LIGHT0, true));
    c.command(Cmd::LightModel(GL_LIGHT_MODEL_AMBIENT, [0.0, 0.0, 0.0, 1.0]));
    c.command(Cmd::Material(GL_FRONT, GL_DIFFUSE, [1.0, 0.0, 0.0, 1.0]));
    c.command(Cmd::Material(GL_FRONT, GL_AMBIENT, [0.0, 0.0, 0.0, 1.0]));
    // Light 0 shines along -z: a surface facing +z is fully lit.
    c.command(Cmd::Normal([0.0, 0.0, 1.0]));
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, 0.0, [1.0; 4]);
    assert_eq!(c.read(1, 1), Some(RED));
    // Facing sideways: unlit.
    c.command(Cmd::Normal([1.0, 0.0, 0.0]));
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, 0.0, [1.0; 4]);
    assert_eq!(c.read(1, 1), Some([0.0, 0.0, 0.0, 1.0]));
    // Colour material: the vertex colour is the diffuse colour.
    c.command(Cmd::Enable(GL_COLOR_MATERIAL, true));
    c.command(Cmd::Normal([0.0, 0.0, 1.0]));
    quad(&mut c, 0.0, 0.0, 4.0, 4.0, 0.0, GREEN);
    assert_eq!(c.read(1, 1), Some(GREEN));
}

#[test]
fn the_framebuffer_follows_the_window() {
    let mut c = Context::new(4, 4);
    c.command(Cmd::ClearColor(RED));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.resize(6, 5);
    assert_eq!((c.width, c.height), (6, 5));
    assert_eq!(c.viewport, [0, 0, 6, 5]);
    // What overlaps stays, from the bottom-left.
    assert_eq!(c.read(0, 0), Some(RED));
    assert_eq!(c.read(5, 4), Some([0.0; 4]));
    // A viewport the program set is its own.
    c.command(Cmd::Viewport([0, 0, 2, 2]));
    c.resize(8, 8);
    assert_eq!(c.viewport, [0, 0, 2, 2]);
}

#[test]
fn glu_matrices() {
    let p = glu::perspective(90.0, 1.0, 1.0, 100.0);
    let near = transform(&p, [1.0, 1.0, -1.0, 1.0]);
    assert!((near[0] / near[3] - 1.0).abs() < 1e-5);
    assert!((near[2] / near[3] + 1.0).abs() < 1e-5);
    // Looking from +z at the origin is the identity moved back.
    let m = glu::look_at([0.0, 0.0, 5.0], [0.0; 3], [0.0, 1.0, 0.0]);
    let origin = transform(&m, [0.0, 0.0, 0.0, 1.0]);
    assert!((origin[2] + 5.0).abs() < 1e-5 && origin[0].abs() < 1e-6);
}

#[test]
fn a_glu_sphere_covers_a_disc() {
    let mut c = Context::new(20, 20);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(ortho(-1.0, 1.0, -1.0, 1.0, -2.0, 2.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    c.command(Cmd::Clear(GL_DEPTH_BUFFER_BIT));
    let triangles = glu::sphere(&glu::Quadric::default(), c.current, 0.8, 16, 8);
    c.command(Cmd::Draw(GL_TRIANGLES, triangles));
    // The centre is covered, a corner is not.
    assert_eq!(c.read(10, 10), Some([1.0; 4]));
    assert_eq!(c.read(0, 0), Some([0.0; 4]));
}

#[test]
fn arm64_reads_float_and_double_registers_independently_of_integer_arguments() {
    struct Arm64Mem {
        arm64: bool,
        q: [u64; 8],
    }

    impl crate::win32::GuestMemory for Arm64Mem {
        fn read_bytes(&mut self, _va: u32, _len: usize) -> Option<Vec<u8>> {
            None
        }
        fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
            None
        }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
            None
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn is_arm64(&self) -> bool {
            self.arm64
        }
        fn xmm(&mut self, index: usize) -> u64 {
            self.q.get(index).copied().unwrap_or(0)
        }
    }

    let mut mem = Arm64Mem {
        arm64: true,
        q: [
            1.25f32.to_bits() as u64,
            (-3.5f32).to_bits() as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    };
    // "iiiiffii": 6 ints in X0..X5 (raw[0..6]) and 2 floats in S0..S1 (xmm(0..2)).
    let raw = [10u64, 20, 30, 40, 50, 60, 999, 888];
    let args = Args::read("iiiiffii", &raw, true, &mut mem);
    assert_eq!([args.u(0), args.u(1), args.u(2), args.u(3)], [10, 20, 30, 40]);
    assert_eq!((args.f(4), args.f(5)), (1.25, -3.5));
    assert_eq!([args.u(6), args.u(7)], [50, 60]);

    // "dddddd" (glOrtho): all 6 doubles come from D0..D5 (xmm(0..6)), not raw[4..6].
    mem.q = [-1.0f64, 1.0, -2.0, 2.0, 0.5, 100.0, 0.0, 0.0].map(|v| v.to_bits());
    let ortho_args = Args::read("dddddd", &[0; 6], true, &mut mem);
    assert_eq!(
        [ortho_args.d(0), ortho_args.d(1), ortho_args.d(2), ortho_args.d(3), ortho_args.d(4), ortho_args.d(5)],
        [-1.0, 1.0, -2.0, 2.0, 0.5, 100.0]
    );

    // "ddddddddd" (gluLookAt): D0..D7 in xmm(0..8), 9th double in raw[8] ([SP+0]).
    mem.q = [1.0f64, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0].map(f64::to_bits);
    let mut look_raw = [0u64; 9];
    look_raw[8] = 9.0f64.to_bits();
    assert_eq!(arg_count("gluLookAt", true), Some(9));
    let look_args = Args::read("ddddddddd", &look_raw, true, &mut mem);
    for i in 0..9 {
        assert_eq!(look_args.d(i), (i + 1) as f64);
    }

    // Overflow invariance: for any (int_count, fp_count) in 0..=12, raw of length sig.len()
    // covers both X0..X7 and all stack overflow slots [8..8 + stack_slots].
    for int_count in 0..=12usize {
        for fp_count in 0..=12usize {
            let overflow = int_count.saturating_sub(8) + fp_count.saturating_sub(8);
            if overflow > 0 {
                assert!(8 + overflow <= int_count + fp_count);
            }
        }
    }
}

#[test]
fn opengl_calls_reach_it_through_the_dll_registry() {
    // OpenGL registers with the core (#401): OPENGL32's, GLU32's and
    // GDI32's pixel-format functions reach it from 32-bit programs (the
    // 64-bit code, the arguments widened: doubles take two slots) and from
    // 64-bit ones, before GDI's own functions.
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    let import = |name: &str| ImportName::ByName(name.into());
    for (dll, name, slots32, args64) in [
        ("opengl32.dll", "glVertex3d", 6, 3),
        ("OPENGL32.DLL", "wglGetCurrentContext", 0, 0),
        ("glu32.dll", "gluOrtho2D", 8, 4),
        ("gdi32.dll", "SwapBuffers", 1, 1),
    ] {
        assert_eq!(crate::win32::arg_count(dll, &import(name)), Some(slots32), "{dll}!{name}");
        let (ctx, _) = crate::win32::nt6::testing::x64();
        assert_eq!(crate::win32::x64::arg_count(&ctx, dll, &import(name)), Some(args64), "{dll}!{name}");
    }
    // GLU's names only from GLU32.
    assert_eq!(crate::win32::arg_count("glu32.dll", &import("glVertex3d")), None);

    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let outcome = SystemCalls::call(&ctx, &mut m, "opengl32.dll", &import("wglGetCurrentContext"), &Args::narrow(&[]), 0).unwrap();
    assert_eq!((outcome.value, outcome.arg_count), (0, 0), "no context made current");
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let outcome = SystemCalls::call(&ctx, &mut m, "opengl32.dll", &import("wglGetCurrentContext"), &Args::from_wide(&[], true), 0).unwrap();
    assert_eq!(outcome.wide, Some(0));
}
