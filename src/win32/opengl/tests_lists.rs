//! Commands that run at once and are never compiled into a display list
//! (OpenGL 2.1 section 5.4, #254).

use super::context::*;
use crate::win32::GuestMemory;

const OUT: u32 = 0x0060_1000;
const GL_COMPILE: u64 = 0x1300;
const GL_COMPILE_AND_EXECUTE: u64 = 0x1301;
const GL_TEXTURE_2D: u64 = 0x0DE1;
const GL_TEXTURE_BINDING_2D: u32 = 0x8069;
const GL_TEXTURE_MIN_FILTER: u64 = 0x2801;
const GL_LINEAR: u64 = 0x2601;

struct Gl {
    ctx: crate::win32::ApiContext,
    memory: crate::win32::nt6::testing::Sparse,
}

impl Gl {
    fn new() -> Gl {
        let (ctx, memory) = crate::win32::nt6::testing::x64();
        let thread = memory.current_thread();
        super::api::make_current(&ctx, thread, Context::new(8, 8));
        Gl { ctx, memory }
    }

    /// The call's result; `None` if opengl32 doesn't know the function.
    fn try_call(&mut self, name: &str, args: &[u64]) -> Option<u64> {
        super::api::call(&self.ctx, &mut self.memory, name, args, false).map(|o| u64::from(o.value))
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        self.try_call(name, args).unwrap_or(0)
    }

    fn with<R>(&self, f: impl FnOnce(&Context) -> R) -> R {
        let thread = self.memory.current_thread();
        super::api::with_current(&self.ctx, thread, |c, _| f(c)).unwrap()
    }

    /// How many commands the list being compiled holds so far.
    fn recorded(&self) -> usize {
        self.with(|c| c.recording.as_ref().map_or(0, |(_, cmds, _)| cmds.len()))
    }

    fn list_len(&self, list: u32) -> Option<usize> {
        self.with(|c| c.lists.get(&list).map(Vec::len))
    }

    fn texture_2d(&mut self) -> u32 {
        self.call("glGetIntegerv", &[u64::from(GL_TEXTURE_BINDING_2D), u64::from(OUT)]);
        self.memory.read_u32(OUT).unwrap()
    }

    fn min_filter(&self, name: u32) -> Option<u32> {
        self.with(|c| c.textures.get(&name).map(|t| t.min_filter))
    }

    fn is_texture(&mut self, name: u64) -> bool {
        self.call("glIsTexture", &[name]) & 0xFF != 0
    }

    fn delete_texture(&mut self, name: u32) {
        self.memory.write_u32(OUT, name).unwrap();
        self.call("glDeleteTextures", &[1, u64::from(OUT)]);
    }
}

fn f(v: f32) -> u64 {
    u64::from(v.to_bits())
}

#[test]
fn gl_delete_textures_in_a_list_deletes_at_once_and_is_not_compiled() {
    let mut gl = Gl::new();
    gl.call("glBindTexture", &[GL_TEXTURE_2D, 3]);
    gl.call("glNewList", &[1, GL_COMPILE]);
    gl.delete_texture(3);
    assert_eq!(gl.recorded(), 0);
    gl.call("glEndList", &[]);
    assert_eq!(gl.call("glGetError", &[]), 0);
    // Deleted while compiling: gone and unbound.
    assert!(!gl.is_texture(3));
    assert_eq!(gl.texture_2d(), 0);
    // A texture made later under the same name outlives a call of the
    // list.
    gl.call("glBindTexture", &[GL_TEXTURE_2D, 3]);
    gl.call("glTexParameteri", &[GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR]);
    gl.call("glCallList", &[1]);
    assert!(gl.is_texture(3));
    assert_eq!(gl.texture_2d(), 3);
    assert_eq!(gl.min_filter(3), Some(GL_LINEAR as u32));
}

#[test]
fn compile_and_execute_deletes_once_and_records_nothing() {
    let mut gl = Gl::new();
    gl.call("glBindTexture", &[GL_TEXTURE_2D, 3]);
    gl.call("glNewList", &[1, GL_COMPILE_AND_EXECUTE]);
    gl.delete_texture(3);
    gl.call("glEndList", &[]);
    assert!(!gl.is_texture(3));
    assert_eq!(gl.list_len(1), Some(0));
}

#[test]
fn deleting_texture_zero_is_ignored() {
    let mut gl = Gl::new();
    gl.call("glTexParameteri", &[GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR]);
    gl.delete_texture(0);
    assert_eq!(gl.min_filter(0), Some(GL_LINEAR as u32));
    assert_eq!(gl.call("glGetError", &[]), 0);
}

/// Every command section 5.4 says is executed immediately (those
/// opengl32 has): none of them is recorded into the list being compiled.
#[test]
fn the_commands_that_are_not_compiled_leave_the_list_empty() {
    let mut gl = Gl::new();
    let out = u64::from(OUT);
    let buf = u64::from(OUT + 0x100);
    let not_compiled: &[(&str, &[u64])] = &[
        // Display lists.
        ("glGenLists", &[1]),
        ("glDeleteLists", &[5, 1]),
        ("glIsList", &[1]),
        // Textures.
        ("glGenTextures", &[1, out]),
        ("glDeleteTextures", &[1, out]),
        ("glIsTexture", &[1]),
        ("glAreTexturesResident", &[1, out, buf]),
        // Proxy textures (#273): GL_PROXY_TEXTURE_1D/2D/3D.
        ("glTexImage1D", &[0x8063, 0, 0x8058, 4, 0, 0x1908, 0x1401, 0]),
        ("glTexImage2D", &[0x8064, 0, 0x8058, 4, 4, 0, 0x1908, 0x1401, 0]),
        ("glTexImage3D", &[0x8070, 0, 0x8058, 4, 4, 4, 0, 0x1908, 0x1401, 0]),
        ("glGetTexLevelParameteriv", &[0x8064, 0, 0x1000, out]),
        // Pixels.
        ("glPixelStorei", &[0x0CF5, 1]),
        ("glPixelStoref", &[0x0D05, f(1.0)]),
        ("glReadPixels", &[0, 0, 1, 1, 0x1908, 0x1401, buf]),
        // Vertex arrays and the client state.
        ("glVertexPointer", &[3, 0x1406, 0, buf]),
        ("glNormalPointer", &[0x1406, 0, buf]),
        ("glColorPointer", &[4, 0x1406, 0, buf]),
        ("glTexCoordPointer", &[2, 0x1406, 0, buf]),
        ("glEdgeFlagPointer", &[0, buf]),
        ("glInterleavedArrays", &[0x2A21, 0, buf]),
        ("glEnableClientState", &[0x8074]),
        ("glDisableClientState", &[0x8074]),
        ("glClientActiveTexture", &[0x84C0]),
        ("glPushClientAttrib", &[0xFFFF_FFFF]),
        ("glPopClientAttrib", &[]),
        // Selection and feedback.
        ("glFeedbackBuffer", &[16, 0x0601, buf]),
        ("glSelectBuffer", &[16, buf]),
        ("glRenderMode", &[0x1C00]),
        // Flush, finish and the queries of state.
        ("glFlush", &[]),
        ("glFinish", &[]),
        ("glGetError", &[]),
        ("glIsEnabled", &[0x0B71]),
        ("glGetString", &[0x1F00]),
        ("glGetIntegerv", &[0x0B21, out]),
        ("glGetFloatv", &[0x0B21, out]),
        ("glGetDoublev", &[0x0B21, out]),
        ("glGetBooleanv", &[0x0B71, out]),
        ("glGetPointerv", &[0x808E, out]),
        ("glGetTexParameteriv", &[GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, out]),
        ("glGetTexLevelParameteriv", &[GL_TEXTURE_2D, 0, 0x1000, out]),
        ("glGetTexEnviv", &[0x2300, 0x2200, out]),
        ("glGetLightfv", &[0x4000, 0x1200, out]),
        ("glGetMaterialfv", &[0x0404, 0x1200, out]),
        // Buffer objects, queries, shaders, generic attributes.
        ("glGenBuffers", &[1, out]),
        ("glBindBuffer", &[0x8892, 1]),
        ("glBufferData", &[0x8892, 16, buf, 0x88E4]),
        ("glBufferSubData", &[0x8892, 0, 4, buf]),
        ("glIsBuffer", &[1]),
        ("glBindBuffer", &[0x8892, 0]),
        ("glDeleteBuffers", &[1, out]),
        ("glGenQueries", &[1, out]),
        ("glIsQuery", &[1]),
        ("glDeleteQueries", &[1, out]),
        ("glCreateProgram", &[]),
        ("glCreateShader", &[0x8B31]),
        ("glIsProgram", &[1]),
        ("glIsShader", &[2]),
        ("glDeleteShader", &[2]),
        ("glDeleteProgram", &[1]),
        ("glVertexAttribPointer", &[0, 4, 0x1406, 0, 0, buf]),
        ("glEnableVertexAttribArray", &[0]),
        ("glDisableVertexAttribArray", &[0]),
    ];
    gl.call("glNewList", &[1, GL_COMPILE]);
    for (name, args) in not_compiled {
        assert!(gl.try_call(name, args).is_some(), "{name} is not an opengl32 function");
        assert_eq!(gl.recorded(), 0, "{name} was compiled into the list");
    }
    gl.call("glEndList", &[]);
    assert_eq!(gl.list_len(1), Some(0));
    // A command that is compiled, for contrast.
    gl.call("glNewList", &[2, GL_COMPILE]);
    gl.call("glLineWidth", &[f(3.0)]);
    gl.call("glEndList", &[]);
    assert_eq!(gl.list_len(2), Some(1));
}
