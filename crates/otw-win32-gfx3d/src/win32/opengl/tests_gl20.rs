//! Every function of OpenGL 2.0 is there for wglGetProcAddress (#3004).
//! GLEW takes a version for missing when one of its functions is: with
//! glVertexAttrib4s and glGetVertexAttribdv not found, OpenSCAD said that
//! OTW's 3.3 had no OpenGL 2.0, and drew without OpenCSG.

use super::context::Context;
use crate::win32::{GuestMemory, GuestMemoryAt};

/// The functions OpenGL 2.0 added to 1.5, without the `gl`.
const GL_2_0: &str = "AttachShader BindAttribLocation BlendEquationSeparate CompileShader CreateProgram CreateShader DeleteProgram \
    DeleteShader DetachShader DisableVertexAttribArray DrawBuffers EnableVertexAttribArray GetActiveAttrib GetActiveUniform \
    GetAttachedShaders GetAttribLocation GetProgramInfoLog GetProgramiv GetShaderInfoLog GetShaderSource GetShaderiv \
    GetUniformLocation GetUniformfv GetUniformiv GetVertexAttribPointerv GetVertexAttribdv GetVertexAttribfv GetVertexAttribiv \
    IsProgram IsShader LinkProgram ShaderSource StencilFuncSeparate StencilMaskSeparate StencilOpSeparate Uniform1f Uniform1fv \
    Uniform1i Uniform1iv Uniform2f Uniform2fv Uniform2i Uniform2iv Uniform3f Uniform3fv Uniform3i Uniform3iv Uniform4f Uniform4fv \
    Uniform4i Uniform4iv UniformMatrix2fv UniformMatrix3fv UniformMatrix4fv UseProgram ValidateProgram VertexAttrib1d \
    VertexAttrib1dv VertexAttrib1f VertexAttrib1fv VertexAttrib1s VertexAttrib1sv VertexAttrib2d VertexAttrib2dv VertexAttrib2f \
    VertexAttrib2fv VertexAttrib2s VertexAttrib2sv VertexAttrib3d VertexAttrib3dv VertexAttrib3f VertexAttrib3fv VertexAttrib3s \
    VertexAttrib3sv VertexAttrib4Nbv VertexAttrib4Niv VertexAttrib4Nsv VertexAttrib4Nub VertexAttrib4Nubv VertexAttrib4Nuiv \
    VertexAttrib4Nusv VertexAttrib4bv VertexAttrib4d VertexAttrib4dv VertexAttrib4f VertexAttrib4fv VertexAttrib4iv VertexAttrib4s \
    VertexAttrib4sv VertexAttrib4ubv VertexAttrib4uiv VertexAttrib4usv VertexAttribPointer";

const OUT: u64 = 0x0060_1000;
const GL_CURRENT_VERTEX_ATTRIB: u64 = 0x8626;

#[test]
fn every_function_of_opengl_2_0_is_known() {
    let missing: Vec<&str> = GL_2_0.split_whitespace().filter(|name| !super::modern::known(&format!("gl{name}"))).collect();
    assert_eq!(missing, [""; 0]);
    assert_eq!(GL_2_0.split_whitespace().count(), 93);
}

#[test]
fn four_shorts_are_an_attribute_and_are_read_back_as_doubles() {
    for x64 in [false, true] {
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let thread = memory.current_thread();
        super::api::make_current(&ctx, thread, Context::new(8, 8));
        let short = |v: i16| u64::from(v as u16);
        super::api::call(&ctx, &mut memory, "glVertexAttrib4s", &[3, short(-2), short(5), short(-32768), short(1)], x64).unwrap();
        super::api::call(&ctx, &mut memory, "glGetVertexAttribdv", &[3, GL_CURRENT_VERTEX_ATTRIB, OUT], x64).unwrap();
        let read: Vec<f64> = (0..4).map(|i| f64::from_bits(memory.read_u64_at(OUT + i * 8).unwrap())).collect();
        assert_eq!(read, [-2.0, 5.0, -32768.0, 1.0], "x64 {x64}");
    }
}
