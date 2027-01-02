//! OpenGL past 1.1, as programs reach it through wglGetProcAddress:
//! buffer objects (1.5), shaders, programs, uniforms and generic vertex
//! attributes (2.0), vertex array objects, framebuffer objects and
//! renderbuffers, instanced draws, uniform buffers (3.0-3.3), and their
//! ARB/EXT names (`glGenBuffersARB`, `glBindFramebufferEXT`, the
//! ARB_shader_objects calls).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{
    api::{string, with_current, Args, Client},
    context::{self as gl, Cmd, Context, GlVertex},
    framebuffer::GL_FRAMEBUFFER_COMPLETE,
    glsl::Base,
    objects::{decode_attrib, type_size, Attachment, Attrib, ProgramObject, ShaderObject, GL_FRAGMENT_SHADER, GL_VERTEX_SHADER, MAX_ATTRIBS},
    order::Order,
    shading::ShadedVertex,
};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// The name without an ARB or EXT suffix when that is a function here
/// (and the ARB_shader_objects names as OpenGL 2.0's).
pub fn canonical(name: &str) -> &str {
    match name {
        "glCreateShaderObjectARB" => return "glCreateShader",
        "glCreateProgramObjectARB" => return "glCreateProgram",
        "glAttachObjectARB" => return "glAttachShader",
        "glDetachObjectARB" => return "glDetachShader",
        "glUseProgramObjectARB" => return "glUseProgram",
        "glDeleteObjectARB" => return "glDeleteObjectARB",
        "glGetObjectParameterivARB" | "glGetObjectParameterfvARB" | "glGetInfoLogARB" | "glGetHandleARB" | "glGetAttachedObjectsARB" => {
            return name
        }
        _ => {}
    }
    for suffix in ["ARB", "EXT"] {
        if let Some(base) = name.strip_suffix(suffix) {
            if own_signature(base).is_some() {
                return base;
            }
        }
    }
    name
}

/// Arguments of the functions here (see `api::signature`; `q` is a
/// 64-bit integer).
pub fn signature(name: &str) -> Option<&'static str> {
    own_signature(canonical(name))
}

fn own_signature(name: &str) -> Option<&'static str> {
    Some(match name {
        // Buffer objects.
        "glGenBuffers" | "glDeleteBuffers" | "glBindBuffer" | "glMapBuffer" | "glGenVertexArrays" | "glDeleteVertexArrays"
        | "glGenFramebuffers" | "glDeleteFramebuffers" | "glBindFramebuffer" | "glGenRenderbuffers"
        | "glDeleteRenderbuffers" | "glBindRenderbuffer" | "glAttachShader" | "glDetachShader" | "glGetAttribLocation"
        | "glGetUniformLocation" | "glGetFragDataLocation" | "glGetUniformBlockIndex" | "glVertexAttribDivisor"
        | "glDrawBuffers" | "glGetStringi" | "glBlendEquationSeparate" | "glStencilMaskSeparate" | "glClampColor"
        | "glEnablei" | "glDisablei" | "glIsEnabledi" | "glGetInteger64v" | "glGenQueries" | "glDeleteQueries"
        | "glBeginQuery" | "glGenSamplers" | "glDeleteSamplers" | "glBindSampler" | "glPointParameterfv"
        | "glPointParameteri" | "glPointParameteriv" | "glDebugMessageCallback" | "glFenceSync" | "glHintPGI"
        | "glVertexAttrib1fv" | "glVertexAttrib2fv" | "glVertexAttrib3fv"
        | "glVertexAttrib4fv" | "glVertexAttrib4Nubv" | "glVertexAttrib4ubv" | "glVertexAttrib4iv" | "glVertexAttribI4iv"
        | "glVertexAttribI4uiv" | "glVertexAttrib1dv" | "glVertexAttrib2dv" | "glVertexAttrib3dv" | "glVertexAttrib4dv"
        | "glVertexAttrib4Nbv" | "glVertexAttrib4Nsv" | "glVertexAttrib4Niv" | "glVertexAttrib4Nusv" | "glVertexAttrib4Nuiv"
        | "glVertexAttrib4sv" | "glVertexAttrib4bv" | "glVertexAttrib4usv" | "glVertexAttrib4uiv" | "glVertexAttrib1sv"
        | "glVertexAttrib2sv" | "glVertexAttrib3sv" | "glMultiTexCoord1fv" | "glMultiTexCoord2fv" | "glMultiTexCoord3fv"
        | "glMultiTexCoord4fv" | "glMultiTexCoord1dv" | "glMultiTexCoord2dv" | "glMultiTexCoord3dv" | "glMultiTexCoord4dv"
        | "glMultiTexCoord1iv" | "glMultiTexCoord2iv" | "glMultiTexCoord3iv" | "glMultiTexCoord4iv"
        | "glMultiTexCoord1sv" | "glMultiTexCoord2sv" | "glMultiTexCoord3sv" | "glMultiTexCoord4sv"
        | "glMultiTexCoord1i" | "glMultiTexCoord1s" => "ii",
        "glBufferData" | "glBufferSubData" | "glGetBufferSubData" | "glMapBufferRange" | "glFramebufferRenderbuffer"
        | "glRenderbufferStorage" | "glShaderSource" | "glGetShaderInfoLog" | "glGetShaderSource" | "glGetProgramInfoLog"
        | "glGetAttachedShaders" | "glUniformMatrix2fv" | "glUniformMatrix3fv" | "glUniformMatrix4fv"
        | "glUniformMatrix2x3fv" | "glUniformMatrix3x2fv" | "glUniformMatrix2x4fv" | "glUniformMatrix4x2fv"
        | "glUniformMatrix3x4fv" | "glUniformMatrix4x3fv" | "glDrawArraysInstanced" | "glMultiDrawArrays"
        | "glStencilFuncSeparate" | "glStencilOpSeparate" | "glGetActiveUniformBlockiv" | "glGetUniformIndices"
        | "glFramebufferTexture" | "glGetFramebufferAttachmentParameteriv" | "glBlendFuncSeparatei" | "glGetInfoLogARB"
        | "glObjectLabel" | "glUniform3i" | "glUniform3ui" | "glBindFragDataLocationIndexed"
        | "glSecondaryColorPointer" => "iiii",
        "glGetBufferParameteriv" | "glGetBufferPointerv" | "glGetShaderiv" | "glGetProgramiv" | "glBindAttribLocation"
        | "glBindFragDataLocation"
        | "glUniform1fv" | "glUniform2fv" | "glUniform3fv" | "glUniform4fv" | "glUniform1iv" | "glUniform2iv"
        | "glUniform3iv" | "glUniform4iv" | "glUniform1uiv" | "glUniform2uiv" | "glUniform3uiv" | "glUniform4uiv"
        | "glGetUniformfv" | "glGetUniformiv" | "glGetUniformuiv" | "glGetVertexAttribiv" | "glGetVertexAttribfv"
        | "glGetVertexAttribdv" | "glGetVertexAttribPointerv" | "glUniformBlockBinding" | "glBindBufferBase" | "glGetRenderbufferParameteriv"
        | "glFlushMappedBufferRange" | "glClearBufferfv" | "glClearBufferiv" | "glClearBufferuiv" | "glGetIntegeri_v"
        | "glGetBooleani_v" | "glGetQueryObjectiv" | "glGetQueryObjectuiv" | "glGetQueryObjecti64v"
        | "glGetQueryObjectui64v" | "glGetQueryiv" | "glSamplerParameteri" | "glSamplerParameteriv"
        | "glSamplerParameterfv" | "glUniform2i" | "glUniform2ui" | "glGetObjectParameterivARB"
        | "glGetObjectParameterfvARB" | "glTexParameterIiv" | "glTexParameterIuiv"
        | "glMultiTexCoord2i" | "glMultiTexCoord2s" | "glFogCoordPointer"
        | "glGetTexParameterIiv" | "glGetTexParameterIuiv" => "iii",
        "glDrawElementsInstanced" | "glDrawElementsBaseVertex" | "glFramebufferTexture2D" | "glBindBufferRange"
        | "glCopyBufferSubData" | "glRenderbufferStorageMultisample" | "glVertexAttribIPointer" | "glColorMaski"
        | "glUniform4i" | "glUniform4ui" | "glFramebufferTextureLayer" | "glMultiDrawElements" => "iiiii",
        "glVertexAttribPointer" | "glFramebufferTexture3D" | "glDebugMessageControl"
        | "glDrawElementsInstancedBaseVertex" => "iiiiii",
        "glGetActiveUniform" | "glGetActiveAttrib" | "glDrawRangeElementsBaseVertex" => "iiiiiii",
        "glBlitFramebuffer" => "iiiiiiiiii",
        "glTexImage3D" => "iiiiiiiiii",
        "glTexSubImage3D" => "iiiiiiiiiii",
        "glCompressedTexImage2D" => "iiiiiiii",
        "glCompressedTexSubImage2D" => "iiiiiiiii",
        "glCompressedTexSubImage1D" => "iiiiiii",
        "glCompressedTexSubImage3D" => "iiiiiiiiiii",
        "glTexImage2DMultisample" | "glTexStorage2DMultisample" => "iiiiii",
        "glTexImage3DMultisample" | "glTexStorage3DMultisample" => "iiiiiii",
        "glSampleMaski" => "ii",
        "glGetMultisamplefv" => "iii",
        "glCompressedTexImage3D" => "iiiiiiiii",
        "glCompressedTexImage1D" => "iiiiiii",
        "glGetCompressedTexImage" | "glGetCompressedTexImageARB" => "iii",
        "glCopyTexSubImage3D" => "iiiiiiiii",
        "glGetSamplerParameteriv" | "glGetSamplerParameterfv" => "iii",
        "glFogCoordd" => "d",
        "glFogCoorddv" => "i",
        "glGetActiveUniformBlockName" | "glGetActiveUniformName" | "glGetActiveUniformsiv" | "glGetSynciv" => "iiiii",
        "glCreateProgram" | "glGetGraphicsResetStatus" | "glEndConditionalRender" | "glPopDebugGroup" | "glReleaseShaderCompiler" => "",
        "glCreateShader" | "glCompileShader" | "glDeleteShader" | "glIsShader" | "glLinkProgram" | "glUseProgram"
        | "glValidateProgram" | "glDeleteProgram" | "glIsProgram" | "glIsBuffer" | "glUnmapBuffer"
        | "glEnableVertexAttribArray" | "glDisableVertexAttribArray" | "glBindVertexArray" | "glIsVertexArray"
        | "glIsFramebuffer" | "glCheckFramebufferStatus" | "glIsRenderbuffer" | "glGenerateMipmap" | "glEndQuery"
        | "glDeleteSync" | "glIsSync" | "glProvokingVertex" | "glPrimitiveRestartIndex" | "glDeleteObjectARB"
        | "glGetHandleARB" | "glIsQuery" | "glIsSampler" | "glMinSampleShading"
        | "glLoadTransposeMatrixf" | "glLoadTransposeMatrixd" | "glMultTransposeMatrixf" | "glMultTransposeMatrixd" => "i",
        "glUniform1f" | "glVertexAttrib1f" | "glPointParameterf" | "glMultiTexCoord1f" => "if",
        "glUniform2f" | "glVertexAttrib2f" | "glMultiTexCoord2f" => "iff",
        "glUniform3f" | "glVertexAttrib3f" | "glMultiTexCoord3f" => "ifff",
        "glUniform4f" | "glVertexAttrib4f" | "glMultiTexCoord4f" => "iffff",
        "glVertexAttrib1d" | "glMultiTexCoord1d" => "id",
        "glVertexAttrib2d" | "glMultiTexCoord2d" => "idd",
        "glVertexAttrib3d" | "glMultiTexCoord3d" => "iddd",
        "glVertexAttrib4d" | "glMultiTexCoord4d" => "idddd",
        "glVertexAttrib4Nub" | "glVertexAttribI4i" | "glVertexAttribI4ui" | "glVertexAttrib4s" | "glMultiTexCoord4i"
        | "glMultiTexCoord4s" => "iiiii",
        "glVertexAttrib2s" => "iii",
        "glVertexAttrib3s" | "glMultiTexCoord3i" | "glMultiTexCoord3s" => "iiii",
        "glUniform1i" | "glUniform1ui" | "glVertexAttrib1s" => "ii",
        "glSamplerParameterf" => "iif",
        "glClearBufferfi" => "iifi",
        "glSampleCoverage" | "glSampleCoverageARB" => "fi",
        "glSecondaryColor3f" | "glWindowPos3f" => "fff",
        "glSecondaryColor3d" => "ddd",
        "glSecondaryColor3b" | "glSecondaryColor3i" | "glSecondaryColor3s" | "glSecondaryColor3ub" | "glSecondaryColor3ui"
        | "glSecondaryColor3us" => "iii",
        "glWindowPos2f" | "glDepthRangef" => "ff",
        "glFogCoordf" | "glClearDepthf" => "f",
        "glWindowPos2iv" | "glWindowPos2fv" | "glWindowPos2dv" | "glWindowPos2sv" | "glWindowPos3iv" | "glWindowPos3fv"
        | "glWindowPos3dv" | "glWindowPos3sv" | "glSecondaryColor3bv" | "glSecondaryColor3dv" | "glSecondaryColor3fv"
        | "glSecondaryColor3iv" | "glSecondaryColor3sv" | "glSecondaryColor3ubv" | "glSecondaryColor3uiv"
        | "glSecondaryColor3usv" | "glFogCoordfv" => "i",
        "glWindowPos2i" | "glWindowPos2s" | "glVertexAttribI1i" => "ii",
        "glWindowPos3i" | "glWindowPos3s" | "glTexBuffer" => "iii",
        "glWindowPos2d" => "dd",
        "glWindowPos3d" => "ddd",
        "glClientWaitSync" | "glWaitSync" => "iiq",
        "glQueryCounter" | "glBeginConditionalRender" => "ii",
        "glPushDebugGroup" => "iiii",
        "glDebugMessageInsert" => "iiiiii",
        "glGetDebugMessageLog" => "iiiiiiii",
        "glPolygonOffsetClamp" => "fff",
        _ => return None,
    })
}

/// Functions wglGetProcAddress hands out here.
pub fn known(name: &str) -> bool {
    signature(name).is_some()
}

const GL_ARRAY_BUFFER: u32 = 0x8892;
const GL_FIRST_VERTEX_CONVENTION: u32 = 0x8E4D;
const GL_LAST_VERTEX_CONVENTION: u32 = 0x8E4E;
const GL_ELEMENT_ARRAY_BUFFER: u32 = 0x8893;
const GL_UNIFORM_BUFFER: u32 = 0x8A11;

/// The extensions a context reports.
pub const EXTENSIONS: &[&str] = &[
    "GL_ARB_multitexture",
    "GL_ARB_vertex_buffer_object",
    "GL_ARB_shader_objects",
    "GL_ARB_vertex_shader",
    "GL_ARB_fragment_shader",
    "GL_ARB_shading_language_100",
    "GL_ARB_framebuffer_object",
    "GL_EXT_framebuffer_object",
    "GL_EXT_framebuffer_blit",
    "GL_ARB_vertex_array_object",
    "GL_ARB_uniform_buffer_object",
    "GL_ARB_texture_non_power_of_two",
    "GL_ARB_depth_texture",
    "GL_ARB_shadow",
    "GL_ARB_instanced_arrays",
    "GL_ARB_draw_instanced",
    "GL_ARB_explicit_attrib_location",
    "GL_ARB_map_buffer_range",
    "GL_ARB_pixel_buffer_object",
    "GL_EXT_packed_depth_stencil",
    "GL_ARB_half_float_vertex",
    "GL_EXT_bgra",
    "GL_EXT_blend_color",
    "GL_EXT_blend_minmax",
    "GL_EXT_blend_subtract",
    "GL_EXT_blend_func_separate",
    "GL_EXT_texture_edge_clamp",
    "GL_SGIS_texture_edge_clamp",
    "GL_ARB_texture_border_clamp",
    "GL_EXT_texture_object",
    "GL_EXT_vertex_array",
    "GL_ARB_texture_mirrored_repeat",
    "GL_SGIS_generate_mipmap",
    "GL_ARB_multisample",
    "GL_ARB_blend_func_extended",
];

/// (`at` whole, here and in the helpers below: a 64-bit program's array
/// may be above 4 GiB, #2226.)
fn read_floats(memory: &mut dyn GuestMemory, at: impl Into<u64>, n: usize) -> Vec<f32> {
    let bytes = memory.read_bytes_at(at.into(), n * 4).unwrap_or_default();
    (0..n).map(|i| bytes.get(i * 4..i * 4 + 4).map_or(0.0, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))).collect()
}

fn read_words(memory: &mut dyn GuestMemory, at: impl Into<u64>, n: usize) -> Vec<u32> {
    let bytes = memory.read_bytes_at(at.into(), n * 4).unwrap_or_default();
    (0..n).map(|i| bytes.get(i * 4..i * 4 + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))).collect()
}

/// Write `text` as a C string into `buffer` of `size` bytes, its length
/// (without the terminator) at `length` when that is not null.
fn write_string(memory: &mut dyn GuestMemory, text: &str, size: u32, length: u64, buffer: u64) {
    let n = (text.len() as u32).min(size.saturating_sub(1));
    if buffer != 0 && size > 0 {
        let mut bytes = text.as_bytes()[..n as usize].to_vec();
        bytes.push(0);
        let _ = memory.write_bytes_at(buffer, &bytes);
    }
    if length != 0 {
        let _ = memory.write_u32_at(length, n);
    }
}

fn gen_names(memory: &mut dyn GuestMemory, n: u32, out: impl Into<u64>, next: &mut u32, taken: impl Fn(u32) -> bool) {
    let out: u64 = out.into();
    for i in 0..n.min(65536) {
        loop {
            *next += 1;
            if !taken(*next) {
                break;
            }
        }
        let _ = memory.write_u32_at(out + u64::from(i) * 4, *next);
    }
}

fn names(memory: &mut dyn GuestMemory, n: u32, at: impl Into<u64>) -> Vec<u32> {
    read_words(memory, at, n.min(65536) as usize)
}

/// Run `f` on the current context (0 without one).
fn cur<R: Default>(ctx: &ApiContext, thread: u32, f: impl FnOnce(&mut Context, &mut Client) -> R) -> R {
    with_current(ctx, thread, f).unwrap_or_default()
}

fn set_error(c: &mut Context, error: u32) {
    if c.error == gl::GL_NO_ERROR {
        c.error = error;
    }
}

/// The buffer bound to `target`.
fn bound_buffer(c: &Context, target: u32) -> u32 {
    match target {
        GL_ARRAY_BUFFER => c.array_buffer,
        GL_ELEMENT_ARRAY_BUFFER => vao(c).element_buffer,
        t => c.other_buffers.get(&t).copied().unwrap_or(0),
    }
}

pub fn vao(c: &Context) -> &gl_objects::VertexArray {
    if c.vertex_array == 0 {
        &c.default_vao
    } else {
        c.objects.vertex_arrays.get(&c.vertex_array).unwrap_or(&c.default_vao)
    }
}

fn vao_mut(c: &mut Context) -> &mut gl_objects::VertexArray {
    if c.vertex_array == 0 || !c.objects.vertex_arrays.contains_key(&c.vertex_array) {
        &mut c.default_vao
    } else {
        c.objects.vertex_arrays.get_mut(&c.vertex_array).unwrap()
    }
}

use super::objects as gl_objects;

/// Perform a call of a function here; None when it is not one.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, name: &str, a: &Args, wide: bool) -> Option<u64> {
    let name = canonical(name);
    own_signature(name)?;
    let ptr_size = if wide { 8 } else { 4 };
    Some(match name {
        // ── Buffer objects ──────────────────────────────────────────
        "glGenBuffers" => {
            let (n, out) = (a.u(0), a.p(1));
            let mut next = cur(ctx, thread, |c, _| c.objects.next_buffer);
            let taken: Vec<u32> = cur(ctx, thread, |c, _| c.objects.buffers.keys().copied().collect());
            gen_names(memory, n, out, &mut next, |x| taken.contains(&x));
            cur(ctx, thread, |c, _| c.objects.next_buffer = next);
            0
        }
        "glDeleteBuffers" => {
            let list = names(memory, a.u(0), a.p(1));
            cur(ctx, thread, |c, client| {
                for b in list.into_iter().filter(|b| *b != 0) {
                    c.objects.buffers.remove(&b);
                    if c.array_buffer == b {
                        c.array_buffer = 0;
                    }
                    let v = vao_mut(c);
                    if v.element_buffer == b {
                        v.element_buffer = 0;
                    }
                    for at in v.attribs.iter_mut().filter(|at| at.buffer == b) {
                        at.buffer = 0;
                    }
                    for arr in [&mut client.vertex, &mut client.color, &mut client.secondary_color, &mut client.texcoord, &mut client.normal, &mut client.fog, &mut client.edge] {
                        if arr.buffer == b {
                            arr.buffer = 0;
                        }
                    }
                    for arr in client.multi.iter_mut().filter(|arr| arr.buffer == b) {
                        arr.buffer = 0;
                    }
                    c.other_buffers.retain(|_, x| *x != b);
                }
            });
            0
        }
        "glBindBuffer" => {
            let (target, buffer) = (a.u(0), a.u(1));
            cur(ctx, thread, |c, _| {
                if buffer != 0 {
                    c.objects.buffers.entry(buffer).or_default();
                }
                match target {
                    GL_ARRAY_BUFFER => c.array_buffer = buffer,
                    GL_ELEMENT_ARRAY_BUFFER => vao_mut(c).element_buffer = buffer,
                    t => {
                        c.other_buffers.insert(t, buffer);
                    }
                }
            });
            0
        }
        "glIsBuffer" => u64::from(cur(ctx, thread, |c, _| c.objects.buffers.contains_key(&a.u(0)))),
        "glBufferData" => {
            // (The data whole, here and in the two calls below, #2226.)
            let (target, size, data, usage) = (a.u(0), a.u(1), a.p(2), a.u(3));
            if size > 256 << 20 {
                cur(ctx, thread, |c, _| set_error(c, 0x0505)); // GL_OUT_OF_MEMORY
                return Some(0);
            }
            let bytes = if data != 0 { memory.read_bytes_at(data, size as usize).unwrap_or_else(|| vec![0; size as usize]) } else { vec![0; size as usize] };
            cur(ctx, thread, |c, _| {
                let b = bound_buffer(c, target);
                match c.objects.buffers.get_mut(&b).filter(|_| b != 0) {
                    Some(buffer) => {
                        buffer.data = bytes;
                        buffer.usage = usage;
                    }
                    None => set_error(c, gl::GL_INVALID_OPERATION),
                }
            });
            0
        }
        "glBufferSubData" => {
            let (target, offset, size, data) = (a.u(0), a.u(1), a.u(2), a.p(3));
            let bytes = memory.read_bytes_at(data, size as usize).unwrap_or_default();
            cur(ctx, thread, |c, _| {
                let b = bound_buffer(c, target);
                match c.objects.buffers.get_mut(&b).filter(|_| b != 0) {
                    Some(buffer) if (offset + size) as usize <= buffer.data.len() => {
                        buffer.data[offset as usize..(offset + size) as usize].copy_from_slice(&bytes[..(size as usize).min(bytes.len())]);
                    }
                    _ => set_error(c, gl::GL_INVALID_VALUE),
                }
            });
            0
        }
        "glGetBufferSubData" => {
            let (target, offset, size, out) = (a.u(0), a.u(1), a.u(2), a.p(3));
            let bytes = cur(ctx, thread, |c, _| {
                let b = bound_buffer(c, target);
                c.objects.buffers.get(&b).and_then(|b| b.data.get(offset as usize..(offset + size) as usize).map(<[u8]>::to_vec)).unwrap_or_default()
            });
            let _ = memory.write_bytes_at(out, &bytes);
            0
        }
        "glGetBufferParameteriv" => {
            let (target, pname, out) = (a.u(0), a.u(1), a.p(2));
            let value = cur(ctx, thread, |c, _| {
                let b = bound_buffer(c, target);
                c.objects.buffers.get(&b).map_or(0, |b| match pname {
                    0x8764 => b.data.len() as u32,       // GL_BUFFER_SIZE
                    0x8765 => b.usage,                   // GL_BUFFER_USAGE
                    0x88BC => u32::from(b.mapped.is_some()), // GL_BUFFER_MAPPED
                    0x88BB => 0x88BA,                    // GL_BUFFER_ACCESS: READ_WRITE
                    _ => 0,
                })
            });
            let _ = memory.write_u32_at(out, value);
            0
        }
        "glGetBufferPointerv" => {
            let (target, pname, out) = (a.u(0), a.u(1), a.p(2));
            let pointer = cur(ctx, thread, |c, _| {
                if !matches!(target, 0x8892 | 0x8893 | 0x88EB | 0x88EC | 0x8A11 | 0x8C2A | 0x8C8E | 0x8F36 | 0x8F37) || pname != 0x88BD {
                    set_error(c, gl::GL_INVALID_ENUM);
                    return None;
                }
                let b = bound_buffer(c, target);
                let Some(buf) = c.objects.buffers.get(&b).filter(|_| b != 0) else {
                    set_error(c, gl::GL_INVALID_OPERATION);
                    return None;
                };
                Some(buf.mapped.map_or(0, |(va, ..)| u64::from(va)))
            });
            if let Some(p) = pointer {
                let _ = if wide { memory.write_u64_at(out, p) } else { memory.write_u32_at(out, p as u32) };
            }
            0
        }
        "glMapBuffer" | "glMapBufferRange" => {
            let target = a.u(0);
            let (offset, length, write) = if name == "glMapBuffer" { (0, u32::MAX, a.u(1) != 0x88B8) } else { (a.u(1), a.u(2), a.u(3) & 0x2 != 0) };
            let data = cur(ctx, thread, |c, _| {
                let b = bound_buffer(c, target);
                c.objects.buffers.get(&b).filter(|b| b.mapped.is_none()).map(|buf| {
                    let end = if length == u32::MAX { buf.data.len() } else { (offset + length) as usize };
                    (b, buf.data.get(offset as usize..end.min(buf.data.len())).map(<[u8]>::to_vec).unwrap_or_default())
                })
            });
            let Some((b, bytes)) = data else { return Some(0) };
            let va = ctx.shared.borrow_mut().heap.alloc(bytes.len().max(1) as u32).unwrap_or(0);
            if va == 0 {
                return Some(0);
            }
            let _ = memory.write_bytes(va, &bytes);
            cur(ctx, thread, |c, _| {
                if let Some(buffer) = c.objects.buffers.get_mut(&b) {
                    buffer.mapped = Some((va, offset, bytes.len() as u32, write));
                }
            });
            u64::from(va)
        }
        "glFlushMappedBufferRange" => 0,
        "glUnmapBuffer" => {
            let target = a.u(0);
            let mapped = cur(ctx, thread, |c, _| {
                let b = bound_buffer(c, target);
                c.objects.buffers.get_mut(&b).and_then(|buf| buf.mapped.take()).map(|m| (b, m))
            });
            let Some((b, (va, offset, length, write))) = mapped else { return Some(0) };
            if write {
                let bytes = memory.read_bytes(va, length as usize).unwrap_or_default();
                cur(ctx, thread, |c, _| {
                    if let Some(buf) = c.objects.buffers.get_mut(&b) {
                        let end = (offset as usize + bytes.len()).min(buf.data.len());
                        let n = end.saturating_sub(offset as usize);
                        buf.data[offset as usize..end].copy_from_slice(&bytes[..n]);
                    }
                });
            }
            ctx.shared.borrow_mut().heap.free(va);
            1
        }
        "glCopyBufferSubData" => {
            let (read, write, from, to, size) = (a.u(0), a.u(1), a.u(2), a.u(3), a.u(4));
            cur(ctx, thread, |c, _| {
                let (r, w) = (bound_buffer(c, read), bound_buffer(c, write));
                let bytes = c.objects.buffers.get(&r).and_then(|b| b.data.get(from as usize..(from + size) as usize).map(<[u8]>::to_vec));
                match (bytes, c.objects.buffers.get_mut(&w)) {
                    (Some(bytes), Some(buf)) if (to + size) as usize <= buf.data.len() => {
                        buf.data[to as usize..(to + size) as usize].copy_from_slice(&bytes);
                    }
                    _ => set_error(c, gl::GL_INVALID_VALUE),
                }
            });
            0
        }
        "glBindBufferBase" | "glBindBufferRange" => {
            let (target, index, buffer) = (a.u(0), a.u(1), a.u(2));
            let (offset, size) = if name == "glBindBufferRange" { (a.u(3), a.u(4)) } else { (0, 0) };
            cur(ctx, thread, |c, _| {
                if buffer != 0 {
                    c.objects.buffers.entry(buffer).or_default();
                }
                c.other_buffers.insert(target, buffer);
                if target == GL_UNIFORM_BUFFER {
                    if let Some(slot) = c.uniform_buffers.get_mut(index as usize) {
                        *slot = (buffer, offset, size);
                    } else {
                        set_error(c, gl::GL_INVALID_VALUE);
                    }
                }
            });
            0
        }
        // ── Vertex arrays and attributes ────────────────────────────
        "glGenVertexArrays" => {
            let (n, out) = (a.u(0), a.p(1));
            let mut next = cur(ctx, thread, |c, _| c.objects.next_vertex_array);
            let taken: Vec<u32> = cur(ctx, thread, |c, _| c.objects.vertex_arrays.keys().copied().collect());
            gen_names(memory, n, out, &mut next, |x| taken.contains(&x));
            cur(ctx, thread, |c, _| c.objects.next_vertex_array = next);
            0
        }
        "glDeleteVertexArrays" => {
            let list = names(memory, a.u(0), a.p(1));
            cur(ctx, thread, |c, _| {
                for v in list {
                    c.objects.vertex_arrays.remove(&v);
                    if c.vertex_array == v {
                        c.vertex_array = 0;
                    }
                }
            });
            0
        }
        "glBindVertexArray" => {
            let v = a.u(0);
            cur(ctx, thread, |c, _| {
                if v != 0 {
                    c.objects.vertex_arrays.entry(v).or_default();
                }
                c.vertex_array = v;
            });
            0
        }
        "glIsVertexArray" => u64::from(cur(ctx, thread, |c, _| c.objects.vertex_arrays.contains_key(&a.u(0)))),
        "glVertexAttribPointer" | "glVertexAttribIPointer" => {
            let integer = name == "glVertexAttribIPointer";
            let (index, size, kind) = (a.u(0), a.u(1), a.u(2));
            let (normalized, stride, pointer) = if integer { (false, a.u(3), a.p(4)) } else { (a.u(3) & 0xFF != 0, a.u(4), a.p(5)) };
            cur(ctx, thread, |c, _| {
                if index as usize >= MAX_ATTRIBS {
                    return set_error(c, gl::GL_INVALID_VALUE);
                }
                let buffer = c.array_buffer;
                let at = &mut vao_mut(c).attribs[index as usize];
                let enabled = at.enabled;
                let divisor = at.divisor;
                *at = Attrib { enabled, size, kind, normalized, integer, stride, pointer, buffer, divisor };
            });
            0
        }
        "glEnableVertexAttribArray" | "glDisableVertexAttribArray" => {
            let on = name == "glEnableVertexAttribArray";
            cur(ctx, thread, |c, _| match vao_mut(c).attribs.get_mut(a.u(0) as usize) {
                Some(at) => at.enabled = on,
                None => set_error(c, gl::GL_INVALID_VALUE),
            });
            0
        }
        "glVertexAttribDivisor" => {
            cur(ctx, thread, |c, _| {
                if let Some(at) = vao_mut(c).attribs.get_mut(a.u(0) as usize) {
                    at.divisor = a.u(1);
                }
            });
            0
        }
        "glGetVertexAttribiv" | "glGetVertexAttribfv" | "glGetVertexAttribdv" => {
            let (index, pname, out) = (a.u(0), a.u(1), a.p(2));
            let values: Vec<f32> = cur(ctx, thread, |c, _| {
                let Some(at) = vao(c).attribs.get(index as usize).copied() else { return Vec::new() };
                match pname {
                    0x8622 => vec![f32::from(u8::from(at.enabled))], // ENABLED
                    0x8623 => vec![at.components() as f32],         // SIZE
                    0x8624 => vec![at.stride as f32],               // STRIDE
                    0x8625 => vec![if at.kind == 0 { 0x1406 as f32 } else { at.kind as f32 }], // TYPE
                    0x886A => vec![f32::from(u8::from(at.normalized))], // NORMALIZED
                    0x889F => vec![at.buffer as f32],               // BUFFER_BINDING
                    0x88FD => vec![f32::from(u8::from(at.integer))], // INTEGER
                    0x88FE => vec![at.divisor as f32],              // DIVISOR
                    0x8626 => c.generic.get(index as usize).map(|g| g.map(f32::from_bits).to_vec()).unwrap_or_default(), // CURRENT
                    _ => Vec::new(),
                }
            });
            for (i, v) in values.iter().enumerate() {
                if name == "glGetVertexAttribdv" {
                    let _ = memory.write_u64_at(out + 8 * i as u64, f64::from(*v).to_bits());
                    continue;
                }
                let bits = if name == "glGetVertexAttribfv" { v.to_bits() } else { *v as i32 as u32 };
                let _ = memory.write_u32_at(out + 4 * i as u64, bits);
            }
            0
        }
        "glGetVertexAttribPointerv" => {
            let pointer = cur(ctx, thread, |c, _| vao(c).attribs.get(a.u(0) as usize).map_or(0, |at| at.pointer));
            let _ = if wide { memory.write_u64_at(a.p(2), pointer) } else { memory.write_u32_at(a.p(2), pointer as u32) };
            0
        }
        "glLoadTransposeMatrixf" | "glLoadTransposeMatrixd" | "glMultTransposeMatrixf" | "glMultTransposeMatrixd" => {
            let m = super::shading::transpose(&super::api::matrix_at(memory, a.p(0), name.ends_with('d')));
            let cmd = if name.starts_with("glLoad") { Cmd::LoadMatrix(m) } else { Cmd::MultMatrix(m) };
            cur(ctx, thread, |c, _| c.command(cmd));
            0
        }
        "glSecondaryColorPointer" => {
            let (size, kind, stride, pointer) = (a.i(0), a.u(1), a.i(2), a.p(3));
            cur(ctx, thread, |c, client| {
                if (size != 3 && size as u32 != 0x80E1) || stride < 0 {
                    return set_error(c, gl::GL_INVALID_VALUE);
                }
                if !matches!(kind, 0x1400..=0x1406 | 0x140A | 0x140B) {
                    return set_error(c, gl::GL_INVALID_ENUM);
                }
                client.secondary_color = super::api::Array {
                    enabled: client.secondary_color.enabled,
                    size: size as u32,
                    kind,
                    stride: stride as u32,
                    pointer,
                    buffer: c.array_buffer,
                };
            });
            0
        }
        "glFogCoordPointer" => {
            let (kind, stride, pointer) = (a.u(0), a.i(1), a.p(2));
            cur(ctx, thread, |c, client| {
                if stride < 0 {
                    return set_error(c, gl::GL_INVALID_VALUE);
                }
                if !matches!(kind, 0x1406 | 0x140A | 0x140B) {
                    return set_error(c, gl::GL_INVALID_ENUM);
                }
                client.fog = super::api::Array {
                    enabled: client.fog.enabled,
                    size: 1,
                    kind,
                    stride: stride as u32,
                    pointer,
                    buffer: c.array_buffer,
                };
            });
            0
        }
        n if n.starts_with("glSecondaryColor3") => {
            let c = secondary_color(memory, n, a);
            cur(ctx, thread, |ctx, _| ctx.command(Cmd::SecondaryColor(c)));
            0
        }
        n if n.starts_with("glVertexAttrib") => {
            vertex_attrib(ctx, memory, thread, n, a);
            0
        }
        n if n.starts_with("glMultiTexCoord") => {
            // A unit's current coordinates (unit 0's: glTexCoord's).
            let unit = a.u(0).wrapping_sub(0x84C0);
            let count = n[15..].chars().next().and_then(|c| c.to_digit(10)).unwrap_or(4) as usize;
            let values: Vec<f32> = if n.ends_with('v') {
                super::api::read_values(memory, a.p(1), super::api::suffix_kind(n), count, false)
            } else if n.ends_with('f') || n.ends_with('d') {
                (1..=count).map(|i| a.f(i)).collect()
            } else if n.ends_with('s') {
                (1..=count).map(|i| a.u(i) as u16 as i16 as f32).collect()
            } else {
                (1..=count).map(|i| a.i(i) as f32).collect()
            };
            let get = |i: usize, d: f32| values.get(i).copied().unwrap_or(d);
            let t = [get(0, 0.0), if count > 1 { get(1, 0.0) } else { 0.0 }, if count > 2 { get(2, 0.0) } else { 0.0 }, if count > 3 { get(3, 1.0) } else { 1.0 }];
            cur(ctx, thread, |c, _| c.command(Cmd::MultiTexCoord(unit, t)));
            0
        }
        // ── Shaders and programs ────────────────────────────────────
        "glCreateShader" => {
            let kind = a.u(0);
            if kind != GL_VERTEX_SHADER && kind != GL_FRAGMENT_SHADER && kind != super::objects::GL_GEOMETRY_SHADER {
                cur(ctx, thread, |c, _| set_error(c, gl::GL_INVALID_ENUM));
                return Some(0);
            }
            u64::from(cur(ctx, thread, |c, _| {
                c.objects.next_shader += 1;
                let n = c.objects.next_shader;
                c.objects.shaders.insert(n, ShaderObject { kind, ..ShaderObject::default() });
                n
            }))
        }
        "glCreateProgram" => u64::from(cur(ctx, thread, |c, _| {
            c.objects.next_shader += 1;
            let n = c.objects.next_shader;
            c.objects.programs.insert(n, ProgramObject::default());
            n
        })),
        "glShaderSource" => {
            // (The array of strings, each string and the lengths whole: a
            // string above 4 GiB was read at its low half, #2226.)
            let (shader, count, strings, lengths) = (a.u(0), a.u(1), a.p(2), a.p(3));
            let mut source = String::new();
            for i in 0..u64::from(count.min(4096)) {
                let p = if wide { memory.read_u64_at(strings + i * 8).unwrap_or(0) } else { u64::from(memory.read_u32_at(strings + i * 4).unwrap_or(0)) };
                let length = if lengths != 0 { memory.read_u32_at(lengths + i * 4).unwrap_or(u32::MAX) as i32 } else { -1 };
                let bytes = if length < 0 {
                    // (However long: libvgcode's segment shader is 6 kB
                    // in one string, and lost its end, #2962.)
                    crate::kernel::memory::read_long_cstr_at(memory, p)
                } else {
                    memory.read_bytes_at(p, length as usize).unwrap_or_default()
                };
                source.push_str(&String::from_utf8_lossy(&bytes));
            }
            cur(ctx, thread, |c, _| match c.objects.shaders.get_mut(&shader) {
                Some(s) => s.source = source,
                None => set_error(c, gl::GL_INVALID_VALUE),
            });
            0
        }
        "glCompileShader" => {
            let shader = a.u(0);
            // A source compiled before takes that outcome (VLC compiles
            // the same shaders each time it loops a clip, 10 ms each);
            // another is compiled without the process's lock (#214).
            let unit = cur(ctx, thread, |c, _| c.objects.shaders.get(&shader).map(|s| (s.stage(), s.source.clone()))).map(|(stage, source)| {
                let (unit, fresh) = match super::api::compiled_before(ctx, stage, &source) {
                    Some(unit) => (unit, false),
                    None => {
                        let unit = crate::win32::slow::rendering(ctx, || super::glsl::compile(stage, &source));
                        super::api::remember_compiled(ctx, stage, source.clone(), unit.clone());
                        (unit, true)
                    }
                };
                (source, unit, fresh)
            });
            let trace = cur(ctx, thread, |c, _| match c.objects.shaders.get_mut(&shader) {
                Some(s) => {
                    let fresh = match unit {
                        // (Its source changed meanwhile, on another thread.)
                        Some((source, unit, fresh)) if source == s.source => {
                            s.compiled_as(unit);
                            fresh
                        }
                        _ => {
                            s.compile();
                            true
                        }
                    };
                    let mut lines = Vec::new();
                    if super::api::frames::trace() {
                        // Its source the first time only: the lines it
                        // took on the serial port were most of the call.
                        lines.push(if fresh {
                            format!("[gl frames] shader {shader} (compiled: {}):\n{}", s.status, s.source)
                        } else {
                            format!("[gl frames] shader {shader} (compiled before: {})", s.status)
                        });
                    }
                    if super::api::trace() && !s.status {
                        lines.push(format!("[gl] shader {shader} did not compile: {}", s.log));
                    }
                    lines
                }
                None => {
                    set_error(c, gl::GL_INVALID_VALUE);
                    Vec::new()
                }
            });
            // Printed without the process's lock (a line on the bare-metal
            // kernel's serial port takes about 3 ms).
            if !trace.is_empty() {
                crate::kernel::lock::released(|| trace.iter().for_each(|line| eprintln!("{line}")));
            }
            0
        }
        "glDeleteShader" => {
            let shader = a.u(0);
            cur(ctx, thread, |c, _| {
                let attached = c.objects.programs.values().any(|p| p.shaders.contains(&shader));
                if attached {
                    if let Some(s) = c.objects.shaders.get_mut(&shader) {
                        s.delete_pending = true;
                    }
                } else {
                    c.objects.shaders.remove(&shader);
                }
            });
            0
        }
        "glDeleteObjectARB" => {
            let object = a.u(0);
            cur(ctx, thread, |c, _| {
                if c.objects.programs.remove(&object).is_some() {
                    if c.program == object {
                        c.program = 0;
                    }
                } else {
                    c.objects.shaders.remove(&object);
                }
            });
            0
        }
        "glIsShader" => u64::from(cur(ctx, thread, |c, _| c.objects.shaders.contains_key(&a.u(0)))),
        "glIsProgram" => u64::from(cur(ctx, thread, |c, _| c.objects.programs.contains_key(&a.u(0)))),
        "glAttachShader" | "glDetachShader" => {
            let (program, shader) = (a.u(0), a.u(1));
            cur(ctx, thread, |c, _| {
                let known = c.objects.shaders.contains_key(&shader);
                match c.objects.programs.get_mut(&program) {
                    Some(p) if known => {
                        if name == "glAttachShader" {
                            if !p.shaders.contains(&shader) {
                                p.shaders.push(shader);
                            }
                        } else {
                            p.shaders.retain(|s| *s != shader);
                        }
                    }
                    _ => set_error(c, gl::GL_INVALID_VALUE),
                }
                if name == "glDetachShader" && c.objects.shaders.get(&shader).is_some_and(|s| s.delete_pending) {
                    c.objects.shaders.remove(&shader);
                }
            });
            0
        }
        "glBindAttribLocation" => {
            let text = String::from_utf8_lossy(&crate::kernel::memory::read_cstr_at(memory, a.p(2))).into_owned();
            cur(ctx, thread, |c, _| {
                if let Some(p) = c.objects.programs.get_mut(&a.u(0)) {
                    p.attrib_bindings.insert(text, a.u(1));
                }
            });
            0
        }
        "glBindFragDataLocation" => {
            let text = String::from_utf8_lossy(&crate::kernel::memory::read_cstr_at(memory, a.p(2))).into_owned();
            cur(ctx, thread, |c, _| {
                if let Some(p) = c.objects.programs.get_mut(&a.u(0)) {
                    p.frag_bindings.insert(text, a.u(1));
                }
            });
            0
        }
        "glBindFragDataLocationIndexed" => {
            // Index 1 is the second output (`glsl::codegen`).
            let text = String::from_utf8_lossy(&crate::kernel::memory::read_cstr_at(memory, a.p(3))).into_owned();
            let (color, index) = (a.u(1), a.u(2));
            cur(ctx, thread, |c, _| match c.objects.programs.get_mut(&a.u(0)) {
                Some(p) if index <= 1 && color.saturating_add(index) < 8 => {
                    p.frag_bindings.insert(text, color + index);
                }
                _ => set_error(c, gl::GL_INVALID_VALUE),
            });
            0
        }
        "glLinkProgram" => {
            let program = a.u(0);
            cur(ctx, thread, |c, _| {
                let Some(p) = c.objects.programs.get(&program) else { return set_error(c, gl::GL_INVALID_VALUE) };
                let units: Vec<_> = p.shaders.iter().filter_map(|s| c.objects.shaders.get(s)).map(|s| (s.stage(), s.compiled.clone())).collect();
                if let Some(p) = c.objects.programs.get_mut(&program) {
                    p.link(&units);
                    if super::api::trace() {
                        eprintln!("[gl] program {program} linked: {} {}", p.status, p.log);
                    }
                }
            });
            0
        }
        "glValidateProgram" => {
            cur(ctx, thread, |c, _| {
                if let Some(p) = c.objects.programs.get_mut(&a.u(0)) {
                    p.validated = p.status;
                }
            });
            0
        }
        "glUseProgram" => {
            let program = a.u(0);
            cur(ctx, thread, |c, _| {
                if program != 0 && !c.objects.programs.get(&program).is_some_and(|p| p.status) {
                    return set_error(c, gl::GL_INVALID_OPERATION);
                }
                let old = c.program;
                c.program = program;
                if old != program && c.objects.programs.get(&old).is_some_and(|p| p.delete_pending) {
                    c.objects.programs.remove(&old);
                }
            });
            0
        }
        "glDeleteProgram" => {
            let program = a.u(0);
            cur(ctx, thread, |c, _| {
                if c.program == program {
                    if let Some(p) = c.objects.programs.get_mut(&program) {
                        p.delete_pending = true;
                    }
                } else if let Some(p) = c.objects.programs.remove(&program) {
                    for s in p.shaders {
                        if c.objects.shaders.get(&s).is_some_and(|s| s.delete_pending) {
                            c.objects.shaders.remove(&s);
                        }
                    }
                }
            });
            0
        }
        "glGetShaderiv" | "glGetProgramiv" | "glGetObjectParameterivARB" | "glGetObjectParameterfvARB" => {
            let (object, pname, out) = (a.u(0), a.u(1), a.p(2));
            let value = cur(ctx, thread, |c, _| -> Option<u32> {
                if let Some(s) = c.objects.shaders.get(&object) {
                    return Some(match pname {
                        0x8B4F => s.kind,                             // GL_SHADER_TYPE
                        0x8B80 => u32::from(s.delete_pending),        // GL_DELETE_STATUS
                        0x8B81 => u32::from(s.status),                // GL_COMPILE_STATUS
                        0x8B84 => s.log.len() as u32 + u32::from(!s.log.is_empty()), // GL_INFO_LOG_LENGTH
                        0x8B88 => s.source.len() as u32 + 1,          // GL_SHADER_SOURCE_LENGTH
                        0x8B4E => 0x8B48,                             // GL_OBJECT_TYPE_ARB: SHADER_OBJECT
                        0x8B4D => s.kind,                             // GL_OBJECT_SUBTYPE_ARB
                        _ => return None,
                    });
                }
                let p = c.objects.programs.get(&object)?;
                Some(match pname {
                    0x8B80 => u32::from(p.delete_pending),
                    0x8B82 => u32::from(p.status),     // GL_LINK_STATUS
                    0x8B83 => u32::from(p.validated),  // GL_VALIDATE_STATUS
                    0x8B84 => p.log.len() as u32 + u32::from(!p.log.is_empty()),
                    0x8B85 => p.shaders.len() as u32,  // GL_ATTACHED_SHADERS
                    0x8B86 => p.active.len() as u32,   // GL_ACTIVE_UNIFORMS
                    0x8B87 => p.active.iter().map(|u| u.name.len() as u32 + 1).max().unwrap_or(0),
                    0x8B89 => p.attributes.len() as u32, // GL_ACTIVE_ATTRIBUTES
                    0x8B8A => p.attributes.iter().map(|x| x.0.len() as u32 + 1).max().unwrap_or(0),
                    0x8A36 => p.linked.as_ref().map_or(0, |l| l.layout.blocks.len() as u32), // GL_ACTIVE_UNIFORM_BLOCKS
                    0x8A35 => p.linked.as_ref().map_or(0, |l| l.layout.blocks.iter().map(|b| b.name.len() as u32 + 1).max().unwrap_or(0)),
                    0x8B4E => 0x8B40, // GL_PROGRAM_OBJECT_ARB
                    _ => return None,
                })
            });
            match value {
                Some(v) => {
                    let bits = if name == "glGetObjectParameterfvARB" { (v as f32).to_bits() } else { v };
                    let _ = memory.write_u32_at(out, bits);
                }
                None => cur(ctx, thread, |c, _| set_error(c, gl::GL_INVALID_ENUM)),
            }
            0
        }
        "glGetShaderInfoLog" | "glGetProgramInfoLog" | "glGetInfoLogARB" | "glGetShaderSource" => {
            let (object, size, length, out) = (a.u(0), a.u(1), a.p(2), a.p(3));
            let text = cur(ctx, thread, |c, _| {
                if name == "glGetShaderSource" {
                    return c.objects.shaders.get(&object).map(|s| s.source.clone()).unwrap_or_default();
                }
                c.objects
                    .shaders
                    .get(&object)
                    .map(|s| s.log.clone())
                    .or_else(|| c.objects.programs.get(&object).map(|p| p.log.clone()))
                    .unwrap_or_default()
            });
            write_string(memory, &text, size, length, out);
            0
        }
        "glGetAttachedShaders" => {
            let (program, max, count, out) = (a.u(0), a.u(1), a.p(2), a.p(3));
            let shaders = cur(ctx, thread, |c, _| c.objects.programs.get(&program).map(|p| p.shaders.clone()).unwrap_or_default());
            let n = (shaders.len() as u32).min(max);
            for (i, s) in shaders.iter().take(n as usize).enumerate() {
                let _ = memory.write_u32_at(out + 4 * i as u64, *s);
            }
            if count != 0 {
                let _ = memory.write_u32_at(count, n);
            }
            0
        }
        "glGetHandleARB" => u64::from(cur(ctx, thread, |c, _| c.program)),
        "glGetAttribLocation" | "glGetUniformLocation" | "glGetFragDataLocation" | "glGetUniformBlockIndex" => {
            let text = String::from_utf8_lossy(&crate::kernel::memory::read_cstr_at(memory, a.p(1))).into_owned();
            let program = a.u(0);
            let v = cur(ctx, thread, |c, _| {
                let Some(p) = c.objects.programs.get(&program) else {
                    set_error(c, gl::GL_INVALID_VALUE);
                    return -1;
                };
                match name {
                    "glGetAttribLocation" => p.attrib_location(&text),
                    "glGetUniformLocation" => p.uniform_location(&text),
                    "glGetUniformBlockIndex" => p
                        .linked
                        .as_ref()
                        .and_then(|l| l.layout.blocks.iter().position(|b| b.name == text))
                        .map_or(-1, |i| i as i32),
                    _ => p
                        .linked
                        .as_ref()
                        .and_then(|l| l.fragment.as_ref())
                        .and_then(|f| f.outputs.iter().find(|o| o.name == text))
                        .map_or(-1, |o| o.reg as i32),
                }
            });
            v as u32 as u64
        }
        "glGetActiveUniform" | "glGetActiveAttrib" => {
            let (program, index, size, length, out_size, out_type, out_name) = (a.u(0), a.u(1), a.u(2), a.p(3), a.p(4), a.p(5), a.p(6));
            let found = cur(ctx, thread, |c, _| {
                let p = c.objects.programs.get(&program)?;
                if name == "glGetActiveUniform" {
                    p.active.get(index as usize).map(|u| (u.name.clone(), u.size, u.ty.gl_enum()))
                } else {
                    p.attributes.get(index as usize).map(|(n, t, _)| (n.clone(), 1, t.gl_enum()))
                }
            });
            match found {
                Some((text, n, kind)) => {
                    write_string(memory, &text, size, length, out_name);
                    let _ = memory.write_u32_at(out_size, n);
                    let _ = memory.write_u32_at(out_type, kind);
                }
                None => cur(ctx, thread, |c, _| set_error(c, gl::GL_INVALID_VALUE)),
            }
            0
        }
        "glUniformBlockBinding" => {
            let (program, block, binding) = (a.u(0), a.u(1), a.u(2));
            cur(ctx, thread, |c, _| match c.objects.programs.get_mut(&program).and_then(|p| p.block_bindings.get_mut(block as usize)) {
                Some(b) => *b = binding,
                None => set_error(c, gl::GL_INVALID_VALUE),
            });
            0
        }
        "glGetActiveUniformBlockiv" => {
            let (program, block, pname, out) = (a.u(0), a.u(1), a.u(2), a.p(3));
            let v = cur(ctx, thread, |c, _| {
                let p = c.objects.programs.get(&program)?;
                let b = p.linked.as_ref()?.layout.blocks.get(block as usize)?;
                Some(match pname {
                    0x8A3F => *p.block_bindings.get(block as usize)?, // GL_UNIFORM_BLOCK_BINDING
                    0x8A40 => b.size,                                  // GL_UNIFORM_BLOCK_DATA_SIZE
                    0x8A41 => b.name.len() as u32 + 1,                 // NAME_LENGTH
                    0x8A42 => b.map.len() as u32,                      // ACTIVE_UNIFORMS
                    0x8A44 | 0x8A46 => 1,                              // REFERENCED_BY_VERTEX/FRAGMENT
                    _ => 0,
                })
            });
            if let Some(v) = v {
                let _ = memory.write_u32_at(out, v);
            }
            0
        }
        "glGetActiveUniformBlockName" => {
            let (program, block, size, length, out) = (a.u(0), a.u(1), a.u(2), a.p(3), a.p(4));
            let text = cur(ctx, thread, |c, _| {
                c.objects.programs.get(&program).and_then(|p| p.linked.as_ref()?.layout.blocks.get(block as usize).map(|b| b.name.clone())).unwrap_or_default()
            });
            write_string(memory, &text, size, length, out);
            0
        }
        n if n.starts_with("glUniformMatrix") => {
            let dims = &n[15..n.len() - 2];
            let (columns, rows) = match dims {
                "2" => (2, 2),
                "3" => (3, 3),
                "4" => (4, 4),
                d => {
                    let mut parts = d.split('x').map(|x| x.parse::<u32>().unwrap_or(4));
                    (parts.next().unwrap_or(4), parts.next().unwrap_or(4))
                }
            };
            let (location, count, transpose, at) = (a.i(0), a.u(1), a.u(2) & 0xFF != 0, a.p(3));
            let values = read_floats(memory, at, (columns * rows * count.min(4096)) as usize);
            cur(ctx, thread, |c, _| {
                let ok = c.objects.programs.get_mut(&c.program).is_some_and(|p| p.set_matrix(location, columns, rows, count, transpose, &values));
                if !ok {
                    set_error(c, gl::GL_INVALID_OPERATION);
                }
            });
            0
        }
        n if n.starts_with("glUniform") => {
            // glUniform{1,2,3,4}{f,i,ui}[v]
            let rest = &n[9..];
            let count = rest.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(1);
            let pointer = rest.ends_with('v');
            let kind_text = rest[1..].trim_end_matches('v');
            let kind = match kind_text {
                "f" => 'f',
                "ui" => 'u',
                _ => 'i',
            };
            let location = a.i(0);
            let (elements, values) = if pointer {
                let elements = a.u(1).min(4096);
                (elements, read_words(memory, a.p(2), (elements * count) as usize))
            } else {
                (1, (1..=count as usize).map(|i| if kind == 'f' { a.f(i).to_bits() } else { a.u(i) }).collect())
            };
            cur(ctx, thread, |c, _| {
                let ok = c.objects.programs.get_mut(&c.program).is_some_and(|p| p.set_uniform(location, count, kind, elements, &values));
                if !ok {
                    set_error(c, gl::GL_INVALID_OPERATION);
                }
            });
            0
        }
        "glGetUniformfv" | "glGetUniformiv" | "glGetUniformuiv" => {
            let (program, location, out) = (a.u(0), a.i(1), a.p(2));
            let values = cur(ctx, thread, |c, _| c.objects.programs.get(&program).and_then(|p| p.get_uniform(location)));
            if let Some((values, _base)) = values {
                for (i, v) in values.iter().enumerate() {
                    let bits = if name == "glGetUniformfv" { (*v as f32).to_bits() } else { *v as i64 as u32 };
                    let _ = memory.write_u32_at(out + 4 * i as u64, bits);
                }
            }
            0
        }
        // ── Draws ───────────────────────────────────────────────────
        "glDrawArraysInstanced" => {
            let cmd = draw(ctx, memory, thread, a.u(0), Indices::Range(a.u(1), a.u(2)), a.u(3), 0);
            cur(ctx, thread, |c, _| c.command(cmd));
            0
        }
        "glDrawElementsInstanced" | "glDrawElementsBaseVertex" => {
            let (instances, base) = if name == "glDrawElementsInstanced" { (a.u(4), 0) } else { (1, a.i(4)) };
            let cmd = draw(ctx, memory, thread, a.u(0), Indices::Elements(a.u(1), a.u(2), a.p(3)), instances, base);
            cur(ctx, thread, |c, _| c.command(cmd));
            0
        }
        "glDrawElementsInstancedBaseVertex" => {
            let cmd = draw(ctx, memory, thread, a.u(0), Indices::Elements(a.u(1), a.u(2), a.p(3)), a.u(4), a.i(5));
            cur(ctx, thread, |c, _| c.command(cmd));
            0
        }
        "glDrawRangeElementsBaseVertex" => {
            let cmd = draw(ctx, memory, thread, a.u(0), Indices::Elements(a.u(3), a.u(4), a.p(5)), 1, a.i(6));
            cur(ctx, thread, |c, _| c.command(cmd));
            0
        }
        "glMultiDrawArrays" => {
            let (mode, firsts, counts, n) = (a.u(0), a.p(1), a.p(2), a.u(3).min(65536));
            let f = read_words(memory, firsts, n as usize);
            let k = read_words(memory, counts, n as usize);
            for i in 0..n as usize {
                let cmd = draw(ctx, memory, thread, mode, Indices::Range(f[i], k[i]), 1, 0);
                cur(ctx, thread, |c, _| c.command(cmd));
            }
            0
        }
        "glMultiDrawElements" => {
            // (The counts, the array of index pointers and each of them
            // whole, #2226.)
            let (mode, counts, kind, offsets, n) = (a.u(0), a.p(1), a.u(2), a.p(3), a.u(4).min(65536));
            let k = read_words(memory, counts, n as usize);
            for i in 0..n {
                let offset = if wide { memory.read_u64_at(offsets + u64::from(i) * 8).unwrap_or(0) } else { u64::from(memory.read_u32_at(offsets + u64::from(i) * 4).unwrap_or(0)) };
                let cmd = draw(ctx, memory, thread, mode, Indices::Elements(k[i as usize], kind, offset), 1, 0);
                cur(ctx, thread, |c, _| c.command(cmd));
            }
            0
        }
        // ── Framebuffers and renderbuffers ──────────────────────────
        "glGenFramebuffers" | "glGenRenderbuffers" => {
            let (n, out) = (a.u(0), a.p(1));
            let fb = name == "glGenFramebuffers";
            let mut next = cur(ctx, thread, |c, _| if fb { c.objects.next_framebuffer } else { c.objects.next_renderbuffer });
            let taken: Vec<u32> = cur(ctx, thread, |c, _| {
                if fb {
                    c.objects.framebuffers.keys().copied().collect()
                } else {
                    c.objects.renderbuffers.keys().copied().collect()
                }
            });
            gen_names(memory, n, out, &mut next, |x| taken.contains(&x));
            cur(ctx, thread, |c, _| {
                if fb {
                    c.objects.next_framebuffer = next;
                } else {
                    c.objects.next_renderbuffer = next;
                }
            });
            0
        }
        "glDeleteFramebuffers" => {
            let list = names(memory, a.u(0), a.p(1));
            cur(ctx, thread, |c, _| {
                for f in list.into_iter().filter(|f| *f != 0) {
                    if c.draw_framebuffer == f {
                        c.bind_draw_framebuffer(0);
                    }
                    if c.read_framebuffer == f {
                        c.read_framebuffer = 0;
                    }
                    c.objects.framebuffers.remove(&f);
                }
            });
            0
        }
        "glDeleteRenderbuffers" => {
            let list = names(memory, a.u(0), a.p(1));
            cur(ctx, thread, |c, _| {
                for r in list {
                    c.objects.renderbuffers.remove(&r);
                    if c.renderbuffer == r {
                        c.renderbuffer = 0;
                    }
                }
            });
            0
        }
        "glBindFramebuffer" => {
            let (target, f) = (a.u(0), a.u(1));
            cur(ctx, thread, |c, _| {
                if f != 0 {
                    c.objects.framebuffers.entry(f).or_default();
                }
                match target {
                    0x8CA8 => c.read_framebuffer = f, // GL_READ_FRAMEBUFFER
                    0x8CA9 => c.bind_draw_framebuffer(f),
                    _ => {
                        c.bind_draw_framebuffer(f);
                        c.read_framebuffer = f;
                    }
                }
            });
            0
        }
        "glIsFramebuffer" => u64::from(cur(ctx, thread, |c, _| c.objects.framebuffers.contains_key(&a.u(0)))),
        "glIsRenderbuffer" => u64::from(cur(ctx, thread, |c, _| c.objects.renderbuffers.contains_key(&a.u(0)))),
        "glBindRenderbuffer" => {
            let r = a.u(1);
            cur(ctx, thread, |c, _| {
                if r != 0 {
                    c.objects.renderbuffers.entry(r).or_default();
                }
                c.renderbuffer = r;
            });
            0
        }
        "glRenderbufferStorage" | "glRenderbufferStorageMultisample" => {
            let (samples, format, w, h) = if name == "glRenderbufferStorage" { (0, a.u(1), a.u(2), a.u(3)) } else { (a.u(1), a.u(2), a.u(3), a.u(4)) };
            cur(ctx, thread, |c, _| c.renderbuffer_storage_multisample(samples, format, w, h));
            0
        }
        "glGetRenderbufferParameteriv" => {
            let (pname, out) = (a.u(1), a.p(2));
            let v = cur(ctx, thread, |c, _| {
                c.objects.renderbuffers.get(&c.renderbuffer).map_or(0, |r| match pname {
                    0x8D42 => r.width,
                    0x8D43 => r.height,
                    0x8D44 => r.format,
                    0x8D50..=0x8D53 => if r.is_depth() { 0 } else { 8 },
                    0x8D54 => if r.is_depth() { 24 } else { 0 },
                    0x8CAB => r.samples,                 // GL_RENDERBUFFER_SAMPLES
                    _ => 0,
                })
            });
            let _ = memory.write_u32_at(out, v);
            0
        }
        "glFramebufferTexture2D" | "glFramebufferTexture" | "glFramebufferTexture3D" | "glFramebufferTextureLayer" => {
            let target = a.u(0);
            let point = a.u(1);
            let (texture, level) = match name {
                "glFramebufferTexture2D" | "glFramebufferTexture3D" => (a.u(3), a.u(4)),
                _ => (a.u(2), a.u(3)),
            };
            // A layer: a cube map's face (by its target), a 3D texture's
            // slice, an array's layer.
            let layer = match name {
                "glFramebufferTexture2D" => a.u(2).wrapping_sub(0x8515) < 6,
                "glFramebufferTexture3D" | "glFramebufferTextureLayer" => true,
                _ => false,
            }
            .then(|| match name {
                "glFramebufferTexture2D" => a.u(2) - 0x8515,
                "glFramebufferTexture3D" => a.u(5),
                _ => a.u(4),
            });
            cur(ctx, thread, |c, _| {
                let f = if target == 0x8CA8 { c.read_framebuffer } else { c.draw_framebuffer };
                if f == 0 {
                    return set_error(c, gl::GL_INVALID_OPERATION);
                }
                let attachment = match (texture, layer) {
                    (0, _) => Attachment::None,
                    (t, Some(layer)) => Attachment::Layer(t, level, layer),
                    (t, None) => Attachment::Texture(t, level),
                };
                c.attach(f, point, attachment);
            });
            0
        }
        "glFramebufferRenderbuffer" => {
            let (target, point, r) = (a.u(0), a.u(1), a.u(3));
            cur(ctx, thread, |c, _| {
                let f = if target == 0x8CA8 { c.read_framebuffer } else { c.draw_framebuffer };
                if f == 0 {
                    return set_error(c, gl::GL_INVALID_OPERATION);
                }
                let attachment = if r == 0 { Attachment::None } else { Attachment::Renderbuffer(r) };
                c.attach(f, point, attachment);
            });
            0
        }
        "glCheckFramebufferStatus" => {
            let target = a.u(0);
            u64::from(cur(ctx, thread, |c, _| {
                let f = if target == 0x8CA8 { c.read_framebuffer } else { c.draw_framebuffer };
                c.framebuffer_status(f)
            }))
        }
        "glGetFramebufferAttachmentParameteriv" => {
            let (target, point, pname, out) = (a.u(0), a.u(1), a.u(2), a.p(3));
            let v = cur(ctx, thread, |c, _| {
                let f = if target == 0x8CA8 { c.read_framebuffer } else { c.draw_framebuffer };
                let fb = c.objects.framebuffers.get(&f)?;
                let at = match point {
                    0x8CE0..=0x8CE7 => fb.color[(point - 0x8CE0) as usize],
                    0x8D00 | 0x821A => fb.depth,
                    0x8D20 => fb.stencil,
                    _ => return None,
                };
                Some(match (pname, at) {
                    (0x8CD0, Attachment::None) => 0,
                    (0x8CD0, Attachment::Texture(..) | Attachment::Layer(..)) => 0x1702, // GL_TEXTURE
                    (0x8CD0, Attachment::Renderbuffer(_)) => 0x8D41,
                    (0x8CD1, Attachment::Texture(t, _) | Attachment::Layer(t, _, _)) | (0x8CD1, Attachment::Renderbuffer(t)) => t,
                    (0x8CD2, Attachment::Texture(_, l) | Attachment::Layer(_, l, _)) => l,
                    (0x8CD4, Attachment::Layer(_, _, layer)) => layer, // GL_FRAMEBUFFER_ATTACHMENT_TEXTURE_LAYER
                    (0x8CD3, Attachment::Layer(_, _, face)) => 0x8515 + face, // ..._CUBE_MAP_FACE
                    (0x8210, _) => 0x2601, // GL_FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING: LINEAR
                    _ => 0,
                })
            });
            if let Some(v) = v {
                let _ = memory.write_u32_at(out, v);
            }
            0
        }
        "glBlitFramebuffer" => {
            let src = [a.i(0), a.i(1), a.i(2), a.i(3)];
            let dst = [a.i(4), a.i(5), a.i(6), a.i(7)];
            cur(ctx, thread, |c, _| c.blit(src, dst, a.u(8)));
            0
        }
        "glGenerateMipmap" => {
            cur(ctx, thread, |c, _| {
                let name = c.bound_to(a.u(0));
                c.generate_mipmap_of(name)
            });
            0
        }
        "glDrawBuffers" => {
            let (n, at) = (a.u(0).min(8), a.p(1));
            let buffers = read_words(memory, at, n as usize);
            cur(ctx, thread, |c, _| c.command(Cmd::DrawBuffers(buffers)));
            0
        }
        "glFogCoordf" | "glFogCoordd" => {
            cur(ctx, thread, |c, _| c.command(Cmd::FogCoord(a.f(0))));
            0
        }
        // OpenGL 4.1's (ARB_ES2_compatibility) float forms of glDepthRange
        // and glClearDepth, which wgpu's OpenGL backend calls on any
        // version (#2010).
        "glDepthRangef" => {
            cur(ctx, thread, |c, _| c.command(Cmd::DepthRange(a.f(0), a.f(1))));
            0
        }
        "glClearDepthf" => {
            cur(ctx, thread, |c, _| c.command(Cmd::ClearDepth(a.f(0))));
            0
        }
        "glFogCoordfv" | "glFogCoorddv" => {
            let v = if name.ends_with("dv") {
                let bytes = memory.read_bytes_at(a.p(0), 8).unwrap_or_default();
                bytes.get(..8).map_or(0.0, |b| f64::from_le_bytes(b.try_into().unwrap_or([0; 8])) as f32)
            } else {
                read_floats(memory, a.p(0), 1)[0]
            };
            cur(ctx, thread, |c, _| c.command(Cmd::FogCoord(v)));
            0
        }
        "glBeginConditionalRender" => {
            cur(ctx, thread, |c, _| c.conditional = Some(a.u(0)));
            0
        }
        "glEndConditionalRender" => {
            cur(ctx, thread, |c, _| c.conditional = None);
            0
        }
        n if n.starts_with("glWindowPos") => {
            let count = if n.starts_with("glWindowPos3") { 3 } else { 2 };
            let v: Vec<f32> = if n.ends_with('v') {
                super::api::read_values(memory, a.p(0), super::api::suffix_kind(n), count, false)
            } else if n.ends_with('f') || n.ends_with('d') {
                (0..count).map(|i| a.f(i)).collect()
            } else if n.ends_with('s') {
                (0..count).map(|i| a.u(i) as u16 as i16 as f32).collect()
            } else {
                (0..count).map(|i| a.i(i) as f32).collect()
            };
            let z = if count == 3 { v[2] } else { 0.0 };
            cur(ctx, thread, |c, _| c.command(Cmd::WindowPos([v[0], v[1], z])));
            0
        }
        "glSampleCoverage" | "glSampleCoverageARB" => {
            let (value, invert) = (a.f(0), a.u(1) & 0xFF != 0);
            cur(ctx, thread, |c, _| c.sample_coverage = (value.clamp(0.0, 1.0), invert));
            0
        }
        "glProvokingVertex" => {
            // GL_FIRST_VERTEX_CONVENTION or GL_LAST_VERTEX_CONVENTION.
            match a.u(0) {
                GL_FIRST_VERTEX_CONVENTION => cur(ctx, thread, |c, _| c.provoking_first = true),
                GL_LAST_VERTEX_CONVENTION => cur(ctx, thread, |c, _| c.provoking_first = false),
                _ => cur(ctx, thread, |c, _| set_error(c, gl::GL_INVALID_ENUM)),
            }
            0
        }
        "glClampColor" | "glPrimitiveRestartIndex" | "glMinSampleShading"
        | "glDebugMessageCallback" | "glDebugMessageControl" | "glDebugMessageInsert" | "glObjectLabel"
        | "glPushDebugGroup" | "glPopDebugGroup" | "glReleaseShaderCompiler" | "glHintPGI"
        | "glPolygonOffsetClamp" => 0,
        "glTexParameterIiv" | "glTexParameterIuiv" => {
            // The values as they are (an integer texture's border colour
            // unnormalised).
            let (target, pname, at) = (a.u(0), a.u(1), a.p(2));
            let n = if matches!(pname, gl::GL_TEXTURE_BORDER_COLOR | super::swizzle::GL_TEXTURE_SWIZZLE_RGBA) { 4 } else { 1 };
            let mut value = [0.0; 4];
            for (i, slot) in value.iter_mut().enumerate().take(n) {
                let bits = memory.read_u32_at(at + i as u64 * 4).unwrap_or(0);
                *slot = if name == "glTexParameterIiv" { bits as i32 as f32 } else { bits as f32 };
            }
            cur(ctx, thread, |c, _| c.command(Cmd::TexParameterOf(target, pname, value)));
            0
        }
        "glGetTexParameterIiv" | "glGetTexParameterIuiv" => {
            let (target, pname, out) = (a.u(0), a.u(1), a.p(2));
            let values = cur(ctx, thread, |c, _| {
                let values = c.tex_parameter_values(target, pname);
                if values.is_none() {
                    c.error_enum();
                }
                values
            });
            for (i, v) in values.unwrap_or_default().iter().enumerate() {
                let bits = if name == "glGetTexParameterIiv" { v.round() as i32 as u32 } else { v.round().max(0.0) as u32 };
                let _ = memory.write_u32_at(out + i as u64 * 4, bits);
            }
            0
        }
        "glGetDebugMessageLog" | "glGetGraphicsResetStatus" => 0,
        // ── Other state of 2.0-3.3 ──────────────────────────────────
        "glBlendEquationSeparate" => {
            cur(ctx, thread, |c, _| c.command(Cmd::BlendEquation(a.u(0))));
            0
        }
        "glEnablei" | "glDisablei" => {
            cur(ctx, thread, |c, _| c.command(Cmd::Enable(a.u(0), name == "glEnablei")));
            0
        }
        "glIsEnabledi" => u64::from(cur(ctx, thread, |c, _| c.is_enabled(a.u(0)))),
        "glColorMaski" => {
            if a.u(0) == 0 {
                cur(ctx, thread, |c, _| c.command(Cmd::ColorMask([a.u(1) & 0xFF != 0, a.u(2) & 0xFF != 0, a.u(3) & 0xFF != 0, a.u(4) & 0xFF != 0])));
            }
            0
        }
        "glBlendFuncSeparatei" => 0,
        "glStencilFuncSeparate" => {
            cur(ctx, thread, |c, _| c.command(Cmd::StencilFunc(a.u(0), a.u(1), a.i(2), a.u(3))));
            0
        }
        "glStencilOpSeparate" => {
            cur(ctx, thread, |c, _| c.command(Cmd::StencilOp(a.u(0), a.u(1), a.u(2), a.u(3))));
            0
        }
        "glStencilMaskSeparate" => {
            cur(ctx, thread, |c, _| c.command(Cmd::StencilMask(a.u(0), a.u(1))));
            0
        }
        "glPointParameterf" | "glPointParameterfv" | "glPointParameteri" | "glPointParameteriv" => 0,
        "glClearBufferfv" | "glClearBufferiv" | "glClearBufferuiv" | "glClearBufferfi" => {
            let buffer = a.u(0);
            match (name, buffer) {
                ("glClearBufferfv", 0x1800) => {
                    // GL_COLOR: the draw buffer's colour.
                    let v = read_floats(memory, a.p(2), 4);
                    cur(ctx, thread, |c, _| {
                        let saved = c.clear_color;
                        c.command(Cmd::ClearColor([v[0], v[1], v[2], v[3]]));
                        c.command(Cmd::Clear(gl::GL_COLOR_BUFFER_BIT));
                        c.clear_color = saved;
                    });
                }
                ("glClearBufferfv", 0x1801) | ("glClearBufferfi", _) => {
                    // GL_DEPTH, or GL_DEPTH_STENCIL's depth and stencil.
                    let d = if name == "glClearBufferfi" { a.f(2) } else { read_floats(memory, a.p(2), 1)[0] };
                    let stencil = (name == "glClearBufferfi").then(|| a.u(3));
                    cur(ctx, thread, |c, _| {
                        let saved = (c.clear_depth, c.clear_stencil);
                        c.command(Cmd::ClearDepth(d));
                        let mut mask = gl::GL_DEPTH_BUFFER_BIT;
                        if let Some(s) = stencil {
                            c.command(Cmd::ClearStencil(s));
                            mask |= gl::GL_STENCIL_BUFFER_BIT;
                        }
                        c.command(Cmd::Clear(mask));
                        (c.clear_depth, c.clear_stencil) = saved;
                    });
                }
                ("glClearBufferiv", 0x1802) => {
                    // GL_STENCIL.
                    let s = memory.read_u32_at(a.p(2)).unwrap_or(0);
                    cur(ctx, thread, |c, _| {
                        let saved = c.clear_stencil;
                        c.command(Cmd::ClearStencil(s));
                        c.command(Cmd::Clear(gl::GL_STENCIL_BUFFER_BIT));
                        c.clear_stencil = saved;
                    });
                }
                _ => {}
            }
            0
        }
        "glGetStringi" => {
            let (pname, index) = (a.u(0), a.u(1));
            if pname != 0x1F03 {
                return Some(0);
            }
            match EXTENSIONS.get(index as usize) {
                Some(e) => u64::from(string(ctx, memory, e)),
                None => {
                    cur(ctx, thread, |c, _| set_error(c, gl::GL_INVALID_VALUE));
                    0
                }
            }
        }
        "glGetIntegeri_v" | "glGetBooleani_v" => {
            let (pname, index, out) = (a.u(0), a.u(1), a.p(2));
            let v = cur(ctx, thread, |c, _| match pname {
                0x8A28 => c.uniform_buffers.get(index as usize).map_or(0, |b| b.0), // GL_UNIFORM_BUFFER_BINDING
                0x8A29 => c.uniform_buffers.get(index as usize).map_or(0, |b| b.1),
                0x8A2A => c.uniform_buffers.get(index as usize).map_or(0, |b| b.2),
                _ => 0,
            });
            let _ = memory.write_u32_at(out, v);
            0
        }
        "glGetInteger64v" => {
            let (pname, out) = (a.u(0), a.p(1));
            let v: u64 = match pname {
                0x9111 => u64::MAX, // GL_MAX_SERVER_WAIT_TIMEOUT
                0x8A30 => 65536,    // GL_MAX_UNIFORM_BLOCK_SIZE
                _ => cur(ctx, thread, |c, client| super::api::integer64(c, client, pname)),
            };
            let _ = memory.write_u64_at(out, v);
            0
        }
        // Everything is finished when a call returns: syncs and queries
        // are done at once.
        "glFenceSync" => 1,
        "glIsSync" => 1,
        "glDeleteSync" => 0,
        "glClientWaitSync" => 0x911A, // GL_ALREADY_SIGNALED
        "glWaitSync" => 0,
        "glGetSynciv" => {
            let (pname, out, length) = (a.u(1), a.p(4), a.p(3));
            let v = match pname {
                0x9112 => 0x9116, // GL_OBJECT_TYPE: SYNC_FENCE
                0x9113 => 0x9119, // GL_SYNC_STATUS: SIGNALED
                0x9114 => 0x9117, // GL_SYNC_CONDITION
                _ => 0,
            };
            let _ = memory.write_u32_at(out, v);
            if length != 0 {
                let _ = memory.write_u32_at(length, 1);
            }
            0
        }
        "glGenQueries" | "glGenSamplers" => {
            let (n, out) = (a.u(0).min(65536), a.p(1));
            let names: Vec<u32> = cur(ctx, thread, |c, _| {
                let o = &mut c.objects;
                (0..n)
                    .map(|_| {
                        if name == "glGenQueries" {
                            o.next_query += 1;
                            o.queries.insert(o.next_query, Default::default());
                            o.next_query
                        } else {
                            o.next_sampler += 1;
                            o.samplers.insert(o.next_sampler, Default::default());
                            o.next_sampler
                        }
                    })
                    .collect()
            });
            for (i, n) in names.iter().enumerate() {
                let _ = memory.write_u32_at(out + 4 * i as u64, *n);
            }
            0
        }
        "glDeleteQueries" | "glDeleteSamplers" => {
            let names = read_words(memory, a.p(1), a.u(0).min(65536) as usize);
            cur(ctx, thread, |c, _| {
                for n in names {
                    if name == "glDeleteQueries" {
                        c.objects.queries.remove(&n);
                        c.active_queries.retain(|_, q| *q != n);
                    } else {
                        c.objects.samplers.remove(&n);
                        c.unit_samplers.iter_mut().filter(|s| **s == n).for_each(|s| *s = 0);
                    }
                }
            });
            0
        }
        "glIsQuery" => u64::from(cur(ctx, thread, |c, _| c.objects.queries.contains_key(&a.u(0)))),
        "glIsSampler" => u64::from(cur(ctx, thread, |c, _| c.objects.samplers.contains_key(&a.u(0)))),
        "glTexBuffer" => {
            cur(ctx, thread, |c, _| super::texbuffer::tex_buffer(c, a.u(0), a.u(1), a.u(2)));
            0
        }
        "glBindSampler" => {
            cur(ctx, thread, |c, _| match c.unit_samplers.get_mut(a.u(0) as usize) {
                Some(slot) if a.u(1) == 0 || c.objects.samplers.contains_key(&a.u(1)) => *slot = a.u(1),
                _ => set_error(c, gl::GL_INVALID_VALUE),
            });
            0
        }
        "glSamplerParameteri" | "glSamplerParameterf" | "glSamplerParameteriv" | "glSamplerParameterfv" => {
            let (sampler, pname) = (a.u(0), a.u(1));
            let value: [f32; 4] = match name {
                "glSamplerParameterfv" => {
                    let n = if pname == 0x1004 { 4 } else { 1 };
                    let v = read_floats(memory, a.p(2), n);
                    core::array::from_fn(|i| v.get(i).copied().unwrap_or(0.0))
                }
                "glSamplerParameteriv" => {
                    let n = if pname == 0x1004 { 4 } else { 1 };
                    let v = read_words(memory, a.p(2), n);
                    // A border colour's integers are normalized.
                    core::array::from_fn(|i| v.get(i).map_or(0.0, |&x| if n == 4 { x as i32 as f32 / i32::MAX as f32 } else { x as i32 as f32 }))
                }
                _ => [a.f(2), 0.0, 0.0, 0.0],
            };
            cur(ctx, thread, |c, _| match c.objects.samplers.get_mut(&sampler) {
                Some(p) => {
                    if !p.set(pname, value) {
                        set_error(c, gl::GL_INVALID_ENUM);
                    }
                }
                None => set_error(c, gl::GL_INVALID_OPERATION),
            });
            0
        }
        "glGetSamplerParameteriv" | "glGetSamplerParameterfv" => {
            let (sampler, pname, out) = (a.u(0), a.u(1), a.p(2));
            let v = cur(ctx, thread, |c, _| c.objects.samplers.get(&sampler).and_then(|p| p.get(pname)).unwrap_or_default());
            for (i, x) in v.iter().enumerate() {
                let bits = if name.ends_with("fv") { x.to_bits() } else { *x as i32 as u32 };
                let _ = memory.write_u32_at(out + 4 * i as u64, bits);
            }
            0
        }
        "glBeginQuery" => {
            let (target, id) = (a.u(0), a.u(1));
            cur(ctx, thread, |c, _| {
                if c.active_queries.contains_key(&target) {
                    return set_error(c, gl::GL_INVALID_OPERATION);
                }
                let q = c.objects.queries.entry(id).or_default();
                *q = super::objects::Query { target, result: 0, active: true, started: 0 };
                c.active_queries.insert(target, id);
            });
            0
        }
        "glEndQuery" => {
            let target = a.u(0);
            cur(ctx, thread, |c, _| {
                let Some(id) = c.active_queries.remove(&target) else { return set_error(c, gl::GL_INVALID_OPERATION) };
                if let Some(q) = c.objects.queries.get_mut(&id) {
                    q.active = false;
                    // GL_TIME_ELAPSED: a nonzero time (draws take no
                    // clock here).
                    if target == 0x88BF {
                        q.result = 1000;
                    }
                }
            });
            0
        }
        "glQueryCounter" => {
            // GL_TIMESTAMP: increasing.
            cur(ctx, thread, |c, _| {
                c.objects.next_query_time += 1000;
                let t = c.objects.next_query_time;
                c.objects.queries.insert(a.u(0), super::objects::Query { target: 0x8E28, result: t, active: false, started: 0 });
            });
            0
        }
        "glGetQueryiv" => {
            let (target, pname) = (a.u(0), a.u(1));
            let v = cur(ctx, thread, |c, _| match pname {
                0x8865 => c.active_queries.get(&target).copied().unwrap_or(0), // GL_CURRENT_QUERY
                0x8864 => 64,                                                // GL_QUERY_COUNTER_BITS
                _ => 0,
            });
            let _ = memory.write_u32_at(a.p(2), v);
            0
        }
        "glGetQueryObjectiv" | "glGetQueryObjectuiv" | "glGetQueryObjecti64v" | "glGetQueryObjectui64v" => {
            // GL_QUERY_RESULT_AVAILABLE: yes (draws finish at once).
            let (id, pname) = (a.u(0), a.u(1));
            let v = cur(ctx, thread, |c, _| match pname {
                0x8867 => 1,
                _ => c.objects.queries.get(&id).map_or(0, |q| q.result),
            });
            let _ = if name.contains("64") { memory.write_u64_at(a.p(2), v) } else { memory.write_u32_at(a.p(2), v.min(u64::from(u32::MAX)) as u32) };
            0
        }
        "glTexImage3D" => {
            // (target, level, internal, width, height, depth, border, format, type, pixels).
            let (target, level, internal, border) = (a.u(0), a.u(1), a.u(2), a.i(6));
            // Past GL_MAX_3D_TEXTURE_SIZE or GL_MAX_ARRAY_TEXTURE_LAYERS,
            // and the like: an error, nothing uploaded.
            if let Some(error) = super::proxy::tex_image_error(3, target, level as i32, [a.i(3), a.i(4), a.i(5)], border) {
                cur(ctx, thread, |c, _| c.command(Cmd::Error(error)));
            } else {
                let size = [a.u(3), a.u(4), a.u(5)];
                let cmd = super::api::tex_upload(ctx, memory, thread, target, level, internal, size, None, a.u(7), a.u(8), a.p(9));
                let failed = matches!(cmd, Cmd::Error(_));
                let cmd = super::api::with_border(cmd, border as u32);
                cur(ctx, thread, |c, _| {
                    c.command(cmd);
                    if !failed {
                        c.command(Cmd::TexLevelFormat(target, level, internal, border as u32));
                    }
                });
            }
            0
        }
        "glTexSubImage3D" => {
            // (target, level, x, y, z, width, height, depth, format, type, pixels).
            let size = [a.u(5).min(4096), a.u(6).min(4096), a.u(7).min(2048)];
            let offset = Some([a.i(2), a.i(3), a.i(4)]);
            let cmd = super::api::tex_upload(ctx, memory, thread, a.u(0), a.u(1), 0, size, offset, a.u(8), a.u(9), a.p(10));
            cur(ctx, thread, |c, _| c.command(cmd));
            0
        }
        "glCompressedTexImage2D" | "glCompressedTexImage3D" | "glCompressedTexImage1D" | "glCompressedTexSubImage2D" | "glCompressedTexSubImage1D" | "glCompressedTexSubImage3D" => {
            let (target, level) = (a.u(0), a.u(1));
            // (target, level, internal, w, h, border, size, data); 3D:
            // depth after h; 1D: no h; sub: (target, level, x, y, w, h,
            // format, size, data), 1D without y and h, 3D with z and d.
            let (internal, size, offset, bytes, data) = match name {
                "glCompressedTexImage3D" => (a.u(2), [a.u(3), a.u(4), a.u(5)], None, a.u(7), a.p(8)),
                "glCompressedTexImage1D" => (a.u(2), [a.u(3), 1, 1], None, a.u(5), a.p(6)),
                "glCompressedTexSubImage2D" => (a.u(6), [a.u(4), a.u(5), 1], Some([a.i(2), a.i(3), 0]), a.u(7), a.p(8)),
                "glCompressedTexSubImage1D" => (a.u(4), [a.u(3), 1, 1], Some([a.i(2), 0, 0]), a.u(5), a.p(6)),
                "glCompressedTexSubImage3D" => (a.u(8), [a.u(5), a.u(6), a.u(7)], Some([a.i(2), a.i(3), a.i(4)]), a.u(9), a.p(10)),
                _ => (a.u(2), [a.u(3), a.u(4), 1], None, a.u(6), a.p(7)),
            };
            // The advertised limits, and no more texels than are decoded
            // (each side was 8192: 8 TiB of texels in 3D, #351).
            let dims = match name {
                "glCompressedTexImage3D" => 3,
                "glCompressedTexImage1D" => 1,
                _ => 2,
            };
            let border = if name == "glCompressedTexImage3D" { a.i(6) } else if name == "glCompressedTexImage1D" { a.i(4) } else { a.i(5) };
            let error = if offset.is_some() { None } else { super::proxy::tex_image_error(dims, target, level as i32, size.map(|v| v as i32), border) };
            let error = error.or_else(|| {
                let texels = size.iter().fold(1usize, |n, &v| n.saturating_mul(v.max(1) as usize));
                (texels > crate::win32::d3d11::bc::DECODED_TEXELS_LARGEST).then_some(gl::GL_OUT_OF_MEMORY)
            });
            if let Some(error) = error {
                cur(ctx, thread, |c, _| set_error(c, error));
                return Some(0);
            }
            let size = size.map(|v| v.min(8192));
            // The format, the size of the data and where a sub-image goes
            // (#344), before anything is read.
            if let Some(error) = cur(ctx, thread, |c, _| c.compressed_error(target, level, internal, size, offset, bytes)) {
                cur(ctx, thread, |c, _| set_error(c, error));
                return Some(0);
            }
            // From a pixel unpack buffer when one is bound: `data` an
            // offset, `imageSize` bytes of it (no alignment rule).
            let raw = match super::api::unpack_raw(ctx, memory, thread, data, bytes.min(64 << 20) as usize, None) {
                Ok(raw) => raw.unwrap_or_default(),
                Err(error) => {
                    cur(ctx, thread, |c, _| set_error(c, error));
                    return Some(0);
                }
            };
            cur(ctx, thread, |c, _| {
                let Some(texels) = super::compress::decode(internal, &raw, size) else {
                    return set_error(c, gl::GL_INVALID_ENUM);
                };
                let up = super::textures::TexUpload { target, level, internal, size, offset, texels, floats: None, border: 0, stencil: None };
                // The blocks as given, for glGetCompressedTexImage (#328).
                let before = offset.map(|o| c.blocks_before(target, level, o, size)).unwrap_or_default();
                c.command(Cmd::TexUpload(Box::new(up)));
                c.keep_compressed(target, level, internal, size, offset, &raw, before);
            });
            0
        }
        "glGetCompressedTexImage" | "glGetCompressedTexImageARB" => {
            super::api::get_compressed_tex_image(ctx, memory, thread, a.u(0), a.i(1), a.p(2));
            0
        }
        "glTexImage2DMultisample" | "glTexStorage2DMultisample" | "glTexImage3DMultisample" | "glTexStorage3DMultisample" => {
            // (target, samples, internal, width, height[, depth], fixed).
            let three = name.contains("3D");
            let (target, samples, internal) = (a.u(0), a.u(1), a.u(2));
            let size = [a.u(3), a.u(4), if three { a.u(5) } else { 1 }];
            let fixed = a.u(if three { 6 } else { 5 }) & 0xFF != 0;
            let want = if three { super::textures::GL_TEXTURE_2D_MULTISAMPLE_ARRAY } else { super::textures::GL_TEXTURE_2D_MULTISAMPLE };
            cur(ctx, thread, |c, _| {
                if target != want {
                    return set_error(c, gl::GL_INVALID_ENUM);
                }
                let bound = c.bound_to(target);
                if bound == 0 {
                    return set_error(c, gl::GL_INVALID_OPERATION);
                }
                let texture = c.textures.entry(bound).or_default();
                if texture.target == 0 {
                    texture.target = target;
                }
                if let Err(e) = super::textures::multisample_upload(texture, target, samples, internal, size, fixed) {
                    set_error(c, e);
                }
            });
            0
        }
        "glCopyTexSubImage3D" => {
            // (target, level, xoffset, yoffset, zoffset, x, y, width, height).
            let (target, level) = (a.u(0), a.u(1));
            let offset = [a.i(2), a.i(3), a.i(4)];
            let (x, y, w, h) = (a.i(5), a.i(6), a.u(7).min(super::proxy::MAX_TEXTURE_SIZE), a.u(8).min(super::proxy::MAX_TEXTURE_SIZE));
            cur(ctx, thread, |c, _| {
                if !matches!(target, super::textures::GL_TEXTURE_3D | super::textures::GL_TEXTURE_2D_ARRAY) {
                    return set_error(c, gl::GL_INVALID_ENUM);
                }
                c.copy_to_target(target, level, None, Some(offset), x, y, w, h, 0);
            });
            0
        }
        "glSampleMaski" => {
            let (index, mask) = (a.u(0), a.u(1));
            cur(ctx, thread, |c, _| {
                if index == 0 {
                    c.sample_mask = mask;
                } else {
                    set_error(c, gl::GL_INVALID_VALUE);
                }
            });
            0
        }
        "glGetMultisamplefv" => {
            // GL_SAMPLE_POSITION of the draw framebuffer's samples: the
            // rasterizer's pattern, y up.
            let (pname, index, out) = (a.u(0), a.u(1), a.p(2));
            let position = cur(ctx, thread, |c, _| {
                let count = c.sample_buffers.as_ref().map_or(1, |s| s.count);
                let positions = crate::win32::raster::sample_positions(count);
                if pname != 0x8E50 {
                    set_error(c, gl::GL_INVALID_ENUM);
                    None
                } else if index as usize >= positions.len() {
                    set_error(c, gl::GL_INVALID_VALUE);
                    None
                } else {
                    let (x, y) = positions[index as usize];
                    Some((x, 1.0 - y))
                }
            });
            if let Some((x, y)) = position {
                let _ = memory.write_u32_at(out, x.to_bits());
                let _ = memory.write_u32_at(out + 4, y.to_bits());
            }
            0
        }
        "glGetUniformIndices" | "glGetActiveUniformsiv" | "glGetActiveUniformName" => 0,
        _ => {
            if super::api::trace() {
                eprintln!("[gl] {name}: no effect");
            }
            let _ = ptr_size;
            0
        }
    })
}

/// glSecondaryColor3{b,s,i,ub,us,ui,f,d}[v]: OpenGL 1.4 Table 2.6
/// normalized integer conversions for integer forms, unclamped floats.
fn secondary_color(memory: &mut dyn GuestMemory, name: &str, a: &Args) -> [f32; 3] {
    let rest = &name["glSecondaryColor3".len()..];
    let (kind, pointer) = match rest.strip_suffix('v') {
        Some(k) => (k, true),
        None => (rest, false),
    };
    let norm = |raw: u32| -> f32 {
        (match kind {
            "b" => (2.0 * f64::from(raw as u8 as i8) + 1.0) / 255.0,
            "s" => (2.0 * f64::from(raw as u16 as i16) + 1.0) / 65535.0,
            "i" => (2.0 * f64::from(raw as i32) + 1.0) / 4_294_967_295.0,
            "ub" => f64::from(raw & 0xFF) / 255.0,
            "us" => f64::from(raw & 0xFFFF) / 65535.0,
            _ => f64::from(raw) / 4_294_967_295.0,
        }) as f32
    };
    if !pointer {
        if matches!(kind, "f" | "d") {
            return [a.f(0), a.f(1), a.f(2)];
        }
        return core::array::from_fn(|i| norm(a.u(i)));
    }
    match kind {
        "f" => {
            let v = read_floats(memory, a.p(0), 3);
            [v[0], v[1], v[2]]
        }
        "d" => {
            let bytes = memory.read_bytes_at(a.p(0), 24).unwrap_or_default();
            core::array::from_fn(|i| bytes.get(i * 8..i * 8 + 8).map_or(0.0, |b| f64::from_le_bytes(b.try_into().unwrap_or([0; 8])) as f32))
        }
        "b" | "ub" => {
            let bytes = memory.read_bytes_at(a.p(0), 3).unwrap_or_default();
            core::array::from_fn(|i| norm(u32::from(bytes.get(i).copied().unwrap_or(0))))
        }
        "s" | "us" => {
            let bytes = memory.read_bytes_at(a.p(0), 6).unwrap_or_default();
            core::array::from_fn(|i| {
                let raw = bytes.get(i * 2..i * 2 + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
                norm(u32::from(raw))
            })
        }
        _ => {
            let words = read_words(memory, a.p(0), 3);
            core::array::from_fn(|i| norm(words[i]))
        }
    }
}

/// glVertexAttrib{1,2,3,4}{f,s,d,Nub...}[v] and glVertexAttribI4*.
fn vertex_attrib(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, name: &str, a: &Args) {
    let rest = &name[14..];
    let integer = rest.starts_with('I');
    let rest = rest.trim_start_matches('I');
    let count = rest.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(4) as usize;
    let rest = &rest[1..];
    let normalized = rest.starts_with('N');
    let kind = rest.trim_start_matches('N').trim_end_matches('v');
    let pointer = rest.ends_with('v');
    let index = a.u(0);
    let (gl_kind, size) = match kind {
        "f" => (0x1406, 4),
        "d" => (0x140A, 8),
        "s" => (0x1402, 2),
        "us" => (0x1403, 2),
        "b" => (0x1400, 1),
        "ub" => (0x1401, 1),
        "i" => (0x1404, 4),
        _ => (0x1405, 4),
    };
    let value: [u32; 4] = if pointer {
        let bytes = memory.read_bytes_at(a.p(1), count * size).unwrap_or_default();
        let at = Attrib { size: count as u32, kind: gl_kind, normalized, integer, ..Attrib::default() };
        decode_attrib(&bytes, 0, &at)
    } else {
        let one = if integer { 1 } else { 1.0f32.to_bits() };
        let mut v = [0, 0, 0, one];
        for (i, slot) in v.iter_mut().enumerate().take(count) {
            *slot = if integer {
                a.u(i + 1)
            } else if matches!(kind, "f" | "d") {
                a.f(i + 1).to_bits()
            } else if normalized {
                let x = a.u(i + 1);
                let f = match kind {
                    "ub" => (x & 0xFF) as f32 / 255.0,
                    "b" => (x as u8 as i8) as f32 / 127.0,
                    "us" => (x & 0xFFFF) as f32 / 65535.0,
                    "s" => (x as u16 as i16) as f32 / 32767.0,
                    _ => x as i32 as f32,
                };
                f.to_bits()
            } else {
                let x = a.u(i + 1);
                (match kind {
                    "s" => (x as u16 as i16) as f32,
                    _ => x as i32 as f32,
                })
                .to_bits()
            };
        }
        v
    };
    cur(ctx, thread, |c, _| {
        if index as usize >= MAX_ATTRIBS {
            return set_error(c, gl::GL_INVALID_VALUE);
        }
        c.command(Cmd::VertexAttrib(index, value));
    });
}

/// The vertices a draw names.
#[derive(Clone, Copy, Debug)]
pub enum Indices {
    /// First, count.
    Range(u32, u32),
    /// Count, index type, offset into the element buffer (or address).
    Elements(u32, u32, u64),
}

/// Where an array's elements are: its bytes from the element at
/// `first`.
struct Source {
    attrib: Attrib,
    first: u32,
    bytes: Vec<u8>,
}

impl Source {
    fn element(&self, index: u32) -> [u32; 4] {
        let step = self.attrib.step() as usize;
        let at = (index.wrapping_sub(self.first)) as usize * step;
        decode_attrib(&self.bytes, at, &self.attrib)
    }
}

/// Bytes of an array for elements `lo..=hi`: from its buffer, or read
/// from the program's memory (into `pending` to read after the context).
fn array_bytes(c: &Context, at: &Attrib, lo: u32, hi: u32) -> Option<Vec<u8>> {
    let step = at.step() as usize;
    let start = at.pointer as usize + lo as usize * step;
    let length = (hi - lo) as usize * step + at.element_size() as usize;
    if at.buffer != 0 {
        let data = &c.objects.buffers.get(&at.buffer)?.data;
        let end = (start + length).min(data.len());
        return Some(data.get(start.min(end)..end).map(<[u8]>::to_vec).unwrap_or_default());
    }
    None
}

/// Draw arrays or elements (glDrawArrays, glDrawElements and their
/// instanced and base-vertex forms) from vertex arrays in buffers or in
/// the program's memory: through the current program, or, without one,
/// as the fixed function's command (which display lists record).
pub fn draw(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, mode: u32, indices: Indices, instances: u32, base: i32) -> Cmd {
    // Made again after the thread came off the CPU while its draw was
    // shaded (`slow::start_off_cpu`): that draw, done or not yet.
    match crate::win32::slow::resume_off_cpu::<gl::Pass>(ctx, memory, thread) {
        crate::win32::slow::Resumed::Done(pass) => {
            if with_current(ctx, thread, |c, _| pass.finish(c)).is_none() {
                // Its context is gone.
            }
            return Cmd::Nop;
        }
        crate::win32::slow::Resumed::Away => return Cmd::Nop,
        crate::win32::slow::Resumed::Nothing => {}
    }
    // The indices.
    let list: Vec<u32> = match indices {
        Indices::Range(first, count) => (first..first.saturating_add(count.min(1 << 22))).collect(),
        Indices::Elements(count, kind, offset) => {
            let count = count.min(1 << 22);
            let size = type_size(kind) as usize;
            let from_buffer = cur(ctx, thread, |c, _| {
                let e = vao(c).element_buffer;
                (e != 0).then(|| {
                    c.objects
                        .buffers
                        .get(&e)
                        .and_then(|b| b.data.get(offset as usize..(offset as usize + count as usize * size).min(b.data.len())).map(<[u8]>::to_vec))
                        .unwrap_or_default()
                })
            });
            let bytes = match from_buffer {
                Some(b) => b,
                None => memory.read_bytes_at(offset, count as usize * size).unwrap_or_default(),
            };
            (0..count as usize)
                .map(|i| match size {
                    1 => u32::from(bytes.get(i).copied().unwrap_or(0)),
                    2 => u32::from(u16::from_le_bytes([bytes.get(2 * i).copied().unwrap_or(0), bytes.get(2 * i + 1).copied().unwrap_or(0)])),
                    _ => bytes.get(4 * i..4 * i + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                })
                .map(|i| i.wrapping_add(base as u32))
                .collect()
        }
    };
    if list.is_empty() {
        return Cmd::Nop;
    }
    let lo = *list.iter().min().unwrap_or(&0);
    let hi = *list.iter().max().unwrap_or(&0);
    let instances = instances.max(1).min(1 << 16);
    // The arrays: generic attributes (with a program) and the fixed
    // function's (vertex, colour, texture coordinates, normal).
    struct Plan {
        program: bool,
        /// Its vertex shader reads gl_VertexID.
        numbered: bool,
        generic: Vec<(usize, Attrib, Option<Vec<u8>>)>,
        fixed: [(Attrib, Option<Vec<u8>>); 7],
        current: GlVertex,
        current_generic: [[u32; 4]; MAX_ATTRIBS],
    }
    let plan = with_current(ctx, thread, |c, client| {
        let program = c.program_active();
        let mut generic = Vec::new();
        if program {
            for (i, at) in vao(c).attribs.iter().enumerate().filter(|(_, at)| at.enabled) {
                let (l, h) = if at.divisor > 0 { (0, (instances - 1) / at.divisor) } else { (lo, hi) };
                generic.push((i, *at, array_bytes(c, at, l, h)));
            }
        }
        let fixed_attrib = |arr: &super::api::Array, normalized: bool| Attrib {
            enabled: arr.enabled,
            size: if arr.size == 0 { 4 } else { arr.size },
            kind: if arr.kind == 0 { 0x1406 } else { arr.kind },
            normalized,
            integer: false,
            stride: arr.stride,
            pointer: arr.pointer,
            buffer: arr.buffer,
            divisor: 0,
        };
        let float = |k: u32| matches!(k, 0x1406 | 0x140A | 0x140B);
        let attribs = [
            fixed_attrib(&client.vertex, false),
            fixed_attrib(&client.color, !float(client.color.kind)),
            fixed_attrib(&client.texcoord, false),
            Attrib { size: 3, ..fixed_attrib(&client.normal, !float(client.normal.kind)) },
            // glEdgeFlagPointer: GLbooleans.
            Attrib { size: 1, kind: 0x1401, ..fixed_attrib(&client.edge, false) },
            Attrib {
                size: if client.secondary_color.size == 0x80E1 { 0x80E1 } else { 3 },
                ..fixed_attrib(&client.secondary_color, !float(client.secondary_color.kind))
            },
            Attrib { size: 1, ..fixed_attrib(&client.fog, false) },
        ];
        let fixed = attribs.map(|at| {
            let bytes = if at.enabled { array_bytes(c, &at, lo, hi) } else { None };
            (at, bytes)
        });
        let linked = c.objects.programs.get(&c.program).and_then(|p| p.linked.as_ref());
        let numbered = linked.and_then(|l| l.vertex.as_ref()).is_some_and(|vs| vs.inputs.iter().any(|input| input.name == "gl_VertexID"));
        Plan { program, numbered, generic, fixed, current: c.current, current_generic: c.generic }
    });
    let Some(plan) = plan else { return Cmd::Nop };
    // Arrays in the program's memory are read now.
    let read = |memory: &mut dyn GuestMemory, at: &Attrib, bytes: Option<Vec<u8>>, l: u32, h: u32| -> Source {
        let bytes = bytes.unwrap_or_else(|| {
            let step = at.step() as usize;
            let length = (h - l) as usize * step + at.element_size() as usize;
            memory.read_bytes_at(at.pointer.wrapping_add(u64::from(l * at.step())), length.min(64 << 20)).unwrap_or_default()
        });
        Source { attrib: *at, first: l, bytes }
    };
    let generic: Vec<(usize, Source, u32)> = plan
        .generic
        .into_iter()
        .map(|(i, at, bytes)| {
            let (l, h) = if at.divisor > 0 { (0, (instances - 1) / at.divisor) } else { (lo, hi) };
            (i, read(memory, &at, bytes, l, h), at.divisor)
        })
        .collect();
    let fixed: Vec<Option<Source>> = plan
        .fixed
        .into_iter()
        .map(|(at, bytes)| at.enabled.then(|| read(memory, &at, bytes, lo, hi)))
        .collect();
    let fixed_vertex = |index: u32| -> GlVertex {
        let mut v = plan.current;
        let f = |s: &Source| s.element(index).map(f32::from_bits);
        if let Some(s) = &fixed[0] {
            v.position = f(s);
        }
        if let Some(s) = &fixed[1] {
            v.color = f(s);
        }
        if let Some(s) = &fixed[2] {
            v.texcoord = f(s);
        }
        if let Some(s) = &fixed[3] {
            let n = f(s);
            v.normal = [n[0], n[1], n[2]];
        }
        if let Some(s) = &fixed[4] {
            v.edge = f(s)[0] != 0.0;
        }
        if let Some(s) = &fixed[5] {
            let c = f(s);
            v.secondary = [c[0], c[1], c[2]];
        }
        if let Some(s) = &fixed[6] {
            v.fog = f(s)[0];
        }
        v
    };
    if !plan.program {
        // The fixed function draws only with the vertex array on.
        if fixed[0].is_none() {
            return Cmd::Nop;
        }
        let vertices: Vec<GlVertex> = list.iter().map(|&i| fixed_vertex(i)).collect();
        if instances == 1 {
            return Cmd::Draw(mode, vertices);
        }
        for _ in 1..instances {
            cur(ctx, thread, |c, _| c.command(Cmd::Draw(mode, vertices.clone())));
        }
        return Cmd::Draw(mode, vertices);
    }
    let shaded = |index: u32, instance: u32| {
        let mut g = plan.current_generic;
        for (i, s, divisor) in &generic {
            let e = if *divisor > 0 { instance / divisor } else { index };
            g[*i] = s.element(e);
        }
        // Generic attribute 0 stands for gl_Vertex without a
        // vertex array (compatibility profiles alias them).
        let mut vertex = fixed_vertex(index);
        if fixed[0].is_none() && generic.iter().any(|(i, _, _)| *i == 0) {
            vertex.position = g[0].map(f32::from_bits);
        }
        ShadedVertex { fixed: vertex, generic: g, id: index, instance }
    };
    // Instances of a list of whole primitives are one longer list, drawn
    // in passes of many instances each (#2962: PrusaSlicer's G-code
    // preview draws a segment an instance, thousands a frame, and a pass
    // each took most of the frame's time).
    let together = instances_together(mode, list.len());
    // The list's vertices that are the same one are shaded once (#2979):
    // an element named again, and in a draw of many instances, vertices
    // whose arrays hold the same (unless the shader tells them apart by
    // gl_VertexID).
    let order = if instances > 1 && !plan.numbered {
        let arrays = || generic.iter().filter(|(_, _, divisor)| *divisor == 0).map(|(_, s, _)| s).chain(fixed.iter().flatten());
        Order::by(list.iter().map(|&index| arrays().map(|s| s.element(index)).collect::<Vec<_>>()))
    } else if let Indices::Elements(..) = indices {
        Order::by_index(&list, lo, hi)
    } else {
        None
    };
    let distinct: Vec<u32> = match &order {
        Some(order) => order.distinct.iter().map(|&at| list[at]).collect(),
        None => list,
    };
    let mut instance = 0;
    while instance < instances {
        let upto = instance.saturating_add(together).min(instances);
        let vertices: Vec<ShadedVertex> = (instance..upto).flat_map(|instance| distinct.iter().map(move |&index| (index, instance))).map(|(index, instance)| shaded(index, instance)).collect();
        let named = order.as_ref().map_or(Vec::new(), |order| order.repeated(upto - instance));
        instance = upto;
        // The fragments are shaded without the process's lock (#161): a
        // frame of a 1080p video took seconds, and the desktop, which looks
        // at every program's windows, and the program's other threads
        // waited for the lock all that time.
        let Some(mut pass) = with_current(ctx, thread, |c, _| c.begin_ordered(mode, &vertices, named)).flatten() else { continue };
        // Headless, a big one is shaded with the thread off the CPU, so
        // the process's other threads run meanwhile (#168); the call is
        // made again, and takes it back above.
        if instances == 1 {
            let pixels = pass.pixels();
            match crate::win32::slow::start_off_cpu(ctx, memory, pixels, pass, gl::Pass::run) {
                Some(back) => pass = back,
                None => return Cmd::Nop,
            }
        }
        crate::win32::slow::rendering(ctx, || pass.run());
        if with_current(ctx, thread, |c, _| pass.finish(c)).is_none() {
            // Its context is gone.
        }
    }
    Cmd::Nop
}

/// How many instances of a draw of `count` vertices as `mode` go into one
/// pass: many when the instances' vertices one after another are the same
/// primitives (a list of whole points, lines or triangles), up to about
/// 2^16 vertices a pass; else one (a strip, a fan or a loop joins its
/// vertices, and would join two instances).
pub(super) fn instances_together(mode: u32, count: usize) -> u32 {
    let per = match mode {
        gl::GL_POINTS => 1,
        gl::GL_LINES => 2,
        gl::GL_TRIANGLES => 3,
        _ => return 1,
    };
    if count == 0 || count % per != 0 {
        return 1;
    }
    ((1usize << 16) / count).max(1) as u32
}

/// glGetIntegerv and friends for state past 1.1; None when not one.
pub fn get_values(c: &Context, pname: u32) -> Option<Vec<f64>> {
    let one = |v: u32| Some(vec![f64::from(v)]);
    match pname {
        0x821B | 0x821C => one(3),                 // GL_MAJOR_VERSION, GL_MINOR_VERSION (`api::VERSION`)
        0x821D => one(EXTENSIONS.len() as u32),   // GL_NUM_EXTENSIONS
        0x821E => one(if c.core { 0 } else { 0 }), // GL_CONTEXT_FLAGS
        0x9126 => one(if c.core { 1 } else { 2 }), // GL_CONTEXT_PROFILE_MASK
        0x8894 => one(c.array_buffer),             // GL_ARRAY_BUFFER_BINDING
        0x8895 => one(vao(c).element_buffer),      // GL_ELEMENT_ARRAY_BUFFER_BINDING
        0x85B5 => one(c.vertex_array),             // GL_VERTEX_ARRAY_BINDING
        0x8B8D => one(c.program),                  // GL_CURRENT_PROGRAM
        0x8CA6 => one(c.draw_framebuffer),         // GL_DRAW_FRAMEBUFFER_BINDING
        0x8CAA => one(c.read_framebuffer),         // GL_READ_FRAMEBUFFER_BINDING
        0x8CA7 => one(c.renderbuffer),             // GL_RENDERBUFFER_BINDING
        0x84E0 => one(0x84C0 + c.active_texture),  // GL_ACTIVE_TEXTURE
        0x8A28 => one(c.other_buffers.get(&GL_UNIFORM_BUFFER).copied().unwrap_or(0)),
        0x88ED => one(c.other_buffers.get(&0x88EB).copied().unwrap_or(0)), // GL_PIXEL_PACK_BUFFER_BINDING
        0x88EF => one(c.other_buffers.get(&0x88EC).copied().unwrap_or(0)), // GL_PIXEL_UNPACK_BUFFER_BINDING
        0x8869 => one(MAX_ATTRIBS as u32),         // GL_MAX_VERTEX_ATTRIBS
        0x8872 | 0x8B4D | 0x8B4C => one(16),       // texture image units
        0x84E2 => one(super::fixed::UNITS as u32),  // GL_MAX_TEXTURE_UNITS (the fixed function's)
        0x8DFB | 0x8B4A | 0x8B49 => one(4096),     // uniform components
        0x8DFD | 0x8DFC => one(1024),               // uniform vectors
        0x8B4B => one(64),                          // GL_MAX_VARYING_FLOATS
        0x8DDD => one(16),                          // GL_MAX_VARYING_VECTORS
        0x88FC => one(1),                          // GL_MAX_DUAL_SOURCE_DRAW_BUFFERS
        0x8824 | 0x8CDF => one(8),                  // MAX_DRAW_BUFFERS, MAX_COLOR_ATTACHMENTS
        0x84E8 => one(super::proxy::MAX_RENDERBUFFER_SIZE), // GL_MAX_RENDERBUFFER_SIZE
        0x8A2F | 0x8A2B | 0x8A2D | 0x8A2E => one(16), // uniform buffer bindings and blocks
        0x8A30 => one(65536),                       // GL_MAX_UNIFORM_BLOCK_SIZE
        0x8A34 => one(16),                          // GL_UNIFORM_BUFFER_OFFSET_ALIGNMENT
        // GL_MAX_SAMPLES, GL_MAX_COLOR_TEXTURE_SAMPLES,
        // GL_MAX_DEPTH_TEXTURE_SAMPLES, GL_MAX_INTEGER_SAMPLES.
        0x8D57 | 0x910E | 0x910F | 0x9110 => one(super::textures::MAX_SAMPLES),
        0x9104 => one(c.bound_to(super::textures::GL_TEXTURE_2D_MULTISAMPLE)), // GL_TEXTURE_BINDING_2D_MULTISAMPLE
        0x9105 => one(c.bound_to(super::textures::GL_TEXTURE_2D_MULTISAMPLE_ARRAY)),
        0x8E59 => one(1),                           // GL_MAX_SAMPLE_MASK_WORDS
        0x80A9 => one(c.sample_buffers.as_ref().map_or(0, |s| s.count)), // GL_SAMPLES
        0x80A8 => one(u32::from(c.sample_buffers.is_some())), // GL_SAMPLE_BUFFERS
        0x80AA => Some(vec![f64::from(c.sample_coverage.0)]), // GL_SAMPLE_COVERAGE_VALUE
        0x80AB => one(u32::from(c.sample_coverage.1)), // GL_SAMPLE_COVERAGE_INVERT
        0x8E52 => one(c.sample_mask),               // GL_SAMPLE_MASK_VALUE
        0x8E4F => one(if c.provoking_first { GL_FIRST_VERTEX_CONVENTION } else { GL_LAST_VERTEX_CONVENTION }), // GL_PROVOKING_VERTEX
        0x8E4C => one(1),                           // GL_QUADS_FOLLOW_PROVOKING_VERTEX_CONVENTION
        0x809D => one(u32::from(c.multisample_enabled())), // GL_MULTISAMPLE
        0x80E8 => one(1 << 20),                     // GL_MAX_ELEMENTS_VERTICES
        0x80E9 => one(1 << 20),                     // GL_MAX_ELEMENTS_INDICES
        0x8073 => one(super::proxy::MAX_3D_TEXTURE_SIZE), // GL_MAX_3D_TEXTURE_SIZE
        0x851C => one(super::proxy::MAX_CUBE_MAP_TEXTURE_SIZE), // GL_MAX_CUBE_MAP_TEXTURE_SIZE
        0x84F8 => one(super::proxy::MAX_TEXTURE_SIZE), // GL_MAX_RECTANGLE_TEXTURE_SIZE
        0x88FF => one(super::proxy::MAX_ARRAY_TEXTURE_LAYERS), // GL_MAX_ARRAY_TEXTURE_LAYERS
        0x8B8B => one(0x1101),                      // GL_FRAGMENT_SHADER_DERIVATIVE_HINT
        super::texbuffer::GL_MAX_TEXTURE_BUFFER_SIZE => one(super::texbuffer::MAX_ELEMENTS),
        super::texbuffer::GL_TEXTURE_BINDING_BUFFER => one(c.bound_to(super::texbuffer::GL_TEXTURE_BUFFER)),
        super::texbuffer::GL_TEXTURE_BUFFER_DATA_STORE_BINDING => {
            one(c.objects.texture_buffers.get(&c.bound_to(super::texbuffer::GL_TEXTURE_BUFFER)).map_or(0, |a| a.buffer))
        }
        0x8DF8 => one(0),                           // GL_SHADER_BINARY_FORMATS
        0x0D3B => one(super::attrib::MAX_ATTRIB_DEPTH as u32), // GL_MAX_CLIENT_ATTRIB_STACK_DEPTH
        0x8B8C => None,
        0x0B21 => Some(vec![f64::from(c.line_width)]),
        0x8038 => Some(vec![f64::from(c.polygon_offset.0)]), // GL_POLYGON_OFFSET_FACTOR
        0x2A00 => Some(vec![f64::from(c.polygon_offset.1)]), // GL_POLYGON_OFFSET_UNITS
        0x0B22 | 0x846E => Some(vec![1.0, 64.0]),   // line width ranges
        0x0B12 => Some(vec![1.0, 64.0]),            // GL_POINT_SIZE_RANGE
        _ => None,
    }
}

/// The framebuffer is complete, for the record.
pub const COMPLETE: u32 = GL_FRAMEBUFFER_COMPLETE;

#[allow(dead_code)]
fn base_of(b: Base) -> Base {
    b
}
