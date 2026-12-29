//! GL_TEXTURE_SWIZZLE_* (`swizzle`, #2857): what Godot's text needs, a
//! two-channel glyph read as luminance and alpha, by each way a texture
//! is read, and the parameter itself for programs of both widths.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use super::objects::{ProgramObject, ShaderObject, GL_FRAGMENT_SHADER};
use super::swizzle::GL_TEXTURE_SWIZZLE_RGBA;
use crate::win32::nt6::testing;
use crate::win32::{ApiContext, GuestMemory};

const SWIZZLE_R: u32 = 0x8E42;
const RED: u32 = 0x1903;
const GREEN: u32 = 0x1904;
const LINEAR: u32 = 0x2601;
const NEAREST: u32 = 0x2600;

/// A context whose whole 8 x 8 picture a quad of texture 1 will cover:
/// every texel's red is 0x40 and green 0x80 (blue 0, alpha 1).
fn context(filter: u32) -> Context {
    let mut c = Context::new(8, 8);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(ortho(0.0, 8.0, 0.0, 8.0, -1.0, 1.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c.command(Cmd::BindTexture(1));
    c.command(Cmd::TexParameter(0x2801, [filter as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexParameter(0x2800, [filter as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexImage(0, 2, 2, vec![0xFF40_8000; 4]));
    c
}

/// Godot's: luminance from red, alpha from green.
fn luminance_alpha(c: &mut Context) {
    c.command(Cmd::TexParameter(GL_TEXTURE_SWIZZLE_RGBA, [RED, RED, RED, GREEN].map(|v| v as f32)));
}

fn use_program(c: &mut Context, fs: &str) {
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

/// The picture's middle after the quad.
fn drawn(c: &mut Context) -> [u8; 3] {
    c.command(Cmd::Color([1.0; 4]));
    c.command(Cmd::Begin(GL_QUADS));
    for (x, y) in [(0.0, 0.0), (8.0, 0.0), (8.0, 8.0), (0.0, 8.0)] {
        c.command(Cmd::TexCoord([x / 8.0, y / 8.0, 0.0, 1.0]));
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
    let p = c.read(4, 4).unwrap();
    [p[0], p[1], p[2]].map(|v| (v * 255.0 + 0.5) as u8)
}

#[test]
fn every_way_a_shader_reads_a_texture_is_swizzled() {
    // Red, blue and alpha as the shader sees them.
    let ways = [
        "#version 330\nuniform sampler2D s; out vec4 o; void main() { vec4 t = texture(s, gl_FragCoord.xy / 8.0); o = vec4(t.r, t.b, t.a, 1.0); }",
        "#version 330\nuniform sampler2D s; out vec4 o; void main() { vec4 t = textureLod(s, gl_FragCoord.xy / 8.0, 0.0); o = vec4(t.r, t.b, t.a, 1.0); }",
        "#version 330\nuniform sampler2D s; out vec4 o; void main() { vec4 t = texelFetch(s, ivec2(1, 1), 0); o = vec4(t.r, t.b, t.a, 1.0); }",
    ];
    for source in ways {
        for filter in [NEAREST, LINEAR] {
            let mut c = context(filter);
            use_program(&mut c, source);
            assert_eq!(drawn(&mut c), [0x40, 0, 0xFF], "as it is: {source}");
            luminance_alpha(&mut c);
            assert_eq!(drawn(&mut c), [0x40, 0x40, 0x80], "swizzled: {source}");
        }
    }
}

/// The ways round `Texture::sample`: a rectangle filled whole and a quad's
/// plain samples.
#[test]
fn a_program_that_only_copies_its_texels_draws_them_swizzled() {
    let mut c = context(LINEAR);
    use_program(&mut c, "uniform sampler2D s; void main() { gl_FragColor = vec4(texture2D(s, gl_TexCoord[0].st).rgb, 1.0); }");
    assert_eq!(drawn(&mut c), [0x40, 0x80, 0]);
    luminance_alpha(&mut c);
    assert_eq!(drawn(&mut c), [0x40; 3]);
}

#[test]
fn a_channel_may_be_nought_or_one() {
    let mut c = context(LINEAR);
    use_program(&mut c, "uniform sampler2D s; void main() { gl_FragColor = vec4(texture2D(s, gl_TexCoord[0].st).rgb, 1.0); }");
    for (i, from) in [1, 0, RED].into_iter().enumerate() {
        c.command(Cmd::TexParameter(SWIZZLE_R + i as u32, [from as f32, 0.0, 0.0, 0.0]));
    }
    assert_eq!(drawn(&mut c), [0xFF, 0, 0x40]);
}

#[test]
fn the_fixed_function_draws_a_texture_swizzled() {
    let mut c = context(LINEAR);
    c.command(Cmd::Enable(GL_TEXTURE_2D, true));
    assert_eq!(drawn(&mut c), [0x40, 0x80, 0]);
    luminance_alpha(&mut c);
    assert_eq!(drawn(&mut c), [0x40; 3]);
}

/// An integer texture's GL_ONE is the integer 1, a gather reads the
/// channel the swizzle names.
#[test]
fn integers_and_gathers_follow_the_swizzle() {
    let mut t = Texture { internal: 0x8D7C, ..Texture::default() }; // GL_RGBA8UI
    assert!(t.set_swizzle(GL_TEXTURE_SWIZZLE_RGBA, [1.0, GREEN as f32, 0.0, RED as f32]));
    assert_eq!(t.swizzled_bits([7, 8, 9, 10]), [1, 8, 0, 7]);
    assert_eq!((t.gathered_channel(1), t.gathered_channel(2), t.gathered_channel(3)), (Ok(1), Err(0.0), Ok(0)));
    t.internal = 0x8058; // GL_RGBA8
    assert_eq!(t.gathered_channel(0), Err(1.0));
}

fn parameter_calls(ctx: &ApiContext, m: &mut testing::Sparse, wide: bool) {
    const AT: u32 = 0x1000;
    let thread = m.current_thread();
    super::api::make_current(ctx, thread, Context::new(4, 4));
    let call = |m: &mut testing::Sparse, name: &str, args: &[u64]| super::api::call(ctx, m, name, args, wide).unwrap().value;
    let target = u64::from(GL_TEXTURE_2D);
    call(m, "glBindTexture", &[target, 1]);
    let values = |m: &mut testing::Sparse| [0, 4, 8, 12].map(|at| m.read_u32(AT + at).unwrap());
    let rgba = u64::from(GL_TEXTURE_SWIZZLE_RGBA);
    call(m, "glGetTexParameteriv", &[target, rgba, AT.into()]);
    assert_eq!(values(m), [0x1903, 0x1904, 0x1905, 0x1906], "each its own");
    for name in ["glTexParameteriv", "glTexParameterIiv"] {
        for (i, v) in [RED, RED, RED, GREEN].into_iter().enumerate() {
            m.write_u32(AT + 4 * i as u32, v).unwrap();
        }
        call(m, name, &[target, rgba, AT.into()]);
        call(m, "glGetTexParameteriv", &[target, rgba, AT.into()]);
        assert_eq!(values(m), [RED, RED, RED, GREEN], "{name}");
        call(m, "glTexParameteri", &[target, u64::from(SWIZZLE_R + 1), 1]);
        call(m, "glGetTexParameteriv", &[target, u64::from(SWIZZLE_R + 1), AT.into()]);
        assert_eq!(m.read_u32(AT), Some(1));
    }
    assert_eq!(call(m, "glGetError", &[]), 0);
    // A channel there is none of: nothing changes.
    call(m, "glTexParameteri", &[target, u64::from(SWIZZLE_R), 0x1907]);
    assert_eq!(call(m, "glGetError", &[]), GL_INVALID_ENUM);
    call(m, "glGetTexParameteriv", &[target, rgba, AT.into()]);
    assert_eq!(values(m), [RED, 1, RED, GREEN]);
}

#[test]
fn programs_of_both_widths_set_and_get_the_swizzle() {
    let (ctx, mut m) = testing::x86();
    parameter_calls(&ctx, &mut m, false);
    let (ctx, mut m) = testing::x64();
    parameter_calls(&ctx, &mut m, true);
}

#[test]
fn gl_texture_bit_keeps_the_swizzle() {
    let mut c = context(NEAREST);
    luminance_alpha(&mut c);
    c.push_attrib(super::attrib::GL_TEXTURE_BIT);
    c.command(Cmd::TexParameter(SWIZZLE_R, [0.0; 4]));
    assert_eq!(c.tex_parameter_values(GL_TEXTURE_2D, SWIZZLE_R), Some(vec![0.0]));
    c.pop_attrib();
    assert_eq!(c.tex_parameter_values(GL_TEXTURE_2D, SWIZZLE_R), Some(vec![RED as f32]));
}
