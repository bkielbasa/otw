//! Dual-source blending (OpenGL 3.3 section 4.1.7): each channel blended
//! by the fragment shader's second colour, as subpixel text is (#2892).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use super::objects::{ProgramObject, ShaderObject, GL_FRAGMENT_SHADER};
use crate::win32::nt6::testing::High;
use crate::win32::{ApiContext, GuestMemory};

const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const GL_SRC1_COLOR: u32 = 0x88F9;
const GL_ONE_MINUS_SRC1_COLOR: u32 = 0x88FA;
const GL_ONE_MINUS_SRC1_ALPHA: u32 = 0x88FB;
const GL_SRC1_ALPHA: u32 = 0x8589;
const GL_ZERO: u32 = 0;
const GL_ONE: u32 = 1;

/// A white colour and a coverage of its own for each channel.
const SUBPIXEL: &str = "#version 330\n\
    layout(location = 0, index = 0) out vec4 color;\n\
    layout(location = 0, index = 1) out vec4 coverage;\n\
    void main() { color = vec4(1.0); coverage = vec4(1.0, 0.5, 0.0, 0.25); }";

fn context_over(background: [f32; 4], source: &str) -> Context {
    let mut c = Context::new(8, 8);
    let mut shader = ShaderObject { kind: GL_FRAGMENT_SHADER, source: source.to_string(), ..ShaderObject::default() };
    shader.compile();
    assert!(shader.status, "{}", shader.log);
    let mut program = ProgramObject::default();
    program.link(&[(shader.stage(), shader.compiled.clone())]);
    assert!(program.status, "{}", program.log);
    c.objects.programs.insert(1, program);
    c.command(Cmd::ClearColor(background));
    c.command(Cmd::Clear(0x4000));
    c.program = 1;
    c.command(Cmd::Enable(GL_BLEND, true));
    c
}

/// The whole framebuffer drawn over, and its pixel (3, 3) as RGBA bytes.
fn drawn(c: &mut Context) -> [u8; 4] {
    c.command(Cmd::Begin(GL_QUADS));
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
    assert_eq!(c.take_error(), 0);
    c.read(3, 3).unwrap().map(|v| (v * 255.0 + 0.5) as u8)
}

#[test]
fn glbindfragdatalocationindexed_names_the_second_colour() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let thread = m.current_thread();
    crate::win32::opengl::api::make_current(&ctx, thread, Context::new(4, 4));
    let mut call = |m: &mut High, name: &str, args: &[u64]| {
        let outcome = crate::win32::opengl::api::call(&ctx, m, name, args, true).unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    };
    let (source, table, mask) = (0x8_0000_0000u64, 0x8_0000_1000u64, 0x8_0000_2000u64);
    m.write_bytes_at(source, b"#version 130\nout vec4 color; out vec4 mask; void main() { color = vec4(1.0); mask = vec4(0.5); }\0").unwrap();
    m.write_bytes_at(table, &source.to_le_bytes()).unwrap();
    m.write_bytes_at(mask, b"mask\0").unwrap();
    let shader = call(&mut m, "glCreateShader", &[u64::from(GL_FRAGMENT_SHADER)]);
    call(&mut m, "glShaderSource", &[shader, 1, table, 0]);
    call(&mut m, "glCompileShader", &[shader]);
    let program = call(&mut m, "glCreateProgram", &[]);
    call(&mut m, "glAttachShader", &[program, shader]);
    call(&mut m, "glBindFragDataLocationIndexed", &[program, 0, 1, mask]);
    assert_eq!(call(&mut m, "glGetError", &[]), 0);
    call(&mut m, "glLinkProgram", &[program]);
    assert_eq!(call(&mut m, "glGetFragDataLocation", &[program, mask]), 1);
    // There are two indices.
    call(&mut m, "glBindFragDataLocationIndexed", &[program, 0, 2, mask]);
    assert_eq!(call(&mut m, "glGetError", &[]), 0x501);
}

#[test]
fn each_channel_is_blended_by_the_second_colour() {
    let mut c = context_over(BLUE, SUBPIXEL);
    c.command(Cmd::BlendFunc(GL_SRC1_COLOR, GL_ONE_MINUS_SRC1_COLOR, GL_ONE, GL_ZERO));
    assert_eq!(drawn(&mut c), [255, 128, 255, 255]);
}

#[test]
fn the_second_colours_alpha_is_a_factor_too() {
    let mut c = context_over(BLUE, SUBPIXEL);
    c.command(Cmd::BlendFunc(GL_SRC1_ALPHA, GL_ONE_MINUS_SRC1_ALPHA, GL_ONE, GL_ZERO));
    assert_eq!(drawn(&mut c), [64, 64, 255, 255]);
}

#[test]
fn a_draw_with_a_depth_test_blends_by_it_too() {
    // A depth buffer takes the draw off the whole-rectangle path.
    let mut c = context_over(BLUE, SUBPIXEL);
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    c.command(Cmd::Clear(0x100));
    c.command(Cmd::BlendFunc(GL_SRC1_COLOR, GL_ONE_MINUS_SRC1_COLOR, GL_ONE, GL_ZERO));
    assert_eq!(drawn(&mut c), [255, 128, 255, 255]);
}
