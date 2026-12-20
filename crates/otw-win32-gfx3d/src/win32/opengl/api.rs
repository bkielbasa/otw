//! The OpenGL, WGL and GLU entry points: arguments read by signature,
//! guest memory read into commands for the context (`context`), contexts
//! made current per thread, and frames shown in their windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::context::{self as gl, Cmd, Context, GlVertex};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

/// OpenGL, WGL and GLU in the DLL registry (#401): floats and doubles
/// on a 32-bit program's stack, in registers for a 64-bit one.
pub struct OpenGl;

/// What `leaves` registers.
pub static DLL: OpenGl = OpenGl;

impl crate::win32::dlls::Dll for OpenGl {
    fn name(&self) -> &'static str {
        "opengl"
    }

    fn order(&self) -> u8 {
        40
    }

    fn wide32_arg_count(&self, dll: &str, name: &crate::kernel::pe::ImportName) -> crate::win32::dlls::Answer<usize> {
        let text = name.as_str().filter(|text| handles(dll, text))?;
        Some(arg_count(text, false))
    }

    fn wide32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &crate::kernel::pe::ImportName, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let text = name.as_str().filter(|text| handles(dll, text))?;
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        Some(call(ctx, memory, text, &wide, false))
    }

    fn arg_count64(&self, dll: &str, name: &crate::kernel::pe::ImportName) -> crate::win32::dlls::Answer<usize> {
        let text = name.as_str().filter(|text| handles(dll, text))?;
        Some(arg_count(text, true))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &crate::kernel::pe::ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let text = name.as_str().filter(|text| handles(dll, text))?;
        Some(call(ctx, memory, text, args, true))
    }
}

/// The DLLs served here.
pub fn handles(dll: &str, name: &str) -> bool {
    let dll = dll.rsplit(['\\', '/']).next().unwrap_or(dll);
    if dll.eq_ignore_ascii_case("opengl32.dll") || dll.eq_ignore_ascii_case("opengl32") {
        return signature(name).is_some();
    }
    if dll.eq_ignore_ascii_case("glu32.dll") || dll.eq_ignore_ascii_case("glu32") {
        return name.starts_with("glu") && signature(name).is_some();
    }
    if dll.eq_ignore_ascii_case("gdi32.dll") || dll.eq_ignore_ascii_case("gdi32") {
        return matches!(name, "ChoosePixelFormat" | "DescribePixelFormat" | "GetPixelFormat" | "SetPixelFormat" | "SwapBuffers");
    }
    false
}

/// A function's arguments: `i` an integer, handle or pointer, `f` a float,
/// `d` a double.
pub fn signature(name: &str) -> Option<&'static str> {
    if let Some(sig) = family_signature(name) {
        return Some(sig);
    }
    if let Some(sig) = old_signature(name) {
        return Some(sig);
    }
    super::modern::signature(name)
}

fn old_signature(name: &str) -> Option<&'static str> {
    Some(match name {
        "wglCreateContextAttribsARB" => "iii",
        "wglChoosePixelFormatARB" | "wglGetPixelFormatAttribivARB" | "wglGetPixelFormatAttribfvARB" => "iiiiii",
        "wglGetPbufferDCARB" | "wglMakeContextCurrentARB" => "iii",
        // WGL and GDI32.
        "wglCreateContext" | "wglDeleteContext" | "wglGetProcAddress" | "wglSwapBuffers" | "wglGetPixelFormat" => "i",
        "wglMakeCurrent" | "wglShareLists" | "wglCreateLayerContext" | "wglSwapLayerBuffers" | "wglChoosePixelFormat" => "ii",
        "wglGetCurrentContext" | "wglGetCurrentDC" | "wglGetSwapIntervalEXT" | "wglGetExtensionsStringEXT" => "",
        "wglCopyContext" | "wglSetPixelFormat" | "wglRealizeLayerPalette" => "iii",
        "wglDescribePixelFormat" | "wglUseFontBitmapsA" | "wglUseFontBitmapsW" => "iiii",
        "wglUseFontOutlinesA" | "wglUseFontOutlinesW" => "iiiiffii",
        "wglDescribeLayerPlane" | "wglGetLayerPaletteEntries" | "wglSetLayerPaletteEntries" => "iiiii",
        "wglSwapIntervalEXT" | "wglGetExtensionsStringARB" => "i",
        "ChoosePixelFormat" => "ii",
        "DescribePixelFormat" => "iiii",
        "GetPixelFormat" | "SwapBuffers" => "i",
        "SetPixelFormat" => "iii",
        // OpenGL 1.1.
        "glBegin" | "glCallList" | "glClear" | "glClearStencil" | "glCullFace" | "glDepthFunc" | "glDepthMask"
        | "glDisable" | "glEnable" | "glDisableClientState" | "glEnableClientState" | "glDrawBuffer" | "glReadBuffer"
        | "glFrontFace" | "glGenLists" | "glGetString" | "glIsEnabled" | "glIsList" | "glIsTexture" | "glListBase"
        | "glLoadMatrixd" | "glLoadMatrixf" | "glMultMatrixd" | "glMultMatrixf" | "glMatrixMode" | "glShadeModel"
        | "glStencilMask" | "glIndexMask" | "glArrayElement" | "glEdgeFlag" | "glEdgeFlagv" | "glLogicOp"
        | "glPolygonStipple" | "glGetPolygonStipple" | "glPushAttrib" | "glPushClientAttrib" | "glPushName"
        | "glLoadName" | "glRenderMode" | "glEvalPoint1" | "glBlendEquation" | "glActiveTexture"
        | "glClientActiveTexture" | "glBlendEquationEXT" | "glActiveTextureARB" | "glClientActiveTextureARB" => "i",
        "glEnd" | "glEndList" | "glFinish" | "glFlush" | "glGetError" | "glInitNames" | "glLoadIdentity"
        | "glPopAttrib" | "glPopClientAttrib" | "glPopMatrix" | "glPopName" | "glPushMatrix" => "",
        "glAlphaFunc" | "glAccum" | "glFogf" | "glLightModelf" | "glPixelStoref" | "glPixelTransferf" => "if",
        "glBindTexture" | "glBlendFunc" | "glColorMaterial" | "glDeleteLists" | "glDeleteTextures" | "glFogfv"
        | "glFogi" | "glFogiv" | "glGenTextures" | "glGetBooleanv" | "glGetClipPlane" | "glGetDoublev"
        | "glGetFloatv" | "glGetIntegerv" | "glGetPointerv" | "glHint" | "glLightModelfv" | "glLightModeli"
        | "glLightModeliv" | "glLineStipple" | "glNewList" | "glPixelStorei" | "glPixelTransferi"
        | "glPolygonMode" | "glSelectBuffer" | "glClipPlane" | "glEdgeFlagPointer" | "glEvalPoint2"
        | "glGetPixelMapfv" | "glGetPixelMapuiv" | "glGetPixelMapusv" | "glBindTextureEXT" => "ii",
        "glAreTexturesResident" | "glCallLists" | "glDrawArrays" | "glGetLightfv" | "glGetLightiv"
        | "glGetMaterialfv" | "glGetMaterialiv" | "glGetTexEnvfv" | "glGetTexEnviv" | "glGetTexGendv"
        | "glGetTexGenfv" | "glGetTexGeniv" | "glGetTexParameterfv" | "glGetTexParameteriv" | "glIndexPointer"
        | "glInterleavedArrays" | "glLightfv" | "glLighti" | "glLightiv" | "glMaterialfv" | "glMateriali"
        | "glMaterialiv" | "glNormalPointer" | "glPrioritizeTextures" | "glStencilFunc" | "glStencilOp"
        | "glTexEnvfv" | "glTexEnvi" | "glTexEnviv" | "glTexGendv" | "glTexGenfv" | "glTexGeni" | "glTexGeniv"
        | "glTexParameterfv" | "glTexParameteri" | "glTexParameteriv" | "glFeedbackBuffer" | "glEvalMesh1"
        | "glGetMapdv" | "glGetMapfv" | "glGetMapiv" | "glPixelMapfv" | "glPixelMapuiv" | "glPixelMapusv"
        | "glDrawArraysEXT" => "iii",
        "glLightf" | "glMaterialf" | "glTexEnvf" | "glTexGenf" | "glTexParameterf" => "iif",
        "glTexGend" => "iid",
        "glClearColor" | "glClearAccum" | "glRotatef" | "glBlendColor" | "glBlendColorEXT" => "ffff",
        "glRotated" => "dddd",
        "glClearDepth" => "d",
        "glClearIndex" | "glLineWidth" | "glPointSize" | "glPassThrough" => "f",
        "glColorMask" | "glColorPointer" | "glDrawElements" | "glScissor" | "glTexCoordPointer" | "glVertexPointer"
        | "glViewport" | "glGetTexLevelParameterfv" | "glGetTexLevelParameteriv" | "glBlendFuncSeparate" => "iiii",
        "glCopyPixels" | "glDrawPixels" | "glEvalMesh2" | "glGetTexImage" => "iiiii",
        "glDrawRangeElements" | "glCopyTexSubImage1D" => "iiiiii",
        "glCopyTexImage1D" | "glTexSubImage1D" | "glReadPixels" => "iiiiiii",
        "glCopyTexImage2D" | "glCopyTexSubImage2D" | "glTexImage1D" => "iiiiiiii",
        "glTexImage2D" | "glTexSubImage2D" => "iiiiiiiii",
        "glBitmap" => "iiffffi",
        "glDepthRange" => "dd",
        "glFrustum" | "glOrtho" => "dddddd",
        "glPixelZoom" | "glPolygonOffset" => "ff",
        "glScaled" | "glTranslated" => "ddd",
        "glScalef" | "glTranslatef" => "fff",
        "glMapGrid1d" => "idd",
        "glMapGrid1f" => "iff",
        "glMapGrid2d" => "iddidd",
        "glMapGrid2f" => "iffiff",
        "glMap1d" => "iddiii",
        "glMap1f" => "iffiii",
        "glMap2d" => "iddiiddiii",
        "glMap2f" => "iffiiffiii",
        // GLU.
        "gluPerspective" | "gluOrtho2D" => "dddd",
        "gluLookAt" => "ddddddddd",
        "gluBuild2DMipmaps" => "iiiiiii",
        "gluBuild1DMipmaps" => "iiiiii",
        "gluScaleImage" => "iiiiiiiii",
        "gluErrorString" | "gluGetString" | "gluDeleteQuadric" | "gluErrorUnicodeStringEXT" => "i",
        "gluNewQuadric" => "",
        "gluQuadricNormals" | "gluQuadricTexture" | "gluQuadricDrawStyle" | "gluQuadricOrientation" => "ii",
        "gluSphere" => "idii",
        "gluCylinder" => "idddii",
        "gluDisk" => "iddii",
        "gluPartialDisk" => "iddiidd",
        "gluProject" | "gluUnProject" => "dddiiiiii",
        "gluPickMatrix" => "ddddi",
        _ => return None,
    })
}

/// glVertex, glColor, glTexCoord, glNormal, glRasterPos, glIndex,
/// glEvalCoord and glRect in each of their forms: `glColor3ub`,
/// `glVertex3fv`...
fn family_signature(name: &str) -> Option<&'static str> {
    let (family, rest) = family_of(name)?;
    let count = rest.chars().next()?.to_digit(10)? as usize;
    let rest = &rest[1..];
    let (kind, pointer) = match rest.strip_suffix('v') {
        Some(kind) => (kind, true),
        None => (rest, false),
    };
    if !matches!(kind, "b" | "d" | "f" | "i" | "s" | "ub" | "ui" | "us") {
        return None;
    }
    let counts: &[usize] = match family {
        "glVertex" | "glRasterPos" => &[2, 3, 4],
        "glColor" => &[3, 4],
        "glTexCoord" => &[1, 2, 3, 4],
        "glNormal" => &[3],
        "glEvalCoord" => &[1, 2],
        "glRect" => &[0],
        _ => return None,
    };
    if family == "glRect" {
        // glRectf(x1, y1, x2, y2), glRectfv(v1, v2): no count in the name.
        return Some(match (kind, pointer) {
            (_, true) => "ii",
            ("d", false) => "dddd",
            ("f", false) => "ffff",
            _ => "iiii",
        });
    }
    if !counts.contains(&count) {
        return None;
    }
    if pointer {
        return Some("i");
    }
    let one = match kind {
        "d" => 'd',
        "f" => 'f',
        _ => 'i',
    };
    Some(match (one, count) {
        ('d', 1) => "d",
        ('d', 2) => "dd",
        ('d', 3) => "ddd",
        ('d', 4) => "dddd",
        ('f', 1) => "f",
        ('f', 2) => "ff",
        ('f', 3) => "fff",
        ('f', 4) => "ffff",
        (_, 1) => "i",
        (_, 2) => "ii",
        (_, 3) => "iii",
        _ => "iiii",
    })
}

/// The family and what follows it in the name.
fn family_of(name: &str) -> Option<(&'static str, &str)> {
    // glRect has no count: "glRectf" is read as "0f".
    if let Some(rest) = name.strip_prefix("glRect") {
        return Some(("glRect", leak_zero(rest))).filter(|(_, rest)| !rest.is_empty());
    }
    for family in ["glVertex", "glColor", "glTexCoord", "glNormal", "glRasterPos", "glEvalCoord"] {
        if let Some(rest) = name.strip_prefix(family) {
            return Some((family, rest));
        }
    }
    None
}

/// "f" as "0f" (glRect's count-less names in the family parser's shape).
fn leak_zero(rest: &str) -> &str {
    match rest {
        "d" => "0d",
        "dv" => "0dv",
        "f" => "0f",
        "fv" => "0fv",
        "i" => "0i",
        "iv" => "0iv",
        "s" => "0s",
        "sv" => "0sv",
        _ => "",
    }
}

/// Stack slots a 32-bit caller pushes (a double is two).
fn slots(sig: &str) -> usize {
    sig.chars().map(|c| if c == 'd' || c == 'q' { 2 } else { 1 }).sum()
}

/// The argument count the loader pops (32-bit) or reads (x64).
pub fn arg_count(name: &str, x64: bool) -> Option<usize> {
    let sig = signature(name)?;
    Some(if x64 { sig.len() } else { slots(sig) })
}

#[derive(Clone, Copy, Debug)]
enum Value {
    Int(u64),
    Float(f32),
    Double(f64),
}

/// Arguments read by signature.
///
/// On ARM64 (`x64 && memory.is_arm64()`), the CPU runner supplies `raw` as
/// `[X0..X7, stack[0], stack[1], ...]` of length `arg_count(name, true) ==
/// sig.len()`, and `memory.xmm(0..8)` returns `Q0..Q7` low 64 bits. Under
/// AAPCS64, integer and floating-point registers advance independently
/// (`int_reg < 8 => raw[int_reg]`, `fp_reg < 8 => memory.xmm(fp_reg)`), and
/// any >8 overflow shares `raw[8 + stack_slot]`. Since `stack_slot > 0`
/// implies `int_count > 8` or `fp_count > 8`, `8 + stack_slot <= sig.len()`
/// holds for every signature without altering `arg_count`.
pub(super) struct Args(Vec<Value>);

impl Args {
    pub(super) fn read(sig: &str, raw: &[u64], x64: bool, memory: &mut dyn GuestMemory) -> Args {
        let mut values = Vec::with_capacity(sig.len());
        let arm64 = x64 && memory.is_arm64();
        let mut slot = 0usize;
        let mut int_reg = 0usize;
        let mut fp_reg = 0usize;
        let mut stack_slot = 0usize;
        let raw_at = |i: usize| raw.get(i).copied().unwrap_or(0);
        for (index, kind) in sig.chars().enumerate() {
            let value = if arm64 {
                match kind {
                    'f' if fp_reg < 8 => {
                        let bits = memory.xmm(fp_reg) as u32;
                        fp_reg += 1;
                        Value::Float(f32::from_bits(bits))
                    }
                    'd' if fp_reg < 8 => {
                        let bits = memory.xmm(fp_reg);
                        fp_reg += 1;
                        Value::Double(f64::from_bits(bits))
                    }
                    'f' => {
                        let bits = raw_at(8 + stack_slot) as u32;
                        stack_slot += 1;
                        Value::Float(f32::from_bits(bits))
                    }
                    'd' => {
                        let bits = raw_at(8 + stack_slot);
                        stack_slot += 1;
                        Value::Double(f64::from_bits(bits))
                    }
                    _ if int_reg < 8 => {
                        let v = raw_at(int_reg);
                        int_reg += 1;
                        Value::Int(v)
                    }
                    _ => {
                        let v = raw_at(8 + stack_slot);
                        stack_slot += 1;
                        Value::Int(v)
                    }
                }
            } else if x64 {
                match kind {
                    'f' if index < 4 => Value::Float(f32::from_bits(memory.xmm(index) as u32)),
                    'd' if index < 4 => Value::Double(f64::from_bits(memory.xmm(index))),
                    'f' => Value::Float(f32::from_bits(raw_at(index) as u32)),
                    'd' => Value::Double(f64::from_bits(raw_at(index))),
                    _ => Value::Int(raw_at(index)),
                }
            } else {
                match kind {
                    'f' => Value::Float(f32::from_bits(raw_at(slot) as u32)),
                    'd' => {
                        let bits = (raw_at(slot) & 0xFFFF_FFFF) | (raw_at(slot + 1) << 32);
                        slot += 1;
                        Value::Double(f64::from_bits(bits))
                    }
                    'q' => {
                        let bits = (raw_at(slot) & 0xFFFF_FFFF) | (raw_at(slot + 1) << 32);
                        slot += 1;
                        Value::Int(bits)
                    }
                    _ => Value::Int(raw_at(slot) & 0xFFFF_FFFF),
                }
            };
            slot += 1;
            values.push(value);
        }
        Args(values)
    }

    pub(super) fn u(&self, i: usize) -> u32 {
        match self.0.get(i) {
            Some(Value::Int(v)) => *v as u32,
            Some(Value::Float(f)) => *f as i32 as u32,
            Some(Value::Double(d)) => *d as i32 as u32,
            None => 0,
        }
    }

    pub(super) fn i(&self, i: usize) -> i32 {
        self.u(i) as i32
    }

    pub(super) fn f(&self, i: usize) -> f32 {
        self.d(i) as f32
    }

    pub(super) fn d(&self, i: usize) -> f64 {
        match self.0.get(i) {
            Some(Value::Int(v)) => *v as u32 as i32 as f64,
            Some(Value::Float(f)) => *f as f64,
            Some(Value::Double(d)) => *d,
            None => 0.0,
        }
    }
}

/// Client-side state of a context: arrays and pixel storage.
#[derive(Clone, Debug, Default)]
pub(super) struct Client {
    pub(super) vertex: Array,
    pub(super) color: Array,
    pub(super) texcoord: Array,
    pub(super) normal: Array,
    /// glEdgeFlagPointer's array.
    pub(super) edge: Array,
    /// Texture units 1-7's coordinate arrays, and glClientActiveTexture's
    /// unit (0-7).
    pub(super) multi: [Array; 7],
    pub(super) client_active: u32,
    /// glPixelStore's unpack and pack modes (`packing`).
    pub(super) unpack: super::packing::PixelStore,
    pub(super) pack: super::packing::PixelStore,
    next_list: u32,
    next_texture: u32,
    /// glPushClientAttrib's stack: its mask, the arrays and pixel storage,
    /// and GL_ARRAY_BUFFER's binding.
    client_attribs: Vec<(u32, Box<Client>, u32)>,
    /// Single-buffered: glFlush shows the picture.
    single_buffered: bool,
    swap_interval: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Array {
    pub(super) enabled: bool,
    pub(super) size: u32,
    pub(super) kind: u32,
    pub(super) stride: u32,
    /// An address, or an offset into `buffer`.
    pub(super) pointer: u32,
    /// The GL_ARRAY_BUFFER bound when the pointer was set (0: none).
    pub(super) buffer: u32,
}

impl Client {
    /// The arrays and pixel storage glPushClientAttrib keeps.
    fn client_state(&self) -> Client {
        Client {
            vertex: self.vertex,
            color: self.color,
            texcoord: self.texcoord,
            normal: self.normal,
            edge: self.edge,
            multi: self.multi,
            client_active: self.client_active,
            unpack: self.unpack,
            pack: self.pack,
            ..Client::default()
        }
    }

    /// The texture coordinate array of the client-active unit.
    pub(super) fn texcoord_array(&mut self) -> &mut Array {
        match self.client_active {
            0 => &mut self.texcoord,
            n => &mut self.multi[(n as usize - 1).min(6)],
        }
    }
}

const GL_VERTEX_ARRAY: u32 = 0x8074;
const GL_NORMAL_ARRAY: u32 = 0x8075;
const GL_COLOR_ARRAY: u32 = 0x8076;
const GL_TEXTURE_COORD_ARRAY: u32 = 0x8078;
const GL_EDGE_FLAG_ARRAY: u32 = 0x8079;

const GL_BYTE: u32 = 0x1400;
const GL_UNSIGNED_BYTE: u32 = 0x1401;
const GL_SHORT: u32 = 0x1402;
const GL_UNSIGNED_SHORT: u32 = 0x1403;
const GL_INT: u32 = 0x1404;
const GL_UNSIGNED_INT: u32 = 0x1405;
const GL_FLOAT: u32 = 0x1406;
const GL_DOUBLE: u32 = 0x140A;

fn type_size(kind: u32) -> u32 {
    match kind {
        GL_BYTE | GL_UNSIGNED_BYTE => 1,
        GL_SHORT | GL_UNSIGNED_SHORT | 0x140B => 2, // and GL_HALF_FLOAT
        GL_DOUBLE => 8,
        _ => 4,
    }
}

/// One component of `kind` at `at`; `normalize` maps integers to [0, 1]
/// or [-1, 1] (colours, normals).
fn read_component(memory: &mut dyn GuestMemory, at: u32, kind: u32, normalize: bool) -> f32 {
    let bytes = memory.read_bytes(at, type_size(kind) as usize).unwrap_or_default();
    let b = |i: usize| bytes.get(i).copied().unwrap_or(0);
    let (value, scale) = match kind {
        GL_BYTE => (b(0) as i8 as f32, 127.0),
        GL_UNSIGNED_BYTE => (b(0) as f32, 255.0),
        GL_SHORT => (i16::from_le_bytes([b(0), b(1)]) as f32, 32767.0),
        GL_UNSIGNED_SHORT => (u16::from_le_bytes([b(0), b(1)]) as f32, 65535.0),
        GL_INT => (i32::from_le_bytes([b(0), b(1), b(2), b(3)]) as f32, 2_147_483_647.0),
        GL_UNSIGNED_INT => (u32::from_le_bytes([b(0), b(1), b(2), b(3)]) as f32, 4_294_967_295.0),
        GL_DOUBLE => (f64::from_le_bytes([b(0), b(1), b(2), b(3), b(4), b(5), b(6), b(7)]) as f32, 1.0),
        0x140B => (super::objects::half(u16::from_le_bytes([b(0), b(1)])), 1.0), // GL_HALF_FLOAT
        _ => (f32::from_le_bytes([b(0), b(1), b(2), b(3)]), 1.0),
    };
    if normalize {
        value / scale
    } else {
        value
    }
}

/// The type a family function's name ends in.
fn suffix_kind(name: &str) -> u32 {
    let name = name.strip_suffix('v').unwrap_or(name);
    if name.ends_with("ub") {
        GL_UNSIGNED_BYTE
    } else if name.ends_with("us") {
        GL_UNSIGNED_SHORT
    } else if name.ends_with("ui") {
        GL_UNSIGNED_INT
    } else if name.ends_with('b') {
        GL_BYTE
    } else if name.ends_with('s') {
        GL_SHORT
    } else if name.ends_with('i') {
        GL_INT
    } else if name.ends_with('d') {
        GL_DOUBLE
    } else {
        GL_FLOAT
    }
}

/// An integer argument by value: only its type's bits count (a short is
/// pushed as 32 bits).
fn int_value(value: u32, kind: u32) -> f32 {
    match kind {
        GL_BYTE => value as u8 as i8 as f32,
        GL_UNSIGNED_BYTE => (value & 0xFF) as f32,
        GL_SHORT => value as u16 as i16 as f32,
        GL_UNSIGNED_SHORT => (value & 0xFFFF) as f32,
        GL_UNSIGNED_INT => value as f32,
        _ => value as i32 as f32,
    }
}

/// Integer arguments of glColor/glNormal by value: normalized as their
/// type says.
fn normalize_int(value: u32, kind: u32) -> f32 {
    match kind {
        GL_BYTE => value as u8 as i8 as f32 / 127.0,
        GL_UNSIGNED_BYTE => (value & 0xFF) as f32 / 255.0,
        GL_SHORT => value as u16 as i16 as f32 / 32767.0,
        GL_UNSIGNED_SHORT => (value & 0xFFFF) as f32 / 65535.0,
        GL_INT => value as i32 as f32 / 2_147_483_647.0,
        GL_UNSIGNED_INT => value as f32 / 4_294_967_295.0,
        _ => value as f32,
    }
}

/// Per-process OpenGL state.
#[derive(Default)]
pub struct State {
    contexts: HashMap<u32, (Context, Client)>,
    next_context: u32,
    /// Each thread's current context and DC.
    current: HashMap<u32, (u32, u32)>,
    /// Pixel formats set on windows (and on DCs without one).
    formats: HashMap<u32, u32>,
    /// Strings handed out (glGetString, gluErrorString...), by text.
    strings: HashMap<String, u32>,
    quadrics: HashMap<u32, super::glu::Quadric>,
    next_quadric: u32,
    /// Contexts sharing their objects (wglShareLists, the share context
    /// of wglCreateContextAttribsARB): each one's group (by its first
    /// member), and the member each group's objects are in now.
    share_groups: HashMap<u32, u32>,
    share_holder: HashMap<u32, u32>,
    /// Shaders compiled before, by stage and source: VLC compiles the
    /// same few again each time it loops a clip (a new context each
    /// time), 10 ms each (#214).
    compiled: HashMap<(super::glsl::StageKind, String), Result<super::glsl::Unit, String>>,
}

/// The most shaders [`State::compiled`] keeps (a program that makes
/// shaders from changing text must not fill memory with them).
const COMPILED_KEPT: usize = 64;

/// A shader compiled before from this stage and source (`glCompileShader`).
pub(super) fn compiled_before(ctx: &ApiContext, stage: super::glsl::StageKind, source: &str) -> Option<Result<super::glsl::Unit, String>> {
    ctx.shared.borrow().ext.get::<State>().compiled.get(&(stage, source.to_string())).cloned()
}

/// Keep a compiled shader for the next `glCompileShader` of its source.
pub(super) fn remember_compiled(ctx: &ApiContext, stage: super::glsl::StageKind, source: String, unit: Result<super::glsl::Unit, String>) {
    let mut shared = ctx.shared.borrow_mut();
    let compiled = &mut shared.ext.get_mut::<State>().compiled;
    if compiled.len() >= COMPILED_KEPT {
        compiled.clear();
    }
    compiled.insert((stage, source), unit);
}

/// What contexts of a share group have in common: textures, display
/// lists, buffers, shaders, programs, renderbuffers, samplers and the
/// names they take. They live in one member at a time, moved into the
/// one a call runs on (`State::share_into`).
#[derive(Default)]
struct Shared {
    textures: HashMap<u32, gl::Texture>,
    lists: HashMap<u32, Vec<Cmd>>,
    buffers: HashMap<u32, super::objects::Buffer>,
    shaders: HashMap<u32, super::objects::ShaderObject>,
    programs: HashMap<u32, super::objects::ProgramObject>,
    renderbuffers: HashMap<u32, super::objects::Renderbuffer>,
    samplers: HashMap<u32, super::textures::SamplerParams>,
    names: [u32; 6],
}

impl Shared {
    fn take(c: &mut Context, client: &mut Client) -> Shared {
        let o = &mut c.objects;
        Shared {
            textures: core::mem::take(&mut c.textures),
            lists: core::mem::take(&mut c.lists),
            buffers: core::mem::take(&mut o.buffers),
            shaders: core::mem::take(&mut o.shaders),
            programs: core::mem::take(&mut o.programs),
            renderbuffers: core::mem::take(&mut o.renderbuffers),
            samplers: core::mem::take(&mut o.samplers),
            names: [o.next_buffer, o.next_shader, o.next_renderbuffer, o.next_sampler, client.next_texture, client.next_list],
        }
    }

    /// Into `c`, keeping what it has made meanwhile.
    fn put(self, c: &mut Context, client: &mut Client) {
        c.textures.extend(self.textures);
        c.lists.extend(self.lists);
        let o = &mut c.objects;
        o.buffers.extend(self.buffers);
        o.shaders.extend(self.shaders);
        o.programs.extend(self.programs);
        o.renderbuffers.extend(self.renderbuffers);
        o.samplers.extend(self.samplers);
        let [b, s, r, sm, t, l] = self.names;
        o.next_buffer = o.next_buffer.max(b);
        o.next_shader = o.next_shader.max(s);
        o.next_renderbuffer = o.next_renderbuffer.max(r);
        o.next_sampler = o.next_sampler.max(sm);
        client.next_texture = client.next_texture.max(t);
        client.next_list = client.next_list.max(l);
    }
}

impl State {
    /// Make `member` share `with`'s objects (its own join them).
    pub(super) fn share(&mut self, with: u32, member: u32) -> bool {
        if with == member || !self.contexts.contains_key(&with) || !self.contexts.contains_key(&member) {
            return with == member;
        }
        let group = *self.share_groups.entry(with).or_insert(with);
        self.share_holder.entry(group).or_insert(with);
        // Its own objects go into the group.
        let holder = self.share_holder[&group];
        if let Some((c, client)) = self.contexts.get_mut(&member) {
            let own = Shared::take(c, client);
            if let Some((h, hclient)) = self.contexts.get_mut(&holder) {
                own.put(h, hclient);
            }
        }
        self.share_groups.insert(member, group);
        true
    }

    /// Move the objects of `handle`'s share group into it.
    fn share_into(&mut self, handle: u32) {
        let Some(&group) = self.share_groups.get(&handle) else { return };
        let holder = self.share_holder.get(&group).copied().unwrap_or(handle);
        if holder != handle {
            if let Some(shared) = self.contexts.get_mut(&holder).map(|(c, client)| Shared::take(c, client)) {
                if let Some((c, client)) = self.contexts.get_mut(&handle) {
                    shared.put(c, client);
                }
            }
        }
        self.share_holder.insert(group, handle);
    }

    /// A context is deleted: its group's objects go to another member.
    fn unshare(&mut self, handle: u32) {
        let Some(group) = self.share_groups.remove(&handle) else { return };
        let next = self.share_groups.iter().find(|(_, g)| **g == group).map(|(h, _)| *h);
        match next {
            Some(next) => {
                if self.share_holder.get(&group) == Some(&handle) {
                    if let Some(shared) = self.contexts.get_mut(&handle).map(|(c, client)| Shared::take(c, client)) {
                        if let Some((c, client)) = self.contexts.get_mut(&next) {
                            shared.put(c, client);
                        }
                    }
                    self.share_holder.insert(group, next);
                }
            }
            None => {
                self.share_holder.remove(&group);
            }
        }
    }
    pub(super) fn new_quadric(&mut self) -> u32 {
        self.next_quadric += 1;
        let handle = 0x0002_0000 + self.next_quadric;
        self.quadrics.insert(handle, super::glu::Quadric::default());
        handle
    }

    pub(super) fn delete_quadric(&mut self, handle: u32) {
        self.quadrics.remove(&handle);
    }

    pub(super) fn change_quadric(&mut self, handle: u32, change: impl FnOnce(&mut super::glu::Quadric)) {
        if let Some(q) = self.quadrics.get_mut(&handle) {
            change(q);
        }
    }

    pub(super) fn quadric(&self, handle: u32) -> Option<super::glu::Quadric> {
        self.quadrics.get(&handle).copied()
    }
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "opengl::State({} contexts)", self.contexts.len())
    }
}

const PFD_DOUBLEBUFFER: u32 = 0x1;
const PFD_DRAW_TO_WINDOW: u32 = 0x4;
const PFD_SUPPORT_GDI: u32 = 0x10;
const PFD_SUPPORT_OPENGL: u32 = 0x20;
const PFD_DOUBLEBUFFER_DONTCARE: u32 = 0x4000_0000;

/// The pixel formats: 1 double-buffered, 2 single-buffered, 3 and 4
/// double-buffered with 4 and 2 samples a pixel (WGL_SAMPLES_ARB); all
/// 32-bit RGBA with a 24-bit depth and an 8-bit stencil buffer.
const FORMATS: u32 = 4;

/// A pixel format's samples a pixel (1: not a multisample one).
pub(super) fn format_samples(format: u32) -> u32 {
    match format {
        3 => 4,
        4 => 2,
        _ => 1,
    }
}

/// wglChoosePixelFormatARB's formats for a request: double-buffered
/// unless WGL_DOUBLE_BUFFER_ARB is false, with at least
/// WGL_SAMPLE_BUFFERS_ARB sample buffers and WGL_SAMPLES_ARB samples
/// (both minimums), the fewest samples first.
pub(super) fn choose_formats(double: bool, sample_buffers: u32, samples: u32) -> Vec<u32> {
    let mut formats: Vec<u32> = (1..=FORMATS)
        .filter(|&f| (f != 2) == double)
        .filter(|&f| {
            let n = format_samples(f);
            let buffers = u32::from(n > 1);
            buffers >= sample_buffers && (n > 1 && n >= samples || n == 1 && samples <= 1)
        })
        .collect();
    formats.sort_by_key(|&f| format_samples(f));
    formats
}

fn describe(format: u32) -> [u8; 40] {
    let mut d = [0u8; 40];
    d[0..2].copy_from_slice(&40u16.to_le_bytes());
    d[2..4].copy_from_slice(&1u16.to_le_bytes());
    let flags = PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | if format != 2 { PFD_DOUBLEBUFFER } else { PFD_SUPPORT_GDI };
    d[4..8].copy_from_slice(&flags.to_le_bytes());
    d[8] = 0; // PFD_TYPE_RGBA
    d[9] = 32;
    // Red, green, blue bits and shifts; alpha.
    d[10..18].copy_from_slice(&[8, 16, 8, 8, 8, 0, 8, 24]);
    d[23] = 24;
    d[24] = 8;
    d
}

fn window_size(ctx: &ApiContext, hdc: u32) -> Option<(u32, u32)> {
    let shared = ctx.shared.borrow();
    let hwnd = crate::win32::gdi::window_of_dc(&shared, hdc)?;
    let window = shared.gui.window(hwnd)?;
    let (w, h) = crate::win32::user::client_size(window);
    Some((w.max(0) as u32, h.max(0) as u32))
}

fn format_key(ctx: &ApiContext, hdc: u32) -> u32 {
    crate::win32::gdi::window_of_dc(&ctx.shared.borrow(), hdc).unwrap_or(hdc)
}

pub(super) fn trace() -> bool {
    std::env::var_os("OTW_TRACE_GL").is_some()
}

/// OTW_TRACE_GL_FRAMES: where a program's OpenGL time goes, frame by
/// frame (one line per SwapBuffers: the time in uploads, draws, the swap
/// and the rest of the calls, and the time since the last frame).
pub mod frames {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use std::{cell::RefCell, time::Instant};

    pub fn trace() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("OTW_TRACE_GL_FRAMES").is_some())
    }

    #[derive(Default)]
    struct Stats {
        frame: u64,
        /// Microseconds: uploads, draws, clears, the swap, the rest.
        us: [u64; 5],
        last: Option<Instant>,
        /// The frame's uploads, sampled and hashed (`uploaded`): the same
        /// from one swap to the next when a picture is shown again (VLC
        /// redraws its last one every 80 ms), not a new one.
        picture: u64,
        /// Draws found already in the framebuffer, not shaded (#542).
        found: u64,
    }

    /// A draw's pixels were found there already (`replay`).
    pub fn found_there() {
        STATS.with(|s| s.borrow_mut().found += 1);
    }

    /// Fold an upload's texels into the frame's picture hash: one texel
    /// in 61 and the count (a 1080p frame's planes are hashed in well
    /// under a millisecond).
    pub fn uploaded(texels: &[u32]) {
        STATS.with(|s| {
            let mut s = s.borrow_mut();
            let mut h = s.picture ^ texels.len() as u64;
            for &t in texels.iter().step_by(61) {
                h = (h ^ u64::from(t)).wrapping_mul(0x100_0000_01b3);
            }
            s.picture = h.rotate_left(1);
        });
    }

    thread_local! {
        static STATS: RefCell<Stats> = RefCell::new(Stats::default());
    }

    /// What kind of call a name is (an index into `Stats::us`).
    fn kind(name: &str) -> usize {
        if name.starts_with("glTex") && name.contains("Image") {
            0
        } else if name.starts_with("glDraw") {
            1
        } else if name == "glClear" {
            2
        } else if name.contains("SwapBuffers") || name == "wglSwapLayerBuffers" {
            3
        } else {
            4
        }
    }

    /// Times one call; a swap ends the frame and logs it.
    pub struct Timed {
        name: &'static str,
        kind: usize,
        started: Instant,
    }

    impl Timed {
        pub fn start(name: &str) -> Self {
            let kind = kind(name);
            // Only the swap's name is printed.
            Self { name: if kind == 3 { "SwapBuffers" } else { "" }, kind, started: Instant::now() }
        }
    }

    impl Drop for Timed {
        fn drop(&mut self) {
            let us = self.started.elapsed().as_micros() as u64;
            let line = STATS.with(|s| {
                let mut s = s.borrow_mut();
                s.us[self.kind] += us;
                if self.kind != 3 {
                    return None;
                }
                let now = Instant::now();
                let since = s.last.map_or(0, |l| now.duration_since(l).as_micros() as u64);
                s.frame += 1;
                let line = format!(
                    "[gl frames] {} {}: upload {} us, draw {} us, clear {} us, swap {} us, other {} us; {} us since the last; picture {:016x}{}",
                    self.name,
                    s.frame,
                    s.us[0],
                    s.us[1],
                    s.us[2],
                    s.us[3],
                    s.us[4],
                    since,
                    s.picture,
                    if s.found > 0 { format!("; {} draws found there", s.found) } else { String::new() }
                );
                s.found = 0;
                s.us = [0; 5];
                s.picture = 0;
                s.last = Some(now);
                Some(line)
            });
            // Printed without the process's lock: a line on the bare-metal
            // kernel's serial port takes about 3 ms, and printed with it
            // the trace was most of SwapBuffers' hold of the lock (#202).
            if let Some(line) = line {
                crate::kernel::lock::released(|| eprintln!("{line}"));
            }
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;

        fn picture_of(uploads: &[&[u32]]) -> u64 {
            STATS.with(|s| s.borrow_mut().picture = 0);
            for texels in uploads {
                uploaded(texels);
            }
            STATS.with(|s| s.borrow().picture)
        }

        /// #181: a frame's picture hash tells a picture shown again (VLC
        /// redraws its last one every 80 ms) from a new one.
        #[test]
        fn the_same_uploads_hash_the_same_and_a_changed_one_differently() {
            let y: Vec<u32> = (0..1920 * 4).collect();
            let mut moved = y.clone();
            moved[61 * 7] ^= 1;
            let uv = vec![0x80u32; 960 * 2];
            let shown = picture_of(&[&y, &uv, &uv]);
            assert_ne!(shown, 0);
            assert_eq!(picture_of(&[&y, &uv, &uv]), shown, "the same picture again");
            assert_ne!(picture_of(&[&moved, &uv, &uv]), shown, "a texel it samples changed");
            assert_ne!(picture_of(&[&uv, &y, &uv]), shown, "the planes in another order");
        }
    }
}

/// A string in guest memory, kept for the process's life.
pub(super) fn string(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    if let Some(&va) = ctx.shared.borrow().ext.get::<State>().strings.get(text) {
        return va;
    }
    let va = ctx.shared.borrow_mut().heap.alloc(text.len() as u32 + 1).unwrap_or(0);
    if va != 0 {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        let _ = memory.write_bytes(va, &bytes);
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().strings.insert(text.to_owned(), va);
    va
}

pub const VENDOR: &str = "OTW";
pub const RENDERER: &str = "OTW software rasterizer";
/// A compatibility context's version: OpenGL 2.1 with GLSL 1.20.
pub const VERSION: &str = "2.1.0 OTW";
/// A context made with wglCreateContextAttribsARB for 3.x.
pub const CORE_VERSION: &str = "3.3.0 OTW";
pub const WGL_EXTENSIONS: &str = "WGL_EXT_swap_control WGL_ARB_extensions_string WGL_EXT_extensions_string WGL_ARB_create_context WGL_ARB_create_context_profile WGL_ARB_pixel_format WGL_ARB_multisample";

/// The extensions, one string.
pub fn extensions() -> String {
    super::modern::EXTENSIONS.join(" ")
}

/// A version string a context reports, and its GLSL version's.
fn version_strings(version: (u32, u32)) -> (&'static str, &'static str) {
    match version {
        (3, _) | (4, _) => (CORE_VERSION, "3.30 OTW"),
        (2, 0) => ("2.0.0 OTW", "1.10 OTW"),
        (1, _) => ("1.5.0 OTW", "1.10 OTW"),
        _ => (VERSION, "1.20 OTW"),
    }
}

/// Functions handed out by wglGetProcAddress (the extensions above).
fn extension_function(name: &str) -> bool {
    matches!(
        name,
        "glBlendEquation" | "glBlendEquationEXT" | "glBlendColor" | "glBlendColorEXT" | "glBlendFuncSeparate"
            | "glDrawRangeElements" | "glActiveTexture" | "glActiveTextureARB" | "glClientActiveTexture"
            | "glClientActiveTextureARB" | "glBindTextureEXT" | "glDrawArraysEXT" | "wglSwapIntervalEXT"
            | "wglGetSwapIntervalEXT" | "wglGetExtensionsStringARB" | "wglGetExtensionsStringEXT"
            | "wglCreateContextAttribsARB" | "wglChoosePixelFormatARB" | "wglGetPixelFormatAttribivARB"
            | "wglGetPixelFormatAttribfvARB"
    ) || super::modern::known(name)
}

/// Perform a call. `raw` holds the arguments as the caller passed them
/// (32-bit stack slots, or x64 arguments).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, raw: &[u64], x64: bool) -> Option<ApiOutcome> {
    let sig = signature(name)?;
    let count = if x64 { sig.len() } else { slots(sig) };
    let args = Args::read(sig, raw, x64, memory);
    if trace() {
        eprintln!("[gl] {name} {:?}", args.0);
    }
    let _timed = frames::trace().then(|| frames::Timed::start(name));
    // A clear left pending is done before anything else sees the window's
    // pixels (#542).
    let class = super::replay::class(name);
    if matches!(class, super::replay::Class::Reads | super::replay::Class::Other) {
        with_current(ctx, memory.current_thread(), |c, _| c.replay_before(class));
    }
    let value = match wgl(ctx, memory, name, &args) {
        Some(value) => value,
        None if name.starts_with("glu") => {
            let values: Vec<f64> = args
                .0
                .iter()
                .map(|v| match v {
                    Value::Int(i) => *i as f64,
                    Value::Float(f) => *f as f64,
                    Value::Double(d) => *d,
                })
                .collect();
            super::glu::call(ctx, memory, name, &values)
        }
        None => gl_call(ctx, memory, name, &args),
    };
    Some(if x64 { ApiOutcome::wide(value, count) } else { ApiOutcome::new(value as u32, count) })
}

/// The WGL and pixel-format functions.
fn wgl(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> Option<u64> {
    let thread = memory.current_thread();
    Some(match name {
        "ChoosePixelFormat" | "wglChoosePixelFormat" => {
            let flags = memory.read_u32(a.u(1) + 4).unwrap_or(0);
            if flags & PFD_DOUBLEBUFFER != 0 || flags & PFD_DOUBLEBUFFER_DONTCARE != 0 {
                1
            } else {
                2
            }
        }
        "DescribePixelFormat" | "wglDescribePixelFormat" => {
            let (format, size, out) = (a.u(1), a.u(2), a.u(3));
            if out != 0 && (1..=FORMATS).contains(&format) {
                let d = describe(format);
                let _ = memory.write_bytes(out, &d[..(size as usize).min(40)]);
            }
            u64::from(FORMATS)
        }
        "GetPixelFormat" | "wglGetPixelFormat" => {
            let key = format_key(ctx, a.u(0));
            u64::from(ctx.shared.borrow().ext.get::<State>().formats.get(&key).copied().unwrap_or(0))
        }
        "SetPixelFormat" | "wglSetPixelFormat" => {
            let format = a.u(1);
            if !(1..=FORMATS).contains(&format) {
                ctx.shared.borrow_mut().last_error = 2000; // ERROR_INVALID_PIXEL_FORMAT
                return Some(0);
            }
            let key = format_key(ctx, a.u(0));
            let mut shared = ctx.shared.borrow_mut();
            // A window's format is set once.
            match shared.ext.get_mut::<State>().formats.get(&key) {
                Some(&set) if set != format => 0,
                _ => {
                    shared.ext.get_mut::<State>().formats.insert(key, format);
                    1
                }
            }
        }
        "wglCreateContextAttribsARB" => {
            // Attributes: WGL_CONTEXT_MAJOR/MINOR_VERSION_ARB,
            // WGL_CONTEXT_PROFILE_MASK_ARB (core 1, compatibility 2).
            let (hdc, attribs) = (a.u(0), a.u(2));
            let (mut major, mut minor, mut profile) = (1u32, 0u32, 1u32);
            let mut at = attribs;
            while attribs != 0 {
                let key = memory.read_u32(at).unwrap_or(0);
                if key == 0 {
                    break;
                }
                let value = memory.read_u32(at + 4).unwrap_or(0);
                match key {
                    0x2091 => major = value,
                    0x2092 => minor = value,
                    0x9126 => profile = value,
                    _ => {}
                }
                at += 8;
            }
            // Up to 3.3 (and 4.x asked for is not there).
            if (major, minor) > (3, 3) {
                ctx.shared.borrow_mut().last_error = 0x2095; // ERROR_INVALID_VERSION_ARB
                return Some(0);
            }
            let handle = create_context(ctx, hdc);
            if handle != 0 {
                let mut shared = ctx.shared.borrow_mut();
                if a.u(1) != 0 {
                    shared.ext.get_mut::<State>().share(a.u(1), handle);
                }
                if let Some((c, _)) = shared.ext.get_mut::<State>().contexts.get_mut(&handle) {
                    if major >= 3 {
                        c.version = (3, 3);
                        c.core = profile & 1 != 0 && (major, minor) >= (3, 2);
                    } else {
                        c.version = (2, 1);
                    }
                }
            }
            u64::from(handle)
        }
        "wglChoosePixelFormatARB" => {
            // By WGL_DOUBLE_BUFFER_ARB, WGL_SAMPLE_BUFFERS_ARB and
            // WGL_SAMPLES_ARB (`choose_formats`); the rest every format
            // has.
            let (attribs, max, out, count) = (a.u(1), a.u(3), a.u(4), a.u(5));
            let (mut double, mut sample_buffers, mut samples) = (true, 0, 0);
            let mut at = attribs;
            while attribs != 0 {
                let key = memory.read_u32(at).unwrap_or(0);
                if key == 0 {
                    break;
                }
                let value = memory.read_u32(at + 4).unwrap_or(0);
                match key {
                    0x2011 => double = value != 0,
                    0x2041 => sample_buffers = value,
                    0x2042 => samples = value,
                    _ => {}
                }
                at += 8;
            }
            let formats = choose_formats(double, sample_buffers, samples);
            if out != 0 {
                for (i, &f) in formats.iter().take(max as usize).enumerate() {
                    let _ = memory.write_u32(out + 4 * i as u32, f);
                }
            }
            if count != 0 {
                let _ = memory.write_u32(count, formats.len().min(max as usize) as u32);
            }
            1
        }
        "wglGetPixelFormatAttribivARB" | "wglGetPixelFormatAttribfvARB" => {
            let (format, n, keys, out) = (a.u(1), a.u(3), a.u(4), a.u(5));
            for i in 0..n.min(256) {
                let key = memory.read_u32(keys + 4 * i).unwrap_or(0);
                let value = pixel_format_attrib(format, key);
                let bits = if name.ends_with("fvARB") { (value as f32).to_bits() } else { value };
                let _ = memory.write_u32(out + 4 * i, bits);
            }
            1
        }
        "wglCreateContext" | "wglCreateLayerContext" => u64::from(create_context(ctx, a.u(0))),
        "wglDeleteContext" => {
            let mut shared = ctx.shared.borrow_mut();
            shared.ext.get_mut::<State>().unshare(a.u(0));
            let removed = shared.ext.get_mut::<State>().contexts.remove(&a.u(0)).is_some();
            shared.ext.get_mut::<State>().current.retain(|_, (context, _)| *context != a.u(0));
            u64::from(removed)
        }
        "wglMakeCurrent" => {
            let (hdc, context) = (a.u(0), a.u(1));
            if context == 0 {
                ctx.shared.borrow_mut().ext.get_mut::<State>().current.remove(&thread);
                return Some(1);
            }
            let size = window_size(ctx, hdc);
            let mut shared = ctx.shared.borrow_mut();
            let Some((c, _)) = shared.ext.get_mut::<State>().contexts.get_mut(&context) else {
                shared.last_error = 2004; // ERROR_INVALID_HANDLE... ERROR_INVALID_OPERATION
                return Some(0);
            };
            if let Some((w, h)) = size {
                c.resize(w, h);
            }
            shared.ext.get_mut::<State>().current.insert(thread, (context, hdc));
            1
        }
        "wglGetCurrentContext" => u64::from(ctx.shared.borrow().ext.get::<State>().current.get(&thread).map_or(0, |c| c.0)),
        "wglGetCurrentDC" => u64::from(ctx.shared.borrow().ext.get::<State>().current.get(&thread).map_or(0, |c| c.1)),
        "wglShareLists" => u64::from(ctx.shared.borrow_mut().ext.get_mut::<State>().share(a.u(0), a.u(1))),
        "wglCopyContext" | "wglRealizeLayerPalette" => 1,
        "wglGetProcAddress" => {
            let text = String::from_utf8_lossy(&crate::win32::read_cstr(memory, a.u(0))).into_owned();
            let known = signature(&text).is_some() && (extension_function(&text) || text.starts_with("gl"));
            if trace() {
                eprintln!("[gl] wglGetProcAddress({text}): {known}");
            }
            if !known {
                return Some(0);
            }
            u64::from(crate::win32::kernel32::dynamic_thunk(ctx, "opengl32.dll", &text).unwrap_or(0))
        }
        "wglSwapIntervalEXT" => {
            with_current(ctx, thread, |_, client| client.swap_interval = a.u(0));
            1
        }
        "wglGetSwapIntervalEXT" => u64::from(with_current(ctx, thread, |_, client| client.swap_interval).unwrap_or(1)),
        "wglGetExtensionsStringARB" | "wglGetExtensionsStringEXT" => u64::from(string(ctx, memory, WGL_EXTENSIONS)),
        "SwapBuffers" | "wglSwapBuffers" | "wglSwapLayerBuffers" => u64::from(present(ctx, memory, a.u(0), thread)),
        "wglUseFontBitmapsA" | "wglUseFontBitmapsW" => u64::from(use_font_bitmaps(ctx, thread, a.u(0), a.u(1), a.u(2), a.u(3))),
        "wglUseFontOutlinesA" | "wglUseFontOutlinesW" => {
            // Display lists of nothing: the text is left out.
            0
        }
        "wglDescribeLayerPlane" | "wglGetLayerPaletteEntries" | "wglSetLayerPaletteEntries" => 0,
        _ => return None,
    })
}

/// wglUseFontBitmaps: display lists `base + i` drawing glyph `first + i`
/// of the DC's font with glBitmap.
fn use_font_bitmaps(ctx: &ApiContext, thread: u32, hdc: u32, first: u32, count: u32, base: u32) -> bool {
    let Some((font, _)) = crate::win32::ttfont::dc_font(ctx, hdc) else { return false };
    let mut bitmaps = Vec::new();
    for code in first..first.saturating_add(count.min(65536)) {
        bitmaps.push(glyph_bitmap(&font, code));
    }
    with_current(ctx, thread, |c, _| {
        for (i, bitmap) in bitmaps.into_iter().enumerate() {
            c.new_list(base + i as u32, false);
            c.command(Cmd::Bitmap(bitmap));
            c.end_list();
        }
    })
    .is_some()
}

/// A glyph as glBitmap draws it: GGO_BITMAP's rows (top first, DWORD
/// aligned) turned bottom first, placed by the glyph's origin.
pub(super) fn glyph_bitmap(font: &crate::win32::ttfont::Font, code: u32) -> super::pixels::Bitmap {
    let metrics = font.glyph_metrics(font.glyph(code), None, true);
    let advance = (metrics.increment.0 as f32, metrics.increment.1 as f32);
    if metrics.empty {
        return super::pixels::Bitmap { width: 0, height: 0, origin: (0.0, 0.0), advance, bits: Vec::new() };
    }
    let (w, h) = metrics.black;
    let raw = metrics.bitmap(1); // GGO_BITMAP
    let pitch = w.div_ceil(32) * 4;
    let stride = w.div_ceil(8);
    let mut bits = Vec::with_capacity((stride * h) as usize);
    for row in (0..h).rev() {
        let at = (row * pitch) as usize;
        bits.extend((0..stride as usize).map(|i| raw.get(at + i).copied().unwrap_or(0)));
    }
    super::pixels::Bitmap {
        width: w,
        height: h,
        origin: (-metrics.origin.0 as f32, h as f32 - metrics.origin.1 as f32),
        advance,
        bits,
    }
}

/// A new context for `hdc`'s pixel format: its handle (0 without a
/// format).
fn create_context(ctx: &ApiContext, hdc: u32) -> u32 {
    let key = format_key(ctx, hdc);
    let format = ctx.shared.borrow().ext.get::<State>().formats.get(&key).copied();
    let Some(format) = format else {
        ctx.shared.borrow_mut().last_error = 2000;
        return 0;
    };
    let (w, h) = window_size(ctx, hdc).unwrap_or((1, 1));
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    state.next_context += 1;
    let handle = 0x0001_0000 + state.next_context;
    let client = Client {
        next_list: 1,
        next_texture: 1,
        single_buffered: format == 2,
        ..Client::default()
    };
    let mut context = Context::new(w, h);
    context.set_window_samples(format_samples(format));
    state.contexts.insert(handle, (context, client));
    handle
}

/// A WGL_ARB_pixel_format attribute of format 1 (double-buffered) or 2.
fn pixel_format_attrib(format: u32, key: u32) -> u32 {
    match key {
        0x2000 => FORMATS,                // WGL_NUMBER_PIXEL_FORMATS_ARB
        0x2001 | 0x2010 | 0x2003 => 1,    // DRAW_TO_WINDOW, SUPPORT_OPENGL, ACCELERATION below
        0x2011 => u32::from(format != 2), // WGL_DOUBLE_BUFFER_ARB
        0x2013 => 0x202B,                 // WGL_PIXEL_TYPE_ARB: TYPE_RGBA
        0x2014 => 32,                     // WGL_COLOR_BITS_ARB
        0x2015 | 0x2017 | 0x2019 | 0x201B => 8, // RED/GREEN/BLUE/ALPHA_BITS
        0x2016 => 16,                     // RED_SHIFT
        0x2018 => 8,                      // GREEN_SHIFT
        0x201A => 0,                      // BLUE_SHIFT
        0x201C => 24,                     // ALPHA_SHIFT
        0x2022 => 24,                     // WGL_DEPTH_BITS_ARB
        0x2023 => 8,                      // WGL_STENCIL_BITS_ARB
        0x2008 => 0x2027,                 // WGL_ACCELERATION_ARB: FULL
        0x2007 => 0x2028,                 // WGL_SWAP_METHOD_ARB: EXCHANGE
        0x2041 => u32::from(format_samples(format) > 1), // WGL_SAMPLE_BUFFERS_ARB
        0x2042 => format_samples(format) * u32::from(format_samples(format) > 1), // WGL_SAMPLES_ARB
        _ => 0,
    }
}

/// Show the current context's picture in the DC's window.
fn present(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, thread: u32) -> bool {
    let size = window_size(ctx, hdc);
    // The framebuffer is lent to the window's DC, not copied (8 MB a
    // 1080p frame, #164): taken out of the context and put back. While
    // it is out (a big frame is copied without the process's lock, #214)
    // a draw or a swap of the context on another thread finds no
    // framebuffer, as while another thread draws (`Pass`).
    let (handle, width, height, color, lent) = {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<State>();
        // The context current on this thread, or else one current on
        // another thread for this DC.
        let handle = state.current.get(&thread).map(|c| c.0).or_else(|| state.current.values().find(|c| c.1 == hdc).map(|c| c.0));
        let Some(handle) = handle else { return false };
        let Some((context, _)) = state.contexts.get_mut(&handle) else { return false };
        // The picture the program asked for: a clear left pending done.
        context.replay_materialize();
        let Context { window_framebuffer, window_samples_kept, sample_buffers, width, height, color: own, .. } = context;
        let (width, height, color, samples) = match window_framebuffer {
            Some((w, h, color, _)) => (*w, *h, color, window_samples_kept),
            None => (*width, *height, own, sample_buffers),
        };
        // Another thread's draw has the framebuffer (`Pass`): nothing to
        // show yet.
        if color.len() != (width * height) as usize || color.is_empty() {
            return false;
        }
        // A multisample window shows its samples resolved (a copy).
        match samples.as_deref() {
            Some(samples) => (handle, width, height, super::framebuffer::resolve(color, samples), false),
            None => (handle, width, height, core::mem::take(color), true),
        }
    };
    // A big frame (a video's) is shown as the window's layer, copied
    // without the process's lock (#214); a smaller one into the surface.
    let drawn = crate::win32::gdi::present_layer(ctx, memory, hdc, width as i32, height as i32, &color)
        .unwrap_or_else(|| crate::win32::gdi::draw_frame(ctx, memory, hdc, width as i32, height as i32, &color));
    let mut shared = ctx.shared.borrow_mut();
    if let Some((context, _)) = shared.ext.get_mut::<State>().contexts.get_mut(&handle) {
        let slot = match &mut context.window_framebuffer {
            Some((w, h, slot, _)) if (*w, *h) == (width, height) => Some(slot),
            Some(_) => None,
            None if (context.width, context.height) == (width, height) => Some(&mut context.color),
            None => None,
        };
        if let Some(slot) = slot.filter(|s| lent && s.is_empty()) {
            *slot = color;
        }
        if let Some((w, h)) = size {
            context.resize(w, h);
        }
    }
    drawn
}

/// A colour component as glGetIntegerv and glGetMaterialiv give it:
/// [-1, 1] mapped linearly onto the whole integer range.
fn colour_to_int(v: f64) -> i32 {
    (v.clamp(-1.0, 1.0) * f64::from(i32::MAX)).round() as i32
}

/// How a glGet...v function gives its values: 'd' doubles, 'f' floats,
/// 'i' integers (by its name's ending).
fn value_kind(name: &str) -> char {
    if name.ends_with("dv") {
        'd'
    } else if name.ends_with("fv") {
        'f'
    } else {
        'i'
    }
}

/// Values written at `out` as `kind` (`value_kind`) gives them: as
/// integers a colour (`colour`) maps [-1, 1] onto the whole range
/// (`colour_to_int`), anything else rounds to the nearest.
pub(super) fn write_values(memory: &mut dyn GuestMemory, out: u32, values: &[f64], kind: char, colour: bool) {
    for (i, v) in values.iter().enumerate() {
        let i = i as u32;
        let _ = match kind {
            'd' => memory.write_u64(out + i * 8, v.to_bits()),
            'f' => memory.write_u32(out + i * 4, (*v as f32).to_bits()),
            _ if colour => memory.write_u32(out + i * 4, colour_to_int(*v) as u32),
            _ => memory.write_u32(out + i * 4, v.round() as i32 as u32),
        };
    }
}

/// The glGet state that is a colour (glGetIntegerv maps it as one):
/// GL_CURRENT_COLOR, GL_LIGHT_MODEL_AMBIENT, GL_FOG_COLOR,
/// GL_ACCUM_CLEAR_VALUE, GL_COLOR_CLEAR_VALUE and GL_BLEND_COLOR.
fn colour_state(pname: u32) -> bool {
    matches!(pname, 0x0B00 | 0x0B53 | 0x0B66 | 0x0B80 | 0x0C22 | 0x8005)
}

/// GL queries' values (glGet*), as doubles.
fn get_values(context: &Context, client: &Client, pname: u32) -> Option<Vec<f64>> {
    if let Some(values) = super::modern::get_values(context, pname) {
        return Some(values);
    }
    let b = |on: bool| vec![f64::from(u8::from(on))];
    let matrix = |m: &gl::Matrix| m.iter().map(|&v| v as f64).collect::<Vec<f64>>();
    Some(match pname {
        0x0BA2 => context.viewport.iter().map(|&v| v as f64).collect(), // GL_VIEWPORT
        0x0C10 => context.scissor.iter().map(|&v| v as f64).collect(), // GL_SCISSOR_BOX
        0x0D33 => vec![f64::from(super::proxy::MAX_TEXTURE_SIZE)],     // GL_MAX_TEXTURE_SIZE
        0x0D3A => vec![16384.0, 16384.0],                              // GL_MAX_VIEWPORT_DIMS
        0x0D31 => vec![8.0],                                           // GL_MAX_LIGHTS
        0x0D32 => vec![super::clip::MAX_CLIP_PLANES as f64],          // GL_MAX_CLIP_PLANES
        0x0D36 => vec![32.0],                                          // GL_MAX_MODELVIEW_STACK_DEPTH
        0x0D38 => vec![4.0],                                           // GL_MAX_PROJECTION_STACK_DEPTH
        0x0D39 => vec![4.0],                                           // GL_MAX_TEXTURE_STACK_DEPTH
        0x0D35 => vec![16.0],                                          // GL_MAX_ATTRIB_STACK_DEPTH
        0x0BB0 => vec![context.attrib_stack.len() as f64],                  // GL_ATTRIB_STACK_DEPTH
        0x0BB1 => vec![client.client_attribs.len() as f64],            // GL_CLIENT_ATTRIB_STACK_DEPTH
        0x0B31 => vec![64.0],                                          // GL_MAX_LIST_NESTING
        0x0D30 => vec![32.0],                                          // GL_MAX_EVAL_ORDER
        0x0DD0 => vec![f64::from(context.map_grid.one.1), f64::from(context.map_grid.one.2)], // GL_MAP1_GRID_DOMAIN
        0x0DD1 => vec![f64::from(context.map_grid.one.0)],             // GL_MAP1_GRID_SEGMENTS
        0x0DD2 => context.map_grid.two.iter().flat_map(|g| [f64::from(g.1), f64::from(g.2)]).collect(), // GL_MAP2_GRID_DOMAIN
        0x0DD3 => context.map_grid.two.iter().map(|g| f64::from(g.0)).collect(), // GL_MAP2_GRID_SEGMENTS
        0x84E1 => vec![f64::from(0x84C0 + client.client_active)],       // GL_CLIENT_ACTIVE_TEXTURE
        0x0D58..=0x0D5B => vec![16.0],                                 // GL_ACCUM_*_BITS
        0x0B80 => context.clear_accum.iter().map(|&v| v as f64).collect(), // GL_ACCUM_CLEAR_VALUE
        0x0B91 => vec![context.clear_stencil as f64],                  // GL_STENCIL_CLEAR_VALUE
        0x0B92 => vec![context.stencil_state.func[0] as f64],          // GL_STENCIL_FUNC
        0x0B93 => vec![context.stencil_state.value_mask[0] as f64],    // GL_STENCIL_VALUE_MASK
        0x0B94..=0x0B96 => vec![context.stencil_state.ops[0][(pname - 0x0B94) as usize] as f64],
        0x0B97 => vec![context.stencil_state.reference[0] as f64],     // GL_STENCIL_REF
        0x0B98 => vec![context.stencil_state.write_mask[0] as f64],    // GL_STENCIL_WRITEMASK
        0x8800 => vec![context.stencil_state.func[1] as f64],          // GL_STENCIL_BACK_FUNC
        0x8801..=0x8803 => vec![context.stencil_state.ops[1][(pname - 0x8801) as usize] as f64],
        0x8CA3 => vec![context.stencil_state.reference[1] as f64],     // GL_STENCIL_BACK_REF
        0x8CA4 => vec![context.stencil_state.value_mask[1] as f64],
        0x8CA5 => vec![context.stencil_state.write_mask[1] as f64],
        0x0B61..=0x0B66 | 0x8450 => context.fog.get(pname)?.iter().map(|&v| v as f64).collect(),
        0x0BF0 => vec![context.logic_op as f64],                       // GL_LOGIC_OP_MODE
        0x0B25 => vec![context.line_stipple.1 as f64],                 // GL_LINE_STIPPLE_PATTERN
        0x0B26 => vec![context.line_stipple.0 as f64],                 // GL_LINE_STIPPLE_REPEAT
        0x0D16 => vec![context.pixel_zoom.0 as f64],                   // GL_ZOOM_X
        0x0D17 => vec![context.pixel_zoom.1 as f64],                   // GL_ZOOM_Y
        0x0C01 => vec![context.window_draw_buffers.first().copied().unwrap_or(0) as f64], // GL_DRAW_BUFFER
        0x0C02 => vec![context.window_read_buffer as f64],             // GL_READ_BUFFER
        0x8068 => vec![context.bound_to(0x0DE0) as f64],               // GL_TEXTURE_BINDING_1D
        0x806A => vec![context.bound_to(0x806F) as f64],               // GL_TEXTURE_BINDING_3D
        0x8514 => vec![context.bound_to(0x8513) as f64],               // GL_TEXTURE_BINDING_CUBE_MAP
        0x84F6 => vec![context.bound_to(0x84F5) as f64],               // GL_TEXTURE_BINDING_RECTANGLE
        0x8C1C => vec![context.bound_to(0x8C18) as f64],               // GL_TEXTURE_BINDING_1D_ARRAY
        0x8C1D => vec![context.bound_to(0x8C1A) as f64],               // GL_TEXTURE_BINDING_2D_ARRAY
        0x8919 => vec![context.unit_samplers[context.active_texture as usize & 15] as f64], // GL_SAMPLER_BINDING
        0x8871 => vec![8.0],                                           // GL_MAX_TEXTURE_COORDS
        0x0D52..=0x0D55 => vec![8.0],                                  // GL_RED/GREEN/BLUE/ALPHA_BITS
        0x0D56 => vec![24.0],                                          // GL_DEPTH_BITS
        0x0D57 => vec![8.0],                                           // GL_STENCIL_BITS
        0x0C32 => b(!client.single_buffered),                          // GL_DOUBLEBUFFER
        0x0C33 => b(false),                                            // GL_STEREO
        0x0C31 => b(true),                                             // GL_RGBA_MODE
        0x0BA0 => vec![context.matrix_mode as f64],                    // GL_MATRIX_MODE
        0x0BA6 => matrix(context.modelview.last()?),                   // GL_MODELVIEW_MATRIX
        0x0BA7 => matrix(context.projection.last()?),                  // GL_PROJECTION_MATRIX
        0x0BA8 => matrix(context.texture_matrix.last()?),              // GL_TEXTURE_MATRIX
        0x0BA3 => vec![context.modelview.len() as f64],                // GL_MODELVIEW_STACK_DEPTH
        0x0BA4 => vec![context.projection.len() as f64],               // GL_PROJECTION_STACK_DEPTH
        0x0C22 => context.clear_color.iter().map(|&v| v as f64).collect(), // GL_COLOR_CLEAR_VALUE
        0x0B73 => vec![context.clear_depth as f64],                    // GL_DEPTH_CLEAR_VALUE
        0x0B72 => b(context.depth_mask),                               // GL_DEPTH_WRITEMASK
        0x0B70 => vec![context.depth_range.0 as f64, context.depth_range.1 as f64], // GL_DEPTH_RANGE
        0x0B00 => context.current.color.iter().map(|&v| v as f64).collect(), // GL_CURRENT_COLOR
        0x8069 => vec![context.bound_texture as f64],                  // GL_TEXTURE_BINDING_2D
        0x0CF0..=0x0CF5 | 0x0D00..=0x0D05 | 0x806B..=0x806E => {
            // GL_UNPACK_* and GL_PACK_*.
            let (unpack, name) = super::packing::store_mode(pname)?;
            vec![if unpack { client.unpack } else { client.pack }.get_pack(name)?]
        }
        0x0B11 => vec![context.point_size as f64],                     // GL_POINT_SIZE
        0x0B45 => vec![context.cull_mode as f64],                      // GL_CULL_FACE_MODE
        0x0B46 => vec![context.front_face as f64],                     // GL_FRONT_FACE
        0x0B52 => b(context.light_two_side),                           // GL_LIGHT_MODEL_TWO_SIDE
        0x0B53 => context.light_model_ambient.iter().map(|&v| f64::from(v)).collect(), // GL_LIGHT_MODEL_AMBIENT
        0x0B54 => vec![if context.shade_flat { 0x1D00 as f64 } else { 0x1D01 as f64 }], // GL_SHADE_MODEL
        0x0B32 => vec![context.list_base as f64],                     // GL_LIST_BASE
        0x0C40 => vec![context.picking.mode as f64],                   // GL_RENDER_MODE
        0x0CB0..=0x0CB9 => vec![context.pixel_maps.maps[(pname - 0x0CB0) as usize].len() as f64], // GL_PIXEL_MAP_*_SIZE
        0x0D34 => vec![super::pixels::MAX_PIXEL_MAP as f64],          // GL_MAX_PIXEL_MAP_TABLE
        0x0D10 => b(context.pixel_maps.map_color),                     // GL_MAP_COLOR
        0x0D11 => b(context.pixel_maps.map_stencil),                   // GL_MAP_STENCIL
        0x0D12 => vec![context.pixel_maps.index_shift as f64],         // GL_INDEX_SHIFT
        0x0D13 => vec![context.pixel_maps.index_offset as f64],        // GL_INDEX_OFFSET
        0x0D1E => vec![context.pixel_maps.depth_scale as f64],         // GL_DEPTH_SCALE
        0x0D1F => vec![context.pixel_maps.depth_bias as f64],          // GL_DEPTH_BIAS
        0x0D14 | 0x0D18 | 0x0D1A | 0x0D1C => vec![context.pixel_scale[[0x0D14, 0x0D18, 0x0D1A, 0x0D1C].iter().position(|&p| p == pname)?] as f64],
        0x0D15 | 0x0D19 | 0x0D1B | 0x0D1D => vec![context.pixel_bias[[0x0D15, 0x0D19, 0x0D1B, 0x0D1D].iter().position(|&p| p == pname)?] as f64],
        0x0D70 => vec![context.picking.names.len() as f64],            // GL_NAME_STACK_DEPTH
        0x0D37 => vec![super::select::MAX_NAMES as f64],               // GL_MAX_NAME_STACK_DEPTH
        0x0DF4 => vec![context.picking.select_size as f64],            // GL_SELECTION_BUFFER_SIZE
        0x0DF1 => vec![context.picking.feedback_size as f64],          // GL_FEEDBACK_BUFFER_SIZE
        0x0DF2 => vec![context.picking.feedback_type as f64],          // GL_FEEDBACK_BUFFER_TYPE
        0x0BE2 | 0x0B71 | 0x0B44 | 0x0B50 | 0x0DE1 | 0x0BC0 | 0x0C11 | 0x0B57 | 0x0BA1 | 0x0B90 | 0x0B60 | 0x0B24 | 0x0B42 | 0x0BF2
        | 0x0C60..=0x0C63 | 0x0DE0 | 0x806F | 0x8513 | 0x84F5 | gl::GL_VERTEX_PROGRAM_POINT_SIZE | gl::GL_VERTEX_PROGRAM_TWO_SIDE => b(context.is_enabled(pname)),
        _ => return None,
    })
}

/// Call `f` with the thread's current context, if any.
/// For tests: `context` made current on `thread` (on no DC).
#[cfg(test)]
pub(super) fn make_current(ctx: &ApiContext, thread: u32, context: Context) {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    state.next_context += 1;
    let handle = 0x0001_0000 + state.next_context;
    state.contexts.insert(handle, (context, Client::default()));
    state.current.insert(thread, (handle, 0));
}

pub(super) fn with_current<R>(ctx: &ApiContext, thread: u32, f: impl FnOnce(&mut Context, &mut Client) -> R) -> Option<R> {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    let handle = state.current.get(&thread)?.0;
    state.share_into(handle);
    let (context, client) = state.contexts.get_mut(&handle)?;
    Some(f(context, client))
}

/// The DC the thread's context draws into.
fn current_dc(ctx: &ApiContext, thread: u32) -> Option<u32> {
    ctx.shared.borrow().ext.get::<State>().current.get(&thread).map(|c| c.1)
}

/// Read `count` values of `kind` at `at`.
fn read_values(memory: &mut dyn GuestMemory, at: u32, kind: u32, count: usize, normalize: bool) -> Vec<f32> {
    let size = type_size(kind);
    (0..count).map(|i| read_component(memory, at + i as u32 * size, kind, normalize)).collect()
}

fn matrix_at(memory: &mut dyn GuestMemory, at: u32, double: bool) -> gl::Matrix {
    let values = read_values(memory, at, if double { GL_DOUBLE } else { GL_FLOAT }, 16, false);
    let mut m = [0.0; 16];
    m.copy_from_slice(&values[..16]);
    m
}

/// Components a glLight/glMaterial/glTexEnv... parameter has.
fn param_count(pname: u32) -> usize {
    match pname {
        gl::GL_AMBIENT | gl::GL_DIFFUSE | gl::GL_SPECULAR | gl::GL_POSITION | gl::GL_EMISSION
        | gl::GL_AMBIENT_AND_DIFFUSE | gl::GL_LIGHT_MODEL_AMBIENT | gl::GL_TEXTURE_ENV_COLOR
        | gl::GL_TEXTURE_BORDER_COLOR | 0x0B66 /* GL_FOG_COLOR */ => 4,
        gl::GL_SPOT_DIRECTION | gl::GL_COLOR_INDEXES => 3,
        _ => 1,
    }
}

const GL_PIXEL_PACK_BUFFER: u32 = 0x88EB;
const GL_PIXEL_UNPACK_BUFFER: u32 = 0x88EC;

/// The buffer object bound to GL_PIXEL_UNPACK_BUFFER (`unpack`) or
/// GL_PIXEL_PACK_BUFFER; 0: none, pixels are in client memory.
pub(super) fn pixel_buffer(c: &Context, unpack: bool) -> u32 {
    c.other_buffers.get(&if unpack { GL_PIXEL_UNPACK_BUFFER } else { GL_PIXEL_PACK_BUFFER }).copied().unwrap_or(0)
}

/// Whether `span` bytes at `offset` of pixel buffer `buffer` may be
/// read or written (OpenGL 2.1 sections 3.6.1 and 4.3.2, the errors of
/// ARB_pixel_buffer_object): GL_INVALID_OPERATION while it is mapped
/// (section 2.9; Mesa's "PBO is mapped"), when the span passes the end
/// of its data, or when the offset is not a multiple of `unit`, the
/// type's size in table 3.5 (None: data in bytes, glBitmap's,
/// glPolygonStipple's and compressed images', which have no such rule).
pub(super) fn check_pixel_buffer(c: &Context, buffer: u32, offset: u32, span: usize, unit: Option<usize>) -> Result<(), u32> {
    let Some(b) = c.objects.buffers.get(&buffer) else { return Err(gl::GL_INVALID_OPERATION) };
    let misaligned = unit.is_some_and(|u| u > 1 && offset as usize % u != 0);
    if b.mapped.is_some() || misaligned || offset as usize + span > b.data.len() {
        return Err(gl::GL_INVALID_OPERATION);
    }
    Ok(())
}

/// The size table 3.5 gives `kind` for a pixel buffer's offset rule
/// (None: GL_BITMAP, in bytes).
pub(super) fn pixel_unit(kind: u32) -> Option<usize> {
    super::packing::element_size(kind).filter(|&s| s > 0).map(|s| s as usize)
}

/// `len` bytes an unpack reads at `at`: from the bound
/// GL_PIXEL_UNPACK_BUFFER, `at` an offset into it (section 3.6.1: a
/// null pointer is offset 0 there), else from memory (None: a null
/// pointer or memory that cannot be read, no data). Err: the pixel
/// buffer's error (`check_pixel_buffer`); the call then does nothing.
pub(super) fn unpack_raw(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, at: u32, len: usize, unit: Option<usize>) -> Result<Option<Vec<u8>>, u32> {
    let from_buffer = with_current(ctx, thread, |c, _| -> Result<Option<Vec<u8>>, u32> {
        let b = pixel_buffer(c, true);
        if b == 0 {
            return Ok(None);
        }
        check_pixel_buffer(c, b, at, len, unit)?;
        Ok(c.objects.buffers.get(&b).map(|buffer| buffer.data[at as usize..at as usize + len].to_vec()))
    })
    .unwrap_or(Ok(None))?;
    if from_buffer.is_some() {
        return Ok(from_buffer);
    }
    if at == 0 {
        return Ok(None);
    }
    Ok(if len == 0 { Some(Vec::new()) } else { memory.read_bytes(at, len) })
}

/// The bytes `unpack` reads at `pixels` (`unpack_raw` of its span), in
/// the machine's byte order (GL_UNPACK_SWAP_BYTES).
pub(super) fn unpack_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, unpack: &super::packing::Unpack, pixels: u32) -> Result<Option<Vec<u8>>, u32> {
    let mut bytes = unpack_raw(ctx, memory, thread, pixels, unpack.span(), pixel_unit(unpack.kind))?;
    if let Some(bytes) = bytes.as_mut() {
        unpack.prepare(bytes);
    }
    Ok(bytes)
}

/// The unpack modes of the thread's context (the defaults without one).
pub(super) fn unpack_store(ctx: &ApiContext, thread: u32) -> super::packing::PixelStore {
    with_current(ctx, thread, |_, client| client.unpack).unwrap_or_default()
}

/// Texels of `unpack` in client memory at `at` (never a pixel buffer:
/// GLU's own reads), in OpenGL's order as 0xAARRGGBB.
pub(super) fn read_texels(memory: &mut dyn GuestMemory, at: u32, unpack: &super::packing::Unpack, internal: u32) -> Vec<u32> {
    let mut bytes = (at != 0).then(|| memory.read_bytes(at, unpack.span())).flatten();
    if let Some(bytes) = bytes.as_mut() {
        unpack.prepare(bytes);
    }
    texels_of(bytes.as_deref(), unpack, internal)
}

/// Uploads of at least this many bytes are read and converted without the
/// process's lock (`unpack_texels`); for less, giving the lock up and
/// taking it back costs more than it saves.
const UNLOCKED_UPLOAD_BYTES: usize = 64 * 1024;

/// The texels an upload (glTexImage, glTexSubImage, glDrawPixels) reads
/// at `pixels` under the unpack modes, from a pixel buffer when one is
/// bound. `unlocked`: a large one from memory is read and converted
/// without the process's lock where the memory can be read so
/// (`GuestMemory::read_bytes_unlocked`): a video's frame is three planes
/// of a 1080p picture, 1.5 ms of vlc.exe's lock each, every 33 ms, while
/// its decoder threads waited for the lock to allocate their next picture
/// (#202). The program's pixels are its own memory: another of its
/// threads changing them meanwhile is a race in the program, as on
/// Windows.
#[allow(clippy::too_many_arguments)]
pub(super) fn unpack_texels(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, pixels: u32, unpack: &super::packing::Unpack, internal: u32, unlocked: bool) -> Result<Vec<u32>, u32> {
    if too_many_texels(unpack.size) {
        return Err(gl::GL_OUT_OF_MEMORY);
    }
    let span = unpack.span();
    let buffer = with_current(ctx, thread, |c, _| pixel_buffer(c, true)).unwrap_or(0);
    if unlocked && buffer == 0 && pixels != 0 && span >= UNLOCKED_UPLOAD_BYTES {
        let converted = crate::win32::slow::rendering(ctx, || {
            let mut bytes = memory.read_bytes_unlocked(pixels, span)?;
            unpack.prepare(&mut bytes);
            Some(texels_of(Some(&bytes), unpack, internal))
        });
        if let Some(texels) = converted {
            return Ok(texels);
        }
    }
    let bytes = unpack_bytes(ctx, memory, thread, unpack, pixels)?;
    Ok(texels_of(bytes.as_deref(), unpack, internal))
}

/// Texels of `unpack` in `bytes` (its span from the pointer, already
/// swapped; None: no data, white) as 0xAARRGGBB, x fastest, then rows,
/// then images; each group where `packing::Layout::offset` puts it, so
/// every unpack mode counts (section 3.6.4, the mirror of the pack path).
/// The most texels an image a program uploads or draws may have: 16 Mi,
/// GL_MAX_TEXTURE_SIZE squared. A 2D array at the advertised limits is
/// 4096 x 4096 x 256, 4 Gi texels made several times over (their count
/// wrapped in u32 too, #351); past it is GL_OUT_OF_MEMORY.
pub const TEXELS_LARGEST: usize = 1 << 24;

pub(super) fn too_many_texels(size: [u32; 3]) -> bool {
    size.iter().fold(1usize, |n, &v| n.saturating_mul(v.max(1) as usize)) > TEXELS_LARGEST
}

pub(super) fn texels_of(bytes: Option<&[u8]>, unpack: &super::packing::Unpack, internal: u32) -> Vec<u32> {
    let [width, height, depth] = unpack.size;
    let count = width as usize * height as usize * depth as usize;
    let kind = unpack.kind;
    let layout = unpack.layout();
    let components = super::packing::components(unpack.format).unwrap_or(1);
    let format = super::textures::plain_format(unpack.format);
    let packed = super::packing::packed(kind);
    let texel_size = layout.group;
    let Some(bytes) = bytes else {
        return vec![0xFFFF_FFFF; count];
    };
    // Depth and stencil: depth as grey (what a depth texture samples).
    if super::packing::is_depth_stencil_type(kind) {
        return unpack.depth_stencil(bytes).into_iter().map(|(d, _)| crate::win32::raster::pack_argb([d, d, d, 1.0])).collect();
    }
    let mut out = Vec::with_capacity(count);
    let component = |offset: usize| -> f32 {
        let b = |i: usize| bytes.get(offset + i).copied().unwrap_or(0);
        match kind {
            GL_FLOAT => f32::from_le_bytes([b(0), b(1), b(2), b(3)]),
            0x140B => super::objects::half(u16::from_le_bytes([b(0), b(1)])), // GL_HALF_FLOAT
            // Table 2.9: c / (2^31 - 1) and c / (2^32 - 1), as the
            // other integer types.
            GL_INT => (f64::from(i32::from_le_bytes([b(0), b(1), b(2), b(3)])) / 2_147_483_647.0) as f32,
            GL_UNSIGNED_INT => (f64::from(u32::from_le_bytes([b(0), b(1), b(2), b(3)])) / 4_294_967_295.0) as f32,
            GL_SHORT => i16::from_le_bytes([b(0), b(1)]) as f32 / 32767.0,
            GL_UNSIGNED_SHORT => u16::from_le_bytes([b(0), b(1)]) as f32 / 65535.0,
            GL_BYTE => (b(0) as i8 as f32 / 127.0).max(0.0),
            _ => b(0) as f32 / 255.0,
        }
    };
    // An internal format without alpha drops it.
    let opaque = matches!(internal, 3 | 0x1907 | 0x8051 | 0x1909 | 1);
    // Bytes (what video and most pictures are): straight into ARGB, with
    // no conversion to floats and back. A video's frame is three million
    // texels; converted one by one through floats (and a Vec for each)
    // its upload took 210 ms on bare metal (#161).
    if kind == GL_UNSIGNED_BYTE {
        // Luminance (each plane of a YUV frame): a byte a texel.
        let luminance = format == 0x1909;
        for z in 0..depth {
            for row in 0..height {
                let start = layout.offset(0, row, z) as usize;
                let Some(line) = bytes.get(start..start + (width * texel_size) as usize) else {
                    out.resize(count, 0xFFFF_FFFF);
                    return out;
                };
                if luminance {
                    out.extend(line.iter().map(|&l| 0xFF00_0000 | u32::from(l) * 0x01_01_01));
                    continue;
                }
                out.extend(line.chunks_exact(texel_size as usize).map(|c| {
                    let [r, g, b, a] = arrange(format, |i| c.get(i).copied().unwrap_or(0), 0xFF, 0);
                    u32::from_be_bytes([if opaque { 0xFF } else { a }, r, g, b])
                }));
            }
        }
        return out;
    }
    let size = super::packing::element_size(kind).unwrap_or(1);
    for (x, y, z) in super::packing::positions(unpack.size) {
        let base = layout.offset(x, y, z) as usize;
        // A packed texel's components, first one first (tables 3.9-3.11).
        let fields = packed.map(|p| {
            let b = |i: usize| if i < p.bytes as usize { bytes.get(base + i).copied().unwrap_or(0) } else { 0 };
            p.unpack(u32::from_le_bytes([b(0), b(1), b(2), b(3)]))
        });
        let c = |i: usize| {
            if let Some(fields) = fields {
                fields[i.min(3)]
            } else if i < components as usize {
                component(base + i * size as usize)
            } else {
                0.0
            }
        };
        let rgba = arrange(format, c, 1.0, 0.0);
        let rgba = if opaque { [rgba[0], rgba[1], rgba[2], 1.0] } else { rgba };
        out.push(crate::win32::raster::pack_argb(rgba));
    }
    out
}

/// A texel's red, green, blue and alpha from its components `c` in
/// `format`'s order (`one` and `zero`: full and none).
fn arrange<T: Copy>(format: u32, c: impl Fn(usize) -> T, one: T, zero: T) -> [T; 4] {
    match format {
        0x1907 => [c(0), c(1), c(2), one],
        0x80E0 => [c(2), c(1), c(0), one],
        0x1908 => [c(0), c(1), c(2), c(3)],
        0x80E1 => [c(2), c(1), c(0), c(3)],
        0x190A => [c(0), c(0), c(0), c(1)],
        0x1906 => [one, one, one, c(0)],   // GL_ALPHA
        0x1903 => [c(0), zero, zero, one], // GL_RED
        0x8227 => [c(0), c(1), zero, one], // GL_RG
        0x1904 => [zero, c(0), zero, one], // GL_GREEN
        0x1905 => [zero, zero, c(0), one], // GL_BLUE
        _ => [c(0), c(0), c(0), one],      // GL_LUMINANCE
    }
}

/// The vertex `index` of the enabled arrays (what they leave out, from
/// `current`).
fn array_vertex(memory: &mut dyn GuestMemory, current: GlVertex, client: &Client, index: u32) -> Option<GlVertex> {
    let mut v = current;
    let fetch = |memory: &mut dyn GuestMemory, array: &Array, normalize: bool| -> Vec<f32> {
        let size = if array.size == 0 { 4 } else { array.size };
        let stride = if array.stride != 0 { array.stride } else { size * type_size(array.kind) };
        read_values(memory, array.pointer + index * stride, array.kind, size as usize, normalize)
    };
    if !client.vertex.enabled {
        return None;
    }
    let p = fetch(memory, &client.vertex, false);
    v.position = [p[0], p.get(1).copied().unwrap_or(0.0), p.get(2).copied().unwrap_or(0.0), p.get(3).copied().unwrap_or(1.0)];
    if client.color.enabled {
        let c = fetch(memory, &client.color, client.color.kind != GL_FLOAT && client.color.kind != GL_DOUBLE);
        v.color = [c[0], c[1], c[2], c.get(3).copied().unwrap_or(1.0)];
        if client.color.size == 4 && client.color.kind == 0x80E1 {
            v.color = [c[2], c[1], c[0], c[3]];
        }
    }
    if client.texcoord.enabled {
        let t = fetch(memory, &client.texcoord, false);
        v.texcoord = [t[0], t.get(1).copied().unwrap_or(0.0), t.get(2).copied().unwrap_or(0.0), t.get(3).copied().unwrap_or(1.0)];
    }
    for (slot, array) in v.multi.iter_mut().zip(&client.multi) {
        if array.enabled {
            let t = fetch(memory, array, false);
            *slot = [t[0], t.get(1).copied().unwrap_or(0.0), t.get(2).copied().unwrap_or(0.0), t.get(3).copied().unwrap_or(1.0)];
        }
    }
    if client.normal.enabled {
        let mut normal = client.normal;
        normal.size = 3;
        let n = fetch(memory, &normal, normal.kind != GL_FLOAT && normal.kind != GL_DOUBLE);
        v.normal = [n[0], n[1], n[2]];
    }
    if client.edge.enabled {
        let edge = Array { size: 1, kind: GL_UNSIGNED_BYTE, ..client.edge };
        v.edge = fetch(memory, &edge, false)[0] != 0.0;
    }
    Some(v)
}

/// glGetPointerv's pointer `pname`: the arrays' and the selection and
/// feedback buffers'; None for another name.
fn pointer_of(c: &Context, client: &Client, pname: u32) -> Option<u32> {
    Some(match pname {
        0x808E => client.vertex.pointer,   // GL_VERTEX_ARRAY_POINTER
        0x808F => client.normal.pointer,   // GL_NORMAL_ARRAY_POINTER
        0x8090 => client.color.pointer,    // GL_COLOR_ARRAY_POINTER
        0x8091 => 0,                       // GL_INDEX_ARRAY_POINTER
        0x8092 => match client.client_active {
            0 => client.texcoord.pointer,
            n => client.multi[(n as usize - 1).min(6)].pointer,
        }, // GL_TEXTURE_COORD_ARRAY_POINTER (the client-active unit's)
        0x8093 => client.edge.pointer,     // GL_EDGE_FLAG_ARRAY_POINTER
        0x0DF0 => c.picking.feedback_at,   // GL_FEEDBACK_BUFFER_POINTER
        0x0DF3 => c.picking.select_at,     // GL_SELECTION_BUFFER_POINTER
        0x8456 | 0x845D => 0,              // GL_FOG_COORD / GL_SECONDARY_COLOR_ARRAY_POINTER
        _ => return None,
    })
}

/// The OpenGL functions proper.
fn gl_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> u64 {
    let thread = memory.current_thread();
    // Follow the window's size before drawing into it.
    if matches!(name, "glClear" | "glViewport") {
        if let Some(size) = current_dc(ctx, thread).and_then(|hdc| window_size(ctx, hdc)) {
            with_current(ctx, thread, |c, _| c.resize(size.0, size.1));
        }
    }
    // The whole colour buffer cleared to the colour the frame shown began
    // with: left pending for the draw (#542).
    if name == "glClear" && with_current(ctx, thread, |c, _| c.replay_clear(a.u(0))) == Some(true) {
        return 0;
    }
    // A proxy target's glTexImage runs at once, never compiled.
    if let Some(value) = super::proxy::call(ctx, memory, thread, name, a) {
        return value;
    }
    if let Some(value) = super::modern::call(ctx, memory, thread, name, a) {
        return value;
    }
    // Commands read from memory first (memory can't be read while the
    // context is borrowed).
    if let Some(cmd) = command(ctx, memory, thread, name, a) {
        with_current(ctx, thread, |c, _| c.command(cmd));
        return 0;
    }
    let value = match name {
        "glGetError" => with_current(ctx, thread, |c, _| c.take_error()).unwrap_or(0) as u64,
        "glGetString" => {
            let version = with_current(ctx, thread, |c, _| c.version).unwrap_or((2, 1));
            let (gl_version, glsl) = version_strings(version);
            let extension_list: String;
            let text = match a.u(0) {
                0x1F00 => VENDOR,
                0x1F01 => RENDERER,
                0x1F02 => gl_version,
                0x1F03 => {
                    extension_list = extensions();
                    &extension_list
                }
                0x8B8C => glsl, // GL_SHADING_LANGUAGE_VERSION
                _ => {
                    with_current(ctx, thread, |c, _| c.error_enum());
                    return 0;
                }
            };
            u64::from(string(ctx, memory, text))
        }
        "glIsEnabled" => {
            with_current(ctx, thread, |c, client| {
                let cap = a.u(0);
                let array = match cap {
                    GL_VERTEX_ARRAY => Some(client.vertex.enabled),
                    GL_COLOR_ARRAY => Some(client.color.enabled),
                    GL_TEXTURE_COORD_ARRAY => Some(client.texcoord_array().enabled),
                    GL_NORMAL_ARRAY => Some(client.normal.enabled),
                    GL_EDGE_FLAG_ARRAY => Some(client.edge.enabled),
                    gl::GL_MULTISAMPLE => Some(c.multisample_enabled()),
                    _ => None,
                };
                u64::from(array.unwrap_or_else(|| c.is_enabled(cap)))
            })
            .unwrap_or(0)
        }
        "glGetIntegerv" | "glGetFloatv" | "glGetDoublev" | "glGetBooleanv" => {
            let pname = a.u(0);
            let values = with_current(ctx, thread, |c, client| {
                if pname == 0x0B74 {
                    // GL_DEPTH_FUNC: GL_NEVER + its index.
                    return Some(vec![(0x200 + compare_index(c.depth_func)) as f64]);
                }
                get_values(c, client, pname)
            })
            .flatten();
            let Some(values) = values else {
                return 0;
            };
            let out = a.u(1);
            for (i, v) in values.iter().enumerate() {
                let i = i as u32;
                let _ = match name {
                    "glGetIntegerv" if colour_state(pname) => memory.write_u32(out + i * 4, colour_to_int(*v) as u32),
                    "glGetIntegerv" => memory.write_u32(out + i * 4, *v as i32 as u32),
                    "glGetFloatv" => memory.write_u32(out + i * 4, (*v as f32).to_bits()),
                    "glGetDoublev" => memory.write_u64(out + i * 8, v.to_bits()),
                    _ => memory.write_bytes(out + i, &[u8::from(*v != 0.0)]),
                };
            }
            0
        }
        "glGenTextures" => {
            let (n, out) = (a.u(0), a.u(1));
            let first = with_current(ctx, thread, |_, client| {
                let first = client.next_texture;
                client.next_texture += n;
                first
            })
            .unwrap_or(1);
            for i in 0..n {
                let _ = memory.write_u32(out + i * 4, first + i);
            }
            0
        }
        "glDeleteTextures" => {
            let names: Vec<u32> = (0..a.u(0).min(65536)).map(|i| memory.read_u32(a.u(1) + i * 4).unwrap_or(0)).collect();
            with_current(ctx, thread, |c, _| c.delete_textures(&names));
            0
        }
        "glIsTexture" => with_current(ctx, thread, |c, _| u64::from(c.textures.contains_key(&a.u(0)))).unwrap_or(0),
        "glAreTexturesResident" => 1,
        "glGenLists" => with_current(ctx, thread, |_, client| {
            let first = client.next_list;
            client.next_list += a.u(0);
            u64::from(first)
        })
        .unwrap_or(0),
        "glNewList" => {
            with_current(ctx, thread, |c, _| c.new_list(a.u(0), a.u(1) == 0x1301));
            0
        }
        "glEndList" => {
            with_current(ctx, thread, |c, _| c.end_list());
            0
        }
        "glDeleteLists" => {
            with_current(ctx, thread, |c, _| {
                for list in a.u(0)..a.u(0).saturating_add(a.u(1)) {
                    c.lists.remove(&list);
                }
            });
            0
        }
        "glIsList" => with_current(ctx, thread, |c, _| u64::from(c.lists.contains_key(&a.u(0)))).unwrap_or(0),
        "glListBase" => {
            with_current(ctx, thread, |c, _| c.command(Cmd::ListBase(a.u(0))));
            0
        }
        "glCallLists" => {
            let (n, kind, at) = (a.u(0), a.u(1), a.u(2));
            let size = match kind {
                GL_BYTE | GL_UNSIGNED_BYTE => 1,
                GL_SHORT | GL_UNSIGNED_SHORT => 2,
                _ => 4,
            };
            let names: Vec<u32> = (0..n.min(65536))
                .map(|i| read_component(memory, at + i * size, kind, false) as i64 as u32)
                .collect();
            with_current(ctx, thread, |c, _| c.command(Cmd::CallLists(names)));
            0
        }
        "glEnableClientState" | "glDisableClientState" => {
            let on = name == "glEnableClientState";
            with_current(ctx, thread, |_, client| match a.u(0) {
                GL_VERTEX_ARRAY => client.vertex.enabled = on,
                GL_COLOR_ARRAY => client.color.enabled = on,
                GL_TEXTURE_COORD_ARRAY => client.texcoord_array().enabled = on,
                GL_NORMAL_ARRAY => client.normal.enabled = on,
                GL_EDGE_FLAG_ARRAY => client.edge.enabled = on,
                _ => {}
            });
            0
        }
        "glClientActiveTexture" | "glClientActiveTextureARB" => {
            let unit = a.u(0).wrapping_sub(0x84C0);
            with_current(ctx, thread, |c, client| {
                if unit < 8 {
                    client.client_active = unit;
                } else if c.error == gl::GL_NO_ERROR {
                    c.error = gl::GL_INVALID_ENUM;
                }
            });
            0
        }
        "glVertexPointer" | "glColorPointer" | "glTexCoordPointer" => {
            with_current(ctx, thread, |c, client| {
                let buffer = c.array_buffer;
                let array = match name {
                    "glVertexPointer" => &mut client.vertex,
                    "glColorPointer" => &mut client.color,
                    _ => client.texcoord_array(),
                };
                // GL_BGRA as a colour size (EXT_vertex_array_bgra).
                array.size = if a.u(0) == 0x80E1 { 4 } else { a.u(0) };
                array.kind = a.u(1);
                array.stride = a.u(2);
                array.pointer = a.u(3);
                array.buffer = buffer;
            });
            0
        }
        "glEdgeFlagPointer" => {
            with_current(ctx, thread, |c, client| {
                client.edge = Array { size: 1, kind: GL_UNSIGNED_BYTE, stride: a.u(0), pointer: a.u(1), buffer: c.array_buffer, ..client.edge };
            });
            0
        }
        "glGetPointerv" => {
            let (pname, out) = (a.u(0), a.u(1));
            let pointer = with_current(ctx, thread, |c, client| pointer_of(c, client, pname)).flatten();
            match pointer {
                Some(p) => {
                    let _ = if memory.ptr_size() == 8 { memory.write_u64(out, u64::from(p)) } else { memory.write_u32(out, p) };
                }
                None => {
                    with_current(ctx, thread, |c, _| c.error_enum());
                }
            }
            0
        }
        "glGetMaterialfv" | "glGetMaterialiv" | "glGetLightfv" | "glGetLightiv" | "glGetTexEnvfv" | "glGetTexEnviv"
        | "glGetTexGendv" | "glGetTexGenfv" | "glGetTexGeniv" | "glGetTexParameterfv" | "glGetTexParameteriv" => {
            let (object, pname, out) = (a.u(0), a.u(1), a.u(2));
            let values = with_current(ctx, thread, |c, _| {
                let values = match name {
                    "glGetMaterialfv" | "glGetMaterialiv" => c.material_values(object, pname),
                    "glGetLightfv" | "glGetLightiv" => c.light_values(object, pname),
                    "glGetTexEnvfv" | "glGetTexEnviv" => c.tex_env_values(object, pname),
                    "glGetTexParameterfv" | "glGetTexParameteriv" => c.tex_parameter_values(object, pname),
                    _ => c.tex_gen_values(object, pname),
                };
                if values.is_none() {
                    c.error_enum();
                }
                values
            })
            .flatten();
            // Colours as integers: [-1, 1] onto the whole range.
            let colour = matches!(pname, gl::GL_AMBIENT | gl::GL_DIFFUSE | gl::GL_SPECULAR | gl::GL_EMISSION | gl::GL_TEXTURE_BORDER_COLOR)
                || (pname == gl::GL_TEXTURE_ENV_COLOR && name.starts_with("glGetTexEnv"));
            let values: Vec<f64> = values.unwrap_or_default().into_iter().map(f64::from).collect();
            write_values(memory, out, &values, value_kind(name), colour);
            0
        }
        "glGetMapdv" | "glGetMapfv" | "glGetMapiv" => {
            let (target, query, out) = (a.u(0), a.u(1), a.u(2));
            let values = with_current(ctx, thread, |c, _| {
                let values = c.map_values(target, query);
                if values.is_none() {
                    c.error_enum();
                }
                values
            })
            .flatten();
            write_values(memory, out, &values.unwrap_or_default(), value_kind(name), false);
            0
        }
        "glGetPolygonStipple" => {
            // Packed as glReadPixels of a 32 x 32 GL_COLOR_INDEX
            // GL_BITMAP (section 6.1.5): the pack modes, and the pixel
            // pack buffer (no alignment rule for bitmaps).
            use super::packing::{Pack, GL_BITMAP, GL_COLOR_INDEX};
            let out = a.u(0);
            let got = with_current(ctx, thread, |c, client| {
                let store = client.pack;
                let span = Pack { store: &store, size: [32, 32, 1], format: GL_COLOR_INDEX, kind: GL_BITMAP, three_d: false }.span();
                match pack_buffer(c, out, span, GL_BITMAP) {
                    Ok(buffer) => Some((c.polygon_stipple_bytes(), store, buffer, span)),
                    Err(error) => {
                        c.set_error(error);
                        None
                    }
                }
            })
            .flatten();
            if let Some((rows, store, buffer, span)) = got {
                let bits = (0..32 * 32).map(|i| i64::from(rows[i / 8] & (0x80 >> (i % 8)) != 0));
                let pack = Pack { store: &store, size: [32, 32, 1], format: GL_COLOR_INDEX, kind: GL_BITMAP, three_d: false };
                write_packed(ctx, memory, thread, out, buffer, span, |bytes| pack.indices(bytes, bits));
            }
            0
        }
        "glGetClipPlane" => {
            let (plane, out) = (a.u(0), a.u(1));
            let equation = with_current(ctx, thread, |c, _| {
                let i = plane.wrapping_sub(super::clip::GL_CLIP_PLANE0) as usize;
                if i < super::clip::MAX_CLIP_PLANES {
                    Some(c.clip_planes[i])
                } else {
                    c.error_enum();
                    None
                }
            })
            .flatten();
            if let Some(e) = equation {
                for (i, v) in e.iter().enumerate() {
                    let _ = memory.write_u64(out + i as u32 * 8, f64::from(*v).to_bits());
                }
            }
            0
        }
        "glNormalPointer" => {
            with_current(ctx, thread, |c, client| {
                client.normal.size = 3;
                client.normal.kind = a.u(0);
                client.normal.stride = a.u(1);
                client.normal.pointer = a.u(2);
                client.normal.buffer = c.array_buffer;
            });
            0
        }
        "glInterleavedArrays" => {
            interleaved(ctx, thread, a.u(0), a.u(1), a.u(2));
            0
        }
        "glPixelStorei" | "glPixelStoref" => {
            let (pname, value) = (a.u(0), a.d(1));
            // Each unpack mode is its pack twin on the other side
            // (tables 3.1 and 4.5).
            with_current(ctx, thread, |c, client| match super::packing::store_mode(pname) {
                None => c.set_error(gl::GL_INVALID_ENUM),
                Some((unpack, name)) => {
                    let store = if unpack { &mut client.unpack } else { &mut client.pack };
                    if let Err(error) = store.set_pack(name, value) {
                        c.set_error(error);
                    }
                }
            });
            0
        }
        "glReadPixels" => {
            read_pixels(ctx, memory, thread, a);
            0
        }
        "glGetTexImage" => {
            get_tex_image(ctx, memory, thread, a);
            0
        }
        // Compiled into display lists (#252), unlike the client pair.
        "glPushAttrib" => {
            with_current(ctx, thread, |c, _| c.command(Cmd::PushAttrib(a.u(0))));
            0
        }
        "glPopAttrib" => {
            with_current(ctx, thread, |c, _| c.command(Cmd::PopAttrib));
            0
        }
        "glPushClientAttrib" => {
            let mask = a.u(0);
            with_current(ctx, thread, |c, client| {
                if client.client_attribs.len() >= super::attrib::MAX_ATTRIB_DEPTH {
                    return c.set_error(gl::GL_STACK_OVERFLOW);
                }
                let saved = Box::new(client.client_state());
                client.client_attribs.push((mask, saved, c.array_buffer));
            });
            0
        }
        "glPopClientAttrib" => {
            with_current(ctx, thread, |c, client| match client.client_attribs.pop() {
                Some((mask, saved, array_buffer)) => {
                    if mask & super::attrib::GL_CLIENT_VERTEX_ARRAY_BIT != 0 {
                        client.vertex = saved.vertex;
                        client.color = saved.color;
                        client.texcoord = saved.texcoord;
                        client.normal = saved.normal;
                        client.edge = saved.edge;
                        client.multi = saved.multi;
                        client.client_active = saved.client_active;
                        c.array_buffer = array_buffer;
                    }
                    if mask & super::attrib::GL_CLIENT_PIXEL_STORE_BIT != 0 {
                        client.unpack = saved.unpack;
                        client.pack = saved.pack;
                    }
                }
                None => c.set_error(gl::GL_STACK_UNDERFLOW),
            });
            0
        }
        "glFlush" | "glFinish" => {
            let single = with_current(ctx, thread, |_, client| client.single_buffered).unwrap_or(false);
            if single {
                if let Some(hdc) = current_dc(ctx, thread) {
                    present(ctx, memory, hdc, thread);
                }
            }
            0
        }
        "glRenderMode" => {
            let leave = with_current(ctx, thread, |c, _| c.render_mode(a.u(0)));
            let Some(leave) = leave else { return 0 };
            if let Some((at, bytes)) = leave.write.filter(|(at, b)| *at != 0 && !b.is_empty()) {
                let _ = memory.write_bytes(at, &bytes);
            }
            leave.value as u32 as u64
        }
        "glGetTexLevelParameteriv" | "glGetTexLevelParameterfv" => {
            let (target, level, pname, out) = (a.u(0), a.i(1), a.u(2), a.u(3));
            let v = with_current(ctx, thread, |c, _| {
                let level = match super::proxy::check_level_query(target, level) {
                    Ok(level) => level as usize,
                    Err(error) => {
                        c.set_error(error);
                        return None;
                    }
                };
                let t = c.textures.get(&c.bound_to(target));
                // A level with no image reads as the initial state:
                // no size, internal format 1, no components.
                let image = t.and_then(|t| t.level_image(level));
                let (samples, fixed) = t.map_or((0, true), |t| (t.samples, t.fixed_samples));
                let face = target.wrapping_sub(super::textures::GL_TEXTURE_CUBE_MAP_POSITIVE_X) < 6;
                Some(match pname {
                    0x1000 => image.map_or(0, |i| i.width),  // GL_TEXTURE_WIDTH
                    0x1001 => image.map_or(0, |i| i.height), // GL_TEXTURE_HEIGHT
                    0x8071 => image.map_or(0, |i| if face { 1 } else { i.layers }), // GL_TEXTURE_DEPTH
                    0x1003 => image.map_or(1, |i| i.internal), // GL_TEXTURE_INTERNAL_FORMAT
                    0x1005 => image.map_or(0, |i| i.border), // GL_TEXTURE_BORDER
                    0x9106 => samples,                       // GL_TEXTURE_SAMPLES
                    0x9107 => u32::from(fixed),              // GL_TEXTURE_FIXED_SAMPLE_LOCATIONS
                    // GL_TEXTURE_COMPRESSED, and GL_TEXTURE_COMPRESSED_IMAGE_SIZE
                    // (GL_INVALID_OPERATION for an image not compressed).
                    0x86A1 => u32::from(image.is_some_and(|i| super::proxy::compressed_block_bytes(i.internal).is_some())),
                    0x86A0 => {
                        let size = image.and_then(|i| super::proxy::compressed_image_size(i.internal, i.width, i.height, if face { 1 } else { i.layers }));
                        let Some(size) = size else {
                            c.set_error(super::context::GL_INVALID_OPERATION);
                            return None;
                        };
                        size
                    }
                    _ => match super::proxy::component_size(image.map_or(0, |i| i.internal), pname) {
                        Some(bits) => bits * u32::from(image.is_some_and(|i| i.width != 0 && i.height != 0)),
                        None => {
                            c.error_enum();
                            return None;
                        }
                    },
                })
            })
            .flatten();
            if let Some(v) = v {
                let bits = if name.ends_with("fv") { (v as f32).to_bits() } else { v };
                let _ = memory.write_u32(out, bits);
            }
            0
        }
        "glGetPixelMapfv" | "glGetPixelMapuiv" | "glGetPixelMapusv" => {
            let (map, out) = (a.u(0), a.u(1));
            let values = with_current(ctx, thread, |c, _| {
                let values = c.pixel_maps.get(map).map(<[f32]>::to_vec);
                if values.is_none() {
                    c.error_enum();
                }
                values
            })
            .flatten();
            let color = super::pixels::is_color_map(map);
            // Into the pixel pack buffer when one is bound, `out` an
            // offset (the pixel storage modes do not apply).
            let width = if name == "glGetPixelMapusv" { 2 } else { 4 };
            let buffer = match values.as_ref() {
                Some(v) => with_current(ctx, thread, |c, _| match pack_buffer(c, out, v.len() * width, if width == 2 { GL_UNSIGNED_SHORT } else { GL_FLOAT }) {
                    Ok(buffer) => Some(buffer),
                    Err(error) => {
                        c.set_error(error);
                        None
                    }
                })
                .flatten(),
                None => None,
            };
            if let (Some(values), Some(buffer)) = (values, buffer) {
                let bytes: Vec<u8> = values
                    .iter()
                    .flat_map(|&v| match name {
                        "glGetPixelMapfv" => v.to_le_bytes().to_vec(),
                        "glGetPixelMapuiv" => {
                            let w = if color { (f64::from(v) * 4_294_967_295.0).round() as u32 } else { v.round().max(0.0) as u32 };
                            w.to_le_bytes().to_vec()
                        }
                        _ => {
                            let w = if color { (v * 65535.0).round() as u16 } else { v.round().clamp(0.0, 65535.0) as u16 };
                            w.to_le_bytes().to_vec()
                        }
                    })
                    .collect();
                write_packed(ctx, memory, thread, out, buffer, bytes.len(), |slot| slot.copy_from_slice(&bytes));
            }
            0
        }
        "glSelectBuffer" => {
            with_current(ctx, thread, |c, _| c.select_buffer(a.i(0), a.u(1)));
            0
        }
        "glFeedbackBuffer" => {
            with_current(ctx, thread, |c, _| c.feedback_buffer(a.i(0), a.u(1), a.u(2)));
            0
        }
        _ => {
            if trace() {
                eprintln!("[gl] {name}: no effect");
            }
            0
        }
    };
    value
}

fn compare_index(c: crate::win32::raster::Compare) -> u32 {
    use crate::win32::raster::Compare::*;
    match c {
        Never => 0,
        Less => 1,
        Equal => 2,
        LessEqual => 3,
        Greater => 4,
        NotEqual => 5,
        GreaterEqual => 6,
        Always => 7,
    }
}

/// glInterleavedArrays: the arrays of a packed layout.
fn interleaved(ctx: &ApiContext, thread: u32, format: u32, stride: u32, pointer: u32) {
    // (texcoord size, colour size and type, normal, vertex size, size in bytes)
    let (t, c, ckind, n, v, size) = match format {
        0x2A20 => (0, 0, 0, false, 2, 8),             // GL_V2F
        0x2A21 => (0, 0, 0, false, 3, 12),            // GL_V3F
        0x2A22 => (0, 4, GL_UNSIGNED_BYTE, false, 2, 12), // GL_C4UB_V2F
        0x2A23 => (0, 4, GL_UNSIGNED_BYTE, false, 3, 16), // GL_C4UB_V3F
        0x2A24 => (0, 3, GL_FLOAT, false, 3, 24),     // GL_C3F_V3F
        0x2A25 => (0, 0, 0, true, 3, 24),             // GL_N3F_V3F
        0x2A26 => (0, 4, GL_FLOAT, true, 3, 40),      // GL_C4F_N3F_V3F
        0x2A27 => (2, 0, 0, false, 3, 20),            // GL_T2F_V3F
        0x2A28 => (4, 0, 0, false, 4, 32),            // GL_T4F_V4F
        0x2A29 => (2, 4, GL_UNSIGNED_BYTE, false, 3, 24), // GL_T2F_C4UB_V3F
        0x2A2A => (2, 3, GL_FLOAT, false, 3, 32),     // GL_T2F_C3F_V3F
        0x2A2B => (2, 0, 0, true, 3, 32),             // GL_T2F_N3F_V3F
        0x2A2C => (2, 4, GL_FLOAT, true, 3, 48),      // GL_T2F_C4F_N3F_V3F
        0x2A2D => (4, 4, GL_FLOAT, true, 4, 60),      // GL_T4F_C4F_N3F_V4F
        _ => return,
    };
    let stride = if stride == 0 { size } else { stride };
    with_current(ctx, thread, |_, client| {
        let mut offset = 0;
        client.texcoord = Array { enabled: t > 0, size: t, kind: GL_FLOAT, stride, pointer: pointer + offset, buffer: 0 };
        offset += t * 4;
        client.color = Array { enabled: c > 0, size: c, kind: ckind, stride, pointer: pointer + offset, buffer: 0 };
        offset += if ckind == GL_UNSIGNED_BYTE { 4 } else { c * 4 };
        client.normal = Array { enabled: n, size: 3, kind: GL_FLOAT, stride, pointer: pointer + offset, buffer: 0 };
        offset += if n { 12 } else { 0 };
        client.vertex = Array { enabled: true, size: v, kind: GL_FLOAT, stride, pointer: pointer + offset, buffer: 0 };
    });
}

/// Where a pack of `span` bytes of `kind` at `out` goes (OpenGL 2.1
/// section 4.3.2): the bound GL_PIXEL_PACK_BUFFER, `out` an offset into
/// it, checked as `check_pixel_buffer` says; 0: client memory.
fn pack_buffer(c: &Context, out: u32, span: usize, kind: u32) -> Result<u32, u32> {
    let buffer = pixel_buffer(c, false);
    if buffer != 0 {
        check_pixel_buffer(c, buffer, out, span, pixel_unit(kind))?;
    }
    Ok(buffer)
}

/// Pack at `out` as `pack` lays groups out, into pixel buffer `buffer`
/// at offset `out` (`pack_buffer`) or client memory: the span the block
/// reaches is read, `fill` writes the groups into it, and it is written
/// back (what lies between groups, the skipped pixels and rows and the
/// alignment's padding, stays as it was).
fn write_packed(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, out: u32, buffer: u32, span: usize, fill: impl FnOnce(&mut [u8])) {
    if span == 0 {
        return;
    }
    if buffer != 0 {
        with_current(ctx, thread, |c, _| {
            if let Some(slot) = c.objects.buffers.get_mut(&buffer).and_then(|b| b.data.get_mut(out as usize..out as usize + span)) {
                fill(slot);
            }
        });
        return;
    }
    if out == 0 {
        return;
    }
    // (Memory the program does not have is not written: its span was
    // made as zeros first, any size, #351.)
    let Some(mut bytes) = memory.read_bytes(out, span) else { return };
    fill(&mut bytes);
    let _ = memory.write_bytes(out, &bytes);
}

/// What glReadPixels packs: colour (or depth) groups, indices, or
/// depth and stencil pairs.
enum ReadValues {
    Colors(Vec<[super::packing::Value; 4]>),
    Indices(Vec<i64>),
    DepthStencil(Vec<(f32, i64)>),
}

/// glReadPixels (OpenGL 2.1 section 4.3.2): the pixels of the read
/// buffer (or depth, or stencil, or with GL 3.0's GL_DEPTH_STENCIL both)
/// through the pixel transfer, converted to `format` (luminance the sum
/// R + G + B) and packed as `kind` under the GL_PACK_* modes
/// (`packing`), into client memory or the pixel pack buffer.
fn read_pixels(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, a: &Args) {
    use super::packing::{self, Pack, Value};
    let (x, y, w, h, format, kind, out) = (a.i(0), a.i(1), a.i(2), a.i(3), a.u(4), a.u(5), a.u(6));
    let read = with_current(ctx, thread, |c, client| {
        if w < 0 || h < 0 {
            c.set_error(gl::GL_INVALID_VALUE);
            return None;
        }
        if let Err(error) = packing::check(format, kind) {
            c.set_error(error);
            return None;
        }
        // An RGBA framebuffer has no colour indices, and its colour
        // buffers are not integer ones.
        let (plain, integer) = packing::plain(format);
        if plain == packing::GL_COLOR_INDEX || integer {
            c.set_error(gl::GL_INVALID_OPERATION);
            return None;
        }
        let (w, h) = (w as u32, h as u32);
        // (Each pixel's value is made before it is packed: w * h was
        // unbounded, #351.)
        if too_many_texels([w, h, 1]) {
            c.set_error(gl::GL_OUT_OF_MEMORY);
            return None;
        }
        let span = Pack { store: &client.pack, size: [w, h, 1], format, kind, three_d: false }.span();
        let buffer = match pack_buffer(c, out, span, kind) {
            Ok(buffer) => buffer,
            Err(error) => {
                c.set_error(error);
                return None;
            }
        };
        let at = |row: u32, column: u32| (x + column as i32, y + row as i32);
        let positions = || (0..h).flat_map(move |row| (0..w).map(move |column| at(row, column)));
        if matches!(plain, packing::GL_STENCIL_INDEX | packing::GL_DEPTH_STENCIL) {
            // Through the index shift and offset and, with
            // GL_MAP_STENCIL, S_TO_S (as Mesa does for both).
            c.ensure_stencil();
            // The read framebuffer's (#343).
            let stencil = |c: &Context, px: i32, py: i32| c.pixel_maps.stencil(i64::from(c.read_depth_stencil(px, py).map_or(0, |v| v.1)));
            let values = if plain == packing::GL_DEPTH_STENCIL {
                ReadValues::DepthStencil(positions().map(|(px, py)| (c.pixel_maps.depth(c.read_depth_stencil(px, py).map_or(0.0, |v| v.0)), stencil(c, px, py))).collect())
            } else {
                ReadValues::Indices(positions().map(|(px, py)| stencil(c, px, py)).collect())
            };
            return Some((client.pack, buffer, span, values));
        }
        // The pixel transfer (scale, bias, colour maps) when it changes
        // anything.
        let transfer = !c.transfer_is_identity();
        let groups = positions()
            .map(|(px, py)| {
                let rgba = if plain == packing::GL_DEPTH_COMPONENT {
                    // Through GL_DEPTH_SCALE and GL_DEPTH_BIAS.
                    let d = c.pixel_maps.depth(c.read_depth_stencil(px, py).map_or(0.0, |v| v.0));
                    [d, d, d, d]
                } else {
                    let p = c.read(px, py).unwrap_or([0.0; 4]);
                    if transfer {
                        c.transfer(p)
                    } else {
                        p
                    }
                };
                // Section 4.3.2's "Conversion to L": L = R + G + B.
                let (values, _) = packing::select(format, rgba, true);
                values.map(Value::Norm)
            })
            .collect();
        Some((client.pack, buffer, span, ReadValues::Colors(groups)))
    })
    .flatten();
    let Some((store, buffer, span, values)) = read else { return };
    let pack = Pack { store: &store, size: [w as u32, h as u32, 1], format, kind, three_d: false };
    write_packed(ctx, memory, thread, out, buffer, span, |bytes| match values {
        ReadValues::Colors(groups) => pack.colors(bytes, groups.into_iter(), true),
        ReadValues::Indices(indices) => pack.indices(bytes, indices.into_iter()),
        ReadValues::DepthStencil(pairs) => pack.depth_stencil(bytes, pairs.into_iter()),
    });
}

/// glGetCompressedTexImage (OpenGL 2.1 section 6.1.4, #328): level
/// `level` of the texture bound to `target` (a cube map's face by its
/// own; a 3D texture's or an array's layers one after another) as the
/// blocks of its compressed internal format, GL_TEXTURE_COMPRESSED_IMAGE_SIZE
/// bytes of them, into client memory or the pixel pack buffer at offset
/// `out` (no alignment rule: they are bytes). The blocks it was given
/// come back as they were; a level not given so is encoded (`compress`).
/// GL_INVALID_OPERATION for a level that is not compressed or has no
/// image.
pub(super) fn get_compressed_tex_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, target: u32, level: i32, out: u32) {
    let blocks = with_current(ctx, thread, |c, _| {
        let face = target.wrapping_sub(super::textures::GL_TEXTURE_CUBE_MAP_POSITIVE_X);
        // GL_TEXTURE_1D, 2D, 3D, RECTANGLE, 1D_ARRAY, 2D_ARRAY, a cube map face.
        if !matches!(target, 0x0DE0 | 0x0DE1 | 0x806F | 0x84F5 | 0x8C18 | 0x8C1A) && face >= 6 {
            c.set_error(gl::GL_INVALID_ENUM);
            return None;
        }
        let Ok(level) = u32::try_from(level) else {
            c.set_error(gl::GL_INVALID_VALUE);
            return None;
        };
        let name = c.bound_to(super::textures::binding_target(target));
        let texture = c.textures.get(&name);
        let internal = texture.and_then(|t| t.level_image(level as usize)).map(|i| i.internal).filter(|&i| super::proxy::compressed_block_bytes(i).is_some());
        let (Some(t), Some(internal)) = (texture, internal) else {
            c.set_error(gl::GL_INVALID_OPERATION);
            return None;
        };
        let layers: Vec<u32> = if face < 6 { vec![face] } else { (0..t.layers_of(level as usize)).collect() };
        let mut data = Vec::new();
        for layer in layers {
            data.extend(t.layer_blocks(level, layer, internal)?);
        }
        let buffer = pixel_buffer(c, false);
        if buffer != 0 {
            if let Err(error) = check_pixel_buffer(c, buffer, out, data.len(), None) {
                c.set_error(error);
                return None;
            }
        }
        Some((buffer, data))
    })
    .flatten();
    let Some((buffer, data)) = blocks else { return };
    write_packed(ctx, memory, thread, out, buffer, data.len(), |bytes| bytes.copy_from_slice(&data));
}

/// Whether integer internal format `internal` is a signed one (GL_R8I,
/// GL_RGBA32I...; the unsigned ones are GL_..UI).
fn signed_integer_format(internal: u32) -> bool {
    matches!(internal, 0x8D82..=0x8D8F) || ((0x8231..=0x823C).contains(&internal) && internal % 2 == 1)
}

/// glGetTexImage (OpenGL 2.1 section 6.1.4): level `level` of the
/// texture bound to `target` (a cube map's face by its own), its whole
/// image with its border, its texels assigned to R, G, B and A as table
/// 6.1 says (a luminance texture's L in R) and packed like glReadPixels'
/// pixels, without the pixel transfer; a 3D image's slices (an array's
/// layers) with GL_PACK_IMAGE_HEIGHT and GL_PACK_SKIP_IMAGES too; a
/// depth-stencil texture's depth and stencil as GL_DEPTH_STENCIL (GL 3.0);
/// into client memory or the pixel pack buffer.
fn get_tex_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, a: &Args) {
    use super::packing::{self, Pack, Value};
    use super::textures::{is_float_format, is_integer_format, Kind};
    let (target, level, format, kind, out) = (a.u(0), a.i(1), a.u(2), a.u(3), a.u(4));
    let image = with_current(ctx, thread, |c, client| {
        let face = target.wrapping_sub(super::textures::GL_TEXTURE_CUBE_MAP_POSITIVE_X);
        // GL_TEXTURE_1D, 2D, 3D, RECTANGLE, 1D_ARRAY, 2D_ARRAY, a cube map face.
        if !matches!(target, 0x0DE0 | 0x0DE1 | 0x806F | 0x84F5 | 0x8C18 | 0x8C1A) && face >= 6 {
            c.set_error(gl::GL_INVALID_ENUM);
            return None;
        }
        let Ok(level) = usize::try_from(level) else {
            c.set_error(gl::GL_INVALID_VALUE);
            return None;
        };
        if let Err(error) = packing::check(format, kind) {
            c.set_error(error);
            return None;
        }
        let (plain, integer) = packing::plain(format);
        if matches!(plain, packing::GL_COLOR_INDEX | packing::GL_STENCIL_INDEX) {
            c.set_error(gl::GL_INVALID_ENUM);
            return None;
        }
        let name = c.bound_to(super::textures::binding_target(target));
        // A level it has no image of: nothing written.
        let internal = c.textures.get(&name)?.level_image(level)?.internal;
        let depth = packing::is_depth(internal);
        let has_stencil = super::proxy::component_sizes(internal)[7] > 0;
        let integer_texture = is_integer_format(internal);
        // A colour format of a depth texture or the other way round, an
        // integer format of a texture that is not one or the other way
        // round; GL_DEPTH_STENCIL of a texture without stencil (GL 3.0
        // section 6.1.4).
        let depth_format = matches!(plain, packing::GL_DEPTH_COMPONENT | packing::GL_DEPTH_STENCIL);
        if depth != depth_format || integer != integer_texture || (plain == packing::GL_DEPTH_STENCIL && !has_stencil) {
            c.set_error(gl::GL_INVALID_OPERATION);
            return None;
        }
        let t = c.textures.get(&name)?;
        let ([w, h, d], texels) = t.image_with_border(level, (face < 6).then_some(face));
        let three_d = matches!(t.kind(), Kind::D3 | Kind::Array2);
        let span = Pack { store: &client.pack, size: [w, h, d], format, kind, three_d }.span();
        let buffer = match pack_buffer(c, out, span, kind) {
            Ok(buffer) => buffer,
            Err(error) => {
                c.set_error(error);
                return None;
            }
        };
        if plain == packing::GL_DEPTH_STENCIL {
            // The stencil kept with the level (zero where none was given
            // or around a border).
            let n = (w * h * d) as usize;
            let plane = n.max(1);
            let stencil: Vec<u8> = match t.stencil_of(level) {
                Some(s) if t.border_of(level) == 0 && face < 6 => s.get(face as usize * plane..(face as usize + 1) * plane).map(<[u8]>::to_vec).unwrap_or_default(),
                Some(s) if t.border_of(level) == 0 => s.to_vec(),
                _ => Vec::new(),
            };
            let pairs = texels.iter().enumerate().map(|(i, t)| (t[0], i64::from(stencil.get(i).copied().unwrap_or(0)))).collect();
            return Some(([w, h, d], ReadValues::DepthStencil(pairs), true, three_d, client.pack, buffer, span));
        }
        let one = if integer_texture { f32::from_bits(1) } else { 1.0 };
        let signed = signed_integer_format(internal);
        let groups: Vec<[Value; 4]> = texels
            .into_iter()
            .map(|texel| {
                let rgba = if depth { texel } else { packing::texture_rgba(internal, texel, one) };
                // L is R here (table 6.1 put a luminance texture's L in R).
                let (values, _) = packing::select(format, rgba, false);
                values.map(|v| match (integer_texture, signed) {
                    (true, true) => Value::Int(i64::from(v.to_bits() as i32)),
                    (true, false) => Value::Int(i64::from(v.to_bits())),
                    _ => Value::Norm(v),
                })
            })
            .collect();
        // A float texture's values are not clamped to [0, 1]: as floats
        // they stay as they are, as a normalized type they clamp to its
        // range ([-1, 1] for a signed one).
        let clamp = !is_float_format(internal);
        Some(([w, h, d], ReadValues::Colors(groups), clamp, three_d, client.pack, buffer, span))
    })
    .flatten();
    let Some((size, values, clamp, three_d, store, buffer, span)) = image else { return };
    let pack = Pack { store: &store, size, format, kind, three_d };
    write_packed(ctx, memory, thread, out, buffer, span, |bytes| match values {
        ReadValues::Colors(groups) => pack.colors(bytes, groups.into_iter(), clamp),
        ReadValues::Indices(indices) => pack.indices(bytes, indices.into_iter()),
        ReadValues::DepthStencil(pairs) => pack.depth_stencil(bytes, pairs.into_iter()),
    });
}

/// The command a call makes, reading what it points to.
fn command(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, name: &str, a: &Args) -> Option<Cmd> {
    if let Some((family, rest)) = family_of(name) {
        let pointer = rest.ends_with('v');
        let count = rest.chars().next()?.to_digit(10)? as usize;
        let kind = suffix_kind(name);
        let normalize = matches!(family, "glColor" | "glNormal") && !matches!(kind, GL_FLOAT | GL_DOUBLE);
        if family == "glRect" {
            let v: Vec<f32> = if pointer {
                let mut v = read_values(memory, a.u(0), kind, 2, false);
                v.extend(read_values(memory, a.u(1), kind, 2, false));
                v
            } else {
                (0..4).map(|i| a.f(i)).collect()
            };
            let corner = |x: f32, y: f32| {
                let mut vertex = with_current(ctx, thread, |c, _| c.current).unwrap_or(GlVertex {
                    position: [0.0; 4],
                    color: [1.0; 4],
                    texcoord: [0.0, 0.0, 0.0, 1.0],
                    normal: [0.0, 0.0, 1.0],
                    multi: [gl::NO_TEXCOORD; 7],
                    fog: 0.0,
                    edge: true,
                });
                vertex.position = [x, y, 0.0, 1.0];
                vertex
            };
            return Some(Cmd::Draw(gl::GL_POLYGON, vec![corner(v[0], v[1]), corner(v[2], v[1]), corner(v[2], v[3]), corner(v[0], v[3])]));
        }
        let values: Vec<f32> = if pointer {
            read_values(memory, a.u(0), kind, count, normalize)
        } else if normalize {
            (0..count).map(|i| normalize_int(a.u(i), kind)).collect()
        } else if matches!(kind, GL_FLOAT | GL_DOUBLE) {
            (0..count).map(|i| a.f(i)).collect()
        } else {
            (0..count).map(|i| int_value(a.u(i), kind)).collect()
        };
        let get = |i: usize, default: f32| values.get(i).copied().unwrap_or(default);
        return Some(match family {
            "glVertex" => Cmd::Vertex([get(0, 0.0), get(1, 0.0), if count > 2 { get(2, 0.0) } else { 0.0 }, if count > 3 { get(3, 1.0) } else { 1.0 }]),
            "glColor" => Cmd::Color([get(0, 0.0), get(1, 0.0), get(2, 0.0), if count > 3 { get(3, 1.0) } else { 1.0 }]),
            "glTexCoord" => Cmd::TexCoord([
                get(0, 0.0),
                if count > 1 { get(1, 0.0) } else { 0.0 },
                if count > 2 { get(2, 0.0) } else { 0.0 },
                if count > 3 { get(3, 1.0) } else { 1.0 },
            ]),
            "glNormal" => Cmd::Normal([get(0, 0.0), get(1, 0.0), get(2, 1.0)]),
            "glRasterPos" => Cmd::RasterPos([get(0, 0.0), get(1, 0.0), if count > 2 { get(2, 0.0) } else { 0.0 }, if count > 3 { get(3, 1.0) } else { 1.0 }]),
            // glEvalCoord.
            _ => Cmd::EvalCoord(get(0, 0.0), (count > 1).then(|| get(1, 0.0))),
        });
    }
    Some(match name {
        "glEnable" => Cmd::Enable(a.u(0), true),
        "glDisable" => Cmd::Enable(a.u(0), false),
        "glClearColor" => Cmd::ClearColor([a.f(0), a.f(1), a.f(2), a.f(3)]),
        "glClearDepth" => Cmd::ClearDepth(a.f(0)),
        "glClearStencil" => Cmd::ClearStencil(a.u(0)),
        "glClear" => Cmd::Clear(a.u(0)),
        "glViewport" => Cmd::Viewport([a.i(0), a.i(1), a.i(2), a.i(3)]),
        "glScissor" => Cmd::Scissor([a.i(0), a.i(1), a.i(2), a.i(3)]),
        "glDepthRange" => Cmd::DepthRange(a.f(0), a.f(1)),
        "glMatrixMode" => Cmd::MatrixMode(a.u(0)),
        "glLoadIdentity" => Cmd::LoadIdentity,
        "glLoadMatrixf" | "glLoadMatrixd" => Cmd::LoadMatrix(matrix_at(memory, a.u(0), name.ends_with('d'))),
        "glMultMatrixf" | "glMultMatrixd" => Cmd::MultMatrix(matrix_at(memory, a.u(0), name.ends_with('d'))),
        "glPushMatrix" => Cmd::PushMatrix,
        "glPopMatrix" => Cmd::PopMatrix,
        "glRotatef" | "glRotated" => Cmd::MultMatrix(gl::rotate(a.f(0), a.f(1), a.f(2), a.f(3))),
        "glTranslatef" | "glTranslated" => Cmd::MultMatrix(gl::translate(a.f(0), a.f(1), a.f(2))),
        "glScalef" | "glScaled" => Cmd::MultMatrix(gl::scale(a.f(0), a.f(1), a.f(2))),
        "glFrustum" => Cmd::MultMatrix(gl::frustum(a.d(0), a.d(1), a.d(2), a.d(3), a.d(4), a.d(5))),
        "glOrtho" => Cmd::MultMatrix(gl::ortho(a.d(0), a.d(1), a.d(2), a.d(3), a.d(4), a.d(5))),
        "glBegin" => Cmd::Begin(a.u(0)),
        "glEnd" => Cmd::End,
        "glDepthFunc" => Cmd::DepthFunc(a.u(0)),
        "glDepthMask" => Cmd::DepthMask(a.u(0) & 0xFF != 0),
        "glColorMask" => Cmd::ColorMask([a.u(0) & 0xFF != 0, a.u(1) & 0xFF != 0, a.u(2) & 0xFF != 0, a.u(3) & 0xFF != 0]),
        "glBlendFunc" => Cmd::BlendFunc(a.u(0), a.u(1), a.u(0), a.u(1)),
        "glBlendFuncSeparate" => Cmd::BlendFunc(a.u(0), a.u(1), a.u(2), a.u(3)),
        "glBlendEquation" | "glBlendEquationEXT" => Cmd::BlendEquation(a.u(0)),
        "glBlendColor" | "glBlendColorEXT" => Cmd::BlendColor([a.f(0), a.f(1), a.f(2), a.f(3)]),
        "glCullFace" => Cmd::CullFace(a.u(0)),
        "glFrontFace" => Cmd::FrontFace(a.u(0)),
        "glShadeModel" => Cmd::ShadeModel(a.u(0)),
        "glAlphaFunc" => Cmd::AlphaFunc(a.u(0), a.f(1)),
        "glPolygonMode" => Cmd::PolygonMode(a.u(0), a.u(1)),
        "glPointSize" => Cmd::PointSize(a.f(0)),
        "glLineWidth" => Cmd::LineWidth(a.f(0)),
        "glBindTexture" | "glBindTextureEXT" if a.u(0) == gl::GL_TEXTURE_2D => Cmd::BindTexture(a.u(1)),
        "glBindTexture" | "glBindTextureEXT" => Cmd::BindTextureTo(a.u(0), a.u(1)),
        "glTexParameteri" | "glTexParameterf" if a.u(0) == gl::GL_TEXTURE_2D => Cmd::TexParameter(a.u(1), [a.f(2), 0.0, 0.0, 0.0]),
        "glTexParameteri" | "glTexParameterf" => Cmd::TexParameterOf(a.u(0), a.u(1), [a.f(2), 0.0, 0.0, 0.0]),
        "glTexParameteriv" | "glTexParameterfv" => {
            let float = name.ends_with("fv");
            let n = param_count(a.u(1));
            // An integer border colour maps the whole range onto [-1, 1].
            let colour = !float && a.u(1) == gl::GL_TEXTURE_BORDER_COLOR;
            let v = read_values(memory, a.u(2), if float { GL_FLOAT } else { GL_INT }, n, colour);
            let mut out = [0.0; 4];
            out[..n].copy_from_slice(&v);
            if a.u(0) == gl::GL_TEXTURE_2D {
                Cmd::TexParameter(a.u(1), out)
            } else {
                Cmd::TexParameterOf(a.u(0), a.u(1), out)
            }
        }
        "glTexEnvi" | "glTexEnvf" => Cmd::TexEnv(a.u(1), [a.f(2), 0.0, 0.0, 0.0]),
        "glTexEnviv" | "glTexEnvfv" => Cmd::TexEnv(a.u(1), vector(memory, a.u(2), a.u(1), name.ends_with("fv"))),
        "glTexImage2D" | "glTexImage1D" => {
            let two = name == "glTexImage2D";
            let (target, level, internal, width) = (a.u(0), a.u(1), a.u(2), a.u(3));
            let (height, border, format, kind, pixels) = if two { (a.u(4), a.i(5), a.u(6), a.u(7), a.u(8)) } else { (1, a.i(4), a.u(5), a.u(6), a.u(7)) };
            // An image past GL_MAX_TEXTURE_SIZE, a negative size, a bad
            // level or border: an error, nothing uploaded (section 3.8.1).
            if let Some(error) = super::proxy::tex_image_error(if two { 2 } else { 1 }, target, level as i32, [width as i32, height as i32, 1], border) {
                return Some(Cmd::Error(error));
            }
            // A bordered image keeps its border apart (`borders`); a
            // depth one keeps its depth as floats.
            let plain = target == gl::GL_TEXTURE_2D
                && border == 0
                && !super::textures::is_float_format(internal)
                && !super::textures::is_integer_format(internal)
                && !super::packing::is_depth(internal)
                && !matches!(format, super::packing::GL_DEPTH_COMPONENT | super::packing::GL_DEPTH_STENCIL);
            let image = if plain {
                let store = unpack_store(ctx, thread);
                let unpack = super::packing::Unpack { store: &store, size: [width, height, 1], format, kind, three_d: false };
                match unpack_texels(ctx, memory, thread, pixels, &unpack, internal, false) {
                    Ok(texels) => Cmd::TexImage(level, width, height, texels),
                    Err(error) => return Some(Cmd::Error(error)),
                }
            } else {
                match tex_upload(ctx, memory, thread, target, level, internal, [width, height, 1], None, format, kind, pixels) {
                    Cmd::Error(error) => return Some(Cmd::Error(error)),
                    cmd => with_border(cmd, border as u32),
                }
            };
            // The image, then its internal format and border.
            with_current(ctx, thread, |c, _| c.command(image));
            Cmd::TexLevelFormat(target, level, internal, border as u32)
        }
        "glTexSubImage2D" if a.u(0) != gl::GL_TEXTURE_2D || bound_keeps_floats(ctx, thread) || matches!(a.u(6), super::packing::GL_DEPTH_COMPONENT | super::packing::GL_DEPTH_STENCIL) => {
            let (target, level, x, y, width, height, format, kind, pixels) = (a.u(0), a.u(1), a.i(2), a.i(3), a.u(4), a.u(5), a.u(6), a.u(7), a.u(8));
            tex_upload(ctx, memory, thread, target, level, 0, [width.min(8192), height.min(8192), 1], Some([x, y, 0]), format, kind, pixels)
        }
        "glTexSubImage1D" => {
            // (target, level, xoffset, width, format, type, pixels).
            let (target, level, x, width, format, kind, pixels) = (a.u(0), a.u(1), a.i(2), a.u(3), a.u(4), a.u(5), a.u(6));
            tex_upload(ctx, memory, thread, target, level, 0, [width.min(8192), 1, 1], Some([x, 0, 0]), format, kind, pixels)
        }
        "glTexSubImage2D" => {
            let (level, x, y, width, height, format, kind, pixels) = (a.u(1), a.i(2), a.i(3), a.u(4), a.u(5), a.u(6), a.u(7), a.u(8));
            let store = unpack_store(ctx, thread);
            let (width, height) = (width.min(8192), height.min(8192));
            let unpack = super::packing::Unpack { store: &store, size: [width, height, 1], format, kind, three_d: false };
            match unpack_texels(ctx, memory, thread, pixels, &unpack, 0x1908, true) {
                Ok(texels) => {
                    if frames::trace() {
                        frames::uploaded(&texels);
                    }
                    Cmd::TexSubImage(level, x, y, width, height, texels)
                }
                Err(error) => Cmd::Error(error),
            }
        }
        "glFogf" | "glFogi" => Cmd::Fog(a.u(0), [a.f(1), 0.0, 0.0, 0.0]),
        "glFogfv" | "glFogiv" => Cmd::Fog(a.u(0), vector(memory, a.u(1), a.u(0), name.ends_with("fv"))),
        "glTexGeni" | "glTexGenf" | "glTexGend" => Cmd::TexGen(a.u(0), a.u(1), [a.f(2), 0.0, 0.0, 0.0]),
        "glTexGeniv" | "glTexGenfv" | "glTexGendv" => {
            let kind = match name {
                "glTexGendv" => GL_DOUBLE,
                "glTexGenfv" => GL_FLOAT,
                _ => GL_INT,
            };
            let n = if matches!(a.u(1), 0x2501 | 0x2502) { 4 } else { 1 };
            let v = read_values(memory, a.u(2), kind, n, false);
            let mut out = [0.0; 4];
            out[..n].copy_from_slice(&v);
            Cmd::TexGen(a.u(0), a.u(1), out)
        }
        "glStencilFunc" => Cmd::StencilFunc(0x0408, a.u(0), a.i(1), a.u(2)),
        "glStencilOp" => Cmd::StencilOp(0x0408, a.u(0), a.u(1), a.u(2)),
        "glStencilMask" => Cmd::StencilMask(0x0408, a.u(0)),
        "glLogicOp" => Cmd::LogicOp(a.u(0)),
        "glLineStipple" => Cmd::LineStipple(a.u(0), a.u(1) as u16),
        "glPolygonStipple" => {
            // Unpacked as glDrawPixels of a 32 x 32 GL_COLOR_INDEX
            // GL_BITMAP (section 3.5.6), so under the unpack modes and
            // from a pixel buffer: 32 rows of 32 bits, bottom first, the
            // leftmost pixel the most significant bit of each row's
            // first byte once unpacked.
            let store = unpack_store(ctx, thread);
            let unpack = super::packing::Unpack { store: &store, size: [32, 32, 1], format: super::packing::GL_COLOR_INDEX, kind: super::packing::GL_BITMAP, three_d: false };
            let bytes = match unpack_raw(ctx, memory, thread, a.u(0), unpack.span(), None) {
                Ok(bytes) => bytes.unwrap_or_default(),
                Err(error) => return Some(Cmd::Error(error)),
            };
            let bits = if bytes.is_empty() { vec![0xFF; 128] } else { unpack.bitmap_rows(&bytes) };
            let rows = (0..32).map(|r| u32::from_be_bytes(core::array::from_fn(|i| bits[r * 4 + i]))).collect();
            Cmd::PolygonStipple(rows)
        }
        "glMap1d" | "glMap1f" | "glMap2d" | "glMap2f" => {
            let double = name.ends_with('d');
            let target = a.u(0);
            // (u1, u2, stride, order), and a 2D map's (v1, v2, stride,
            // order) after them; then the points.
            let u = (a.d(1), a.d(2), a.i(3), a.i(4));
            let (v, points) = if name.starts_with("glMap2") { (Some((a.d(5), a.d(6), a.i(7), a.i(8))), a.u(9)) } else { (None, a.u(5)) };
            Cmd::Map(target, read_map(memory, target, u, v, points, double))
        }
        "glAccum" => Cmd::Accum(a.u(0), a.f(1)),
        "glClearAccum" => Cmd::ClearAccum([a.f(0), a.f(1), a.f(2), a.f(3)]),
        "glPixelZoom" => Cmd::PixelZoom(a.f(0), a.f(1)),
        "glPixelTransferf" | "glPixelTransferi" => Cmd::PixelTransfer(a.u(0), a.f(1)),
        "glPixelMapfv" | "glPixelMapuiv" | "glPixelMapusv" => {
            let (map, size, at) = (a.u(0), a.i(1), a.u(2));
            // One past the largest table, so a size too large is an error.
            let n = size.clamp(0, super::pixels::MAX_PIXEL_MAP as i32 + 1) as usize;
            let color = super::pixels::is_color_map(map);
            let width = if name == "glPixelMapusv" { 2 } else { 4 };
            // From the pixel unpack buffer when one is bound, `at` an
            // offset (the pixel storage modes do not apply).
            let bytes = match unpack_raw(ctx, memory, thread, at, n * width, Some(width)) {
                Ok(bytes) => bytes.unwrap_or_default(),
                Err(error) => return Some(Cmd::Error(error)),
            };
            let values: Vec<f32> = bytes
                .chunks_exact(width)
                .map(|b| match name {
                    "glPixelMapfv" => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                    "glPixelMapuiv" => {
                        let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                        if color { (f64::from(v) / 4_294_967_295.0) as f32 } else { v as f32 }
                    }
                    _ => {
                        let v = u16::from_le_bytes([b[0], b[1]]);
                        if color { f32::from(v) / 65535.0 } else { f32::from(v) }
                    }
                })
                .collect();
            Cmd::PixelMap(map, values)
        }
        "glCopyPixels" => {
            if a.i(2) < 0 || a.i(3) < 0 {
                return Some(Cmd::Error(gl::GL_INVALID_VALUE));
            }
            // (A copy is no larger than a texture may be: 8192 x 8192 was
            // 64 Mi pixels made several times over, #351.)
            Cmd::CopyPixels(a.i(0), a.i(1), a.u(2).min(super::proxy::MAX_TEXTURE_SIZE), a.u(3).min(super::proxy::MAX_TEXTURE_SIZE), a.u(4))
        }
        "glDrawBuffer" => Cmd::DrawBuffers(vec![a.u(0)]),
        "glReadBuffer" => Cmd::ReadBuffer(a.u(0)),
        "glLightf" | "glLighti" => Cmd::Light(a.u(0), a.u(1), [a.f(2), 0.0, 0.0, 0.0]),
        "glLightfv" | "glLightiv" => Cmd::Light(a.u(0), a.u(1), vector(memory, a.u(2), a.u(1), name.ends_with("fv"))),
        "glMaterialf" | "glMateriali" => Cmd::Material(a.u(0), a.u(1), [a.f(2), 0.0, 0.0, 0.0]),
        "glMaterialfv" | "glMaterialiv" => Cmd::Material(a.u(0), a.u(1), vector(memory, a.u(2), a.u(1), name.ends_with("fv"))),
        "glLightModelf" | "glLightModeli" => Cmd::LightModel(a.u(0), [a.f(1), 0.0, 0.0, 0.0]),
        "glLightModelfv" | "glLightModeliv" => Cmd::LightModel(a.u(0), vector(memory, a.u(1), a.u(0), name.ends_with("fv"))),
        "glColorMaterial" => Cmd::ColorMaterial(a.u(0), a.u(1)),
        "glCallList" => Cmd::CallList(a.u(0)),
        "glDrawArrays" | "glDrawArraysEXT" if modern_draw(ctx, thread) => {
            super::modern::draw(ctx, memory, thread, a.u(0), super::modern::Indices::Range(a.u(1), a.u(2)), 1, 0)
        }
        "glDrawElements" | "glDrawRangeElements" if modern_draw(ctx, thread) => {
            let (mode, count, kind, at) = if name == "glDrawElements" { (a.u(0), a.u(1), a.u(2), a.u(3)) } else { (a.u(0), a.u(3), a.u(4), a.u(5)) };
            super::modern::draw(ctx, memory, thread, mode, super::modern::Indices::Elements(count, kind, at), 1, 0)
        }
        "glDrawArrays" | "glDrawArraysEXT" => {
            let (mode, first, count) = (a.u(0), a.u(1), a.u(2));
            let vertices = with_current_vertices(ctx, memory, thread, (first..first.saturating_add(count.min(1 << 20))).collect());
            Cmd::Draw(mode, vertices)
        }
        "glDrawElements" | "glDrawRangeElements" => {
            let (mode, count, kind, at) = if name == "glDrawElements" { (a.u(0), a.u(1), a.u(2), a.u(3)) } else { (a.u(0), a.u(3), a.u(4), a.u(5)) };
            let size = type_size(kind);
            let indices: Vec<u32> = (0..count.min(1 << 20)).map(|i| read_component(memory, at + i * size, kind, false) as u32).collect();
            let vertices = with_current_vertices(ctx, memory, thread, indices);
            Cmd::Draw(mode, vertices)
        }
        "glArrayElement" => {
            let vertices = with_current_vertices(ctx, memory, thread, vec![a.u(0)]);
            match vertices.first() {
                Some(v) => {
                    // Its attributes become current, then the vertex.
                    let v = *v;
                    with_current(ctx, thread, |c, _| {
                        c.command(Cmd::Color(v.color));
                        c.command(Cmd::TexCoord(v.texcoord));
                        c.command(Cmd::Normal(v.normal));
                    });
                    Cmd::Vertex(v.position)
                }
                None => Cmd::Nop,
            }
        }
        "glActiveTexture" | "glActiveTextureARB" => Cmd::ActiveTexture(a.u(0)),
        "glDrawPixels" => {
            use super::packing::{self, GL_DEPTH_COMPONENT, GL_DEPTH_STENCIL};
            if a.i(0) < 0 || a.i(1) < 0 {
                return Some(Cmd::Error(gl::GL_INVALID_VALUE));
            }
            let (width, height, format, kind, pixels) = (a.u(0).min(8192), a.u(1).min(8192), a.u(2), a.u(3), a.u(4));
            if let Err(error) = packing::check(format, kind) {
                return Some(Cmd::Error(error));
            }
            let store = unpack_store(ctx, thread);
            let unpack = packing::Unpack { store: &store, size: [width, height, 1], format, kind, three_d: false };
            // Depth, and GL 3.0's depth with stencil (#327): the values
            // themselves, not grey colours.
            let (plain, _) = packing::plain(format);
            if matches!(plain, GL_DEPTH_COMPONENT | GL_DEPTH_STENCIL) {
                let bytes = match unpack_bytes(ctx, memory, thread, &unpack, pixels) {
                    Ok(Some(bytes)) => bytes,
                    Ok(None) => return Some(Cmd::Nop),
                    Err(error) => return Some(Cmd::Error(error)),
                };
                if plain == GL_DEPTH_STENCIL {
                    let pairs = unpack.depth_stencil(&bytes);
                    let depths = pairs.iter().map(|p| p.0).collect();
                    return Some(Cmd::DrawDepth(width, height, depths, Some(pairs.iter().map(|p| i64::from(p.1)).collect())));
                }
                let depths = super::textures::decode_floats(&bytes, &unpack.layout(), [width, height, 1], format, kind, false).into_iter().map(|f| f[0]).collect();
                return Some(Cmd::DrawDepth(width, height, depths, None));
            }
            if matches!(format, super::pixels::GL_COLOR_INDEX | super::pixels::GL_STENCIL_INDEX) {
                let indices = match unpack_bytes(ctx, memory, thread, &unpack, pixels) {
                    Ok(bytes) => unpack.indices(bytes.as_deref().unwrap_or(&[])),
                    Err(error) => return Some(Cmd::Error(error)),
                };
                return Some(Cmd::DrawIndices(format == super::pixels::GL_STENCIL_INDEX, width, height, indices));
            }
            match unpack_texels(ctx, memory, thread, pixels, &unpack, 0x1908, false) {
                Ok(texels) => Cmd::DrawPixels(width, height, texels),
                Err(error) => Cmd::Error(error),
            }
        }
        "glBitmap" => {
            let (width, height, pointer) = (a.u(0).min(4096), a.u(1).min(4096), a.u(6));
            // Unpacked as glDrawPixels of GL_COLOR_INDEX GL_BITMAP
            // (section 3.7): every unpack mode, GL_UNPACK_LSB_FIRST
            // too, and a pixel buffer's offset.
            let store = unpack_store(ctx, thread);
            let unpack = super::packing::Unpack { store: &store, size: [width, height, 1], format: super::packing::GL_COLOR_INDEX, kind: super::packing::GL_BITMAP, three_d: false };
            let bits = match unpack_raw(ctx, memory, thread, pointer, unpack.span(), None) {
                Ok(Some(bytes)) => unpack.bitmap_rows(&bytes),
                Ok(None) => Vec::new(),
                Err(error) => return Some(Cmd::Error(error)),
            };
            Cmd::Bitmap(super::pixels::Bitmap { width, height, origin: (a.f(2), a.f(3)), advance: (a.f(4), a.f(5)), bits })
        }
        "glPolygonOffset" => Cmd::PolygonOffset(a.f(0), a.f(1)),
        "glCopyTexImage2D" | "glCopyTexSubImage2D" => {
            // (target, level, internal, x, y, w, h, border) and
            // (target, level, xoffset, yoffset, x, y, w, h).
            let whole = name == "glCopyTexImage2D";
            let (level, x0, y0, x, y, w, h) = if whole {
                (a.u(1), 0, 0, a.i(3), a.i(4), a.u(5), a.u(6))
            } else {
                (a.u(1), a.i(2), a.i(3), a.i(4), a.i(5), a.u(6), a.u(7))
            };
            let target = a.u(0);
            // A whole image's checks are glTexImage2D's (section 3.8.2).
            let border = a.i(7);
            if whole {
                if let Some(error) = super::proxy::tex_image_error(2, target, level as i32, [w as i32, h as i32, 1], border) {
                    return Some(Cmd::Error(error));
                }
            }
            let copy_border = if whole { border as u32 } else { 0 };
            with_current(ctx, thread, |c, _| {
                // A bordered image, or a part of a bordered level, goes
                // where its border is kept (`borders`).
                let bordered = copy_border != 0 || (!whole && c.textures.get(&c.bound_texture).is_some_and(|t| t.border_of(level as usize) > 0));
                // A depth texture's copy is of depth (`copy_to_target`).
                let depth = if whole { super::packing::is_depth(a.u(2)) } else { c.textures.get(&c.bound_texture).is_some_and(|t| super::packing::is_depth(t.internal)) };
                if target == gl::GL_TEXTURE_2D && !bordered && !depth {
                    c.copy_to_texture(level, x0, y0, x, y, w.min(super::proxy::MAX_TEXTURE_SIZE), h.min(super::proxy::MAX_TEXTURE_SIZE), whole)
                } else {
                    // A cube map's face, a rectangle, a 1D array's layers.
                    let (internal, offset) = if whole { (Some(a.u(2)), None) } else { (None, Some([x0, y0, 0])) };
                    c.copy_to_target(target, level, internal, offset, x, y, w.min(super::proxy::MAX_TEXTURE_SIZE), h.min(super::proxy::MAX_TEXTURE_SIZE), copy_border)
                }
            });
            // The image, then its internal format and border.
            if whole {
                Cmd::TexLevelFormat(target, level, a.u(2), border as u32)
            } else {
                Cmd::Nop
            }
        }
        "glCopyTexImage1D" | "glCopyTexSubImage1D" => {
            // (target, level, internal, x, y, width, border) and
            // (target, level, xoffset, x, y, width): a row of the read
            // framebuffer.
            let (target, level) = (a.u(0), a.u(1));
            let (internal, offset, x, y, w, border) = if name == "glCopyTexImage1D" {
                (Some(a.u(2)), None, a.i(3), a.i(4), a.u(5), a.u(6))
            } else {
                (None, Some([a.i(2), 0, 0]), a.i(3), a.i(4), a.u(5), 0)
            };
            with_current(ctx, thread, |c, _| {
                if target != super::textures::GL_TEXTURE_1D {
                    return c.set_error(gl::GL_INVALID_ENUM);
                }
                c.copy_to_target(target, level, internal, offset, x, y, w.min(super::proxy::MAX_TEXTURE_SIZE), 1, border)
            });
            Cmd::Nop
        }
        "glInitNames" => Cmd::InitNames,
        "glPushName" => Cmd::PushName(a.u(0)),
        "glPopName" => Cmd::PopName,
        "glLoadName" => Cmd::LoadName(a.u(0)),
        "glPassThrough" => Cmd::PassThrough(a.f(0)),
        "glEdgeFlag" => Cmd::EdgeFlag(a.u(0) & 0xFF != 0),
        "glEdgeFlagv" => Cmd::EdgeFlag(memory.read_bytes(a.u(0), 1).and_then(|b| b.first().copied()).unwrap_or(1) != 0),
        "glClipPlane" => {
            let bytes = memory.read_bytes(a.u(1), 32).unwrap_or_default();
            let equation: [f64; 4] = core::array::from_fn(|i| bytes.get(i * 8..i * 8 + 8).map_or(0.0, |b| f64::from_le_bytes(b.try_into().unwrap_or([0; 8]))));
            Cmd::ClipPlane(a.u(0), equation)
        }
        "glMapGrid1d" | "glMapGrid1f" => Cmd::MapGrid((a.i(0), a.f(1), a.f(2)), None),
        "glMapGrid2d" | "glMapGrid2f" => Cmd::MapGrid((a.i(0), a.f(1), a.f(2)), Some((a.i(3), a.f(4), a.f(5)))),
        "glEvalMesh1" => Cmd::EvalMesh1(a.u(0), a.i(1), a.i(2)),
        "glEvalMesh2" => Cmd::EvalMesh2(a.u(0), (a.i(1), a.i(2)), (a.i(3), a.i(4))),
        "glEvalPoint1" => Cmd::EvalPoint(a.i(0), None),
        "glEvalPoint2" => Cmd::EvalPoint(a.i(0), Some(a.i(1))),
        "glHint"
        | "glIndexMask" | "glClearIndex"
        | "glPrioritizeTextures" => {
            if trace() {
                eprintln!("[gl] {name}: no effect");
            }
            Cmd::Nop
        }
        _ => return None,
    })
}

/// glMap1 / glMap2's map: `u` (and a 2D map's `v`) as (first, last,
/// stride, order), control points at `at` (doubles or floats), or the
/// error the arguments are.
fn read_map(
    memory: &mut dyn GuestMemory,
    target: u32,
    u: (f64, f64, i32, i32),
    v: Option<(f64, f64, i32, i32)>,
    at: u32,
    double: bool,
) -> Result<super::fixed::EvalMap, u32> {
    use super::fixed::{map_components, map_is_2d, MAX_EVAL_ORDER};
    let k = map_components(target).filter(|_| map_is_2d(target) == v.is_some()).ok_or(gl::GL_INVALID_ENUM)?;
    let dims: Vec<(f64, f64, i32, i32)> = core::iter::once(u).chain(v).collect();
    if dims.iter().any(|&(first, last, stride, order)| first == last || stride < k as i32 || order < 1 || order > MAX_EVAL_ORDER as i32) {
        return Err(gl::GL_INVALID_VALUE);
    }
    let size = if double { 8 } else { 4 };
    let read = |memory: &mut dyn GuestMemory, index: u32| -> f64 {
        let at = at.wrapping_add(index * size);
        if double {
            memory.read_u64(at).map_or(0.0, f64::from_bits)
        } else {
            memory.read_u32(at).map_or(0.0, |b| f64::from(f32::from_bits(b)))
        }
    };
    let (u_order, u_stride) = (u.3 as u32, u.2 as u32);
    let (v_order, v_stride) = v.map_or((1, 0), |v| (v.3 as u32, v.2 as u32));
    let mut points = Vec::with_capacity((u_order * v_order) as usize * k);
    for i in 0..u_order {
        for j in 0..v_order {
            for c in 0..k as u32 {
                points.push(read(memory, i * u_stride + j * v_stride + c));
            }
        }
    }
    Ok(super::fixed::EvalMap {
        domain: dims.iter().flat_map(|d| [d.0, d.1]).collect(),
        order: dims.iter().map(|d| d.3 as u32).collect(),
        points,
    })
}

/// Whether the bound 2D texture keeps float texels (its sub-images go
/// through `tex_upload`).
fn bound_keeps_floats(ctx: &ApiContext, thread: u32) -> bool {
    with_current(ctx, thread, |c, _| c.textures.get(&c.bound_texture).is_some_and(|t| t.floats.is_some())).unwrap_or(false)
}

/// A texture upload of any target and format (`textures::TexUpload`):
/// `size` texels (width, height, depth) of `format` and `kind` at
/// `pixels` under the unpack modes (a 3D or array image's with
/// GL_UNPACK_IMAGE_HEIGHT and GL_UNPACK_SKIP_IMAGES), bottom row first,
/// layers after each other; or the error it is (`Cmd::Error`).
#[allow(clippy::too_many_arguments)]
pub(super) fn tex_upload(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    thread: u32,
    target: u32,
    level: u32,
    internal: u32,
    size: [u32; 3],
    offset: Option<[i32; 3]>,
    format: u32,
    kind: u32,
    pixels: u32,
) -> Cmd {
    use super::packing::{self, Unpack};
    let [width, height, depth] = size;
    let size = [width, height, depth.max(1)];
    let (store, internal) = with_current(ctx, thread, |c, client| {
        // A sub-image is in the texture's own format.
        let internal = if offset.is_some() { c.textures.get(&c.bound_to(target)).map_or(internal, |t| t.internal) } else { internal };
        (client.unpack, internal)
    })
    .unwrap_or((packing::PixelStore::default(), internal));
    // GL 3.0 section 3.8.1: depth (or depth and stencil) data for a
    // depth texture, and only for one.
    let depth_data = matches!(packing::plain(format).0, packing::GL_DEPTH_COMPONENT | packing::GL_DEPTH_STENCIL);
    let depth_texture = packing::is_depth(internal);
    let known = super::proxy::component_sizes(internal).iter().any(|&b| b > 0);
    if known && depth_data != depth_texture {
        return Cmd::Error(gl::GL_INVALID_OPERATION);
    }
    // GL_TEXTURE_3D and GL_TEXTURE_2D_ARRAY (and their proxies): the
    // image modes count.
    let three_d = matches!(target, 0x806F | 0x8070 | 0x8C1A | 0x8C1B);
    if too_many_texels(size) {
        return Cmd::Error(gl::GL_OUT_OF_MEMORY);
    }
    let unpack = Unpack { store: &store, size, format, kind, three_d };
    let bytes = match unpack_bytes(ctx, memory, thread, &unpack, pixels) {
        Ok(bytes) => bytes,
        Err(error) => return Cmd::Error(error),
    };
    let texels = texels_of(bytes.as_deref(), &unpack, internal);
    let integer = super::textures::is_integer_format(internal);
    let raw = bytes.as_deref().unwrap_or(&[]);
    let layout = unpack.layout();
    let mut stencil = None;
    let floats = if depth_texture {
        // Depth at full precision, as grey (what sampling it without a
        // comparison gives), clamped to [0, 1]; GL_DEPTH_STENCIL data's
        // stencil kept beside it.
        let depths: Vec<f32> = if bytes.is_none() {
            // No data: as far as the texels (white), depth 1.
            vec![1.0; texels.len()]
        } else if packing::is_depth_stencil_type(kind) {
            let groups = unpack.depth_stencil(raw);
            stencil = Some(groups.iter().map(|g| g.1).collect::<Vec<u8>>());
            groups.into_iter().map(|g| g.0).collect()
        } else {
            super::textures::decode_floats(raw, &layout, size, format, kind, false).into_iter().map(|f| f[0]).collect()
        };
        Some(depths.into_iter().map(|d| if d.is_nan() { 0.0 } else { d.clamp(0.0, 1.0) }).map(|d| [d, d, d, 1.0]).collect())
    } else if super::textures::is_float_format(internal) || integer {
        Some(super::textures::decode_floats(raw, &layout, size, format, kind, integer))
    } else {
        None
    };
    if frames::trace() {
        frames::uploaded(&texels);
    }
    Cmd::TexUpload(Box::new(super::textures::TexUpload { target, level, internal, size, offset, texels, floats, border: 0, stencil }))
}

/// A whole image's upload (`tex_upload`) with a border of `border`.
pub(super) fn with_border(mut cmd: Cmd, border: u32) -> Cmd {
    if let Cmd::TexUpload(up) = &mut cmd {
        up.border = border;
    }
    cmd
}

/// A parameter vector (glLightfv...); integer colours are normalized.
fn vector(memory: &mut dyn GuestMemory, at: u32, pname: u32, float: bool) -> [f32; 4] {
    let n = param_count(pname);
    let colour = n == 4 && pname != gl::GL_POSITION;
    let v = read_values(memory, at, if float { GL_FLOAT } else { GL_INT }, n, colour && !float);
    let mut out = [0.0; 4];
    out[..n].copy_from_slice(&v);
    out
}

/// Draws that go through `modern::draw`: with a program in use or an
/// array or element buffer bound.
fn modern_draw(ctx: &ApiContext, thread: u32) -> bool {
    with_current(ctx, thread, |c, client| {
        c.program_active()
            || super::modern::vao(c).element_buffer != 0
            || [client.vertex, client.color, client.texcoord, client.normal, client.edge].iter().any(|a| a.enabled && a.buffer != 0)
    })
    .unwrap_or(false)
}

fn with_current_vertices(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, indices: Vec<u32>) -> Vec<GlVertex> {
    let Some((current, client)) = with_current(ctx, thread, |c, client| {
        let arrays = Client { vertex: client.vertex, color: client.color, texcoord: client.texcoord, normal: client.normal, edge: client.edge, multi: client.multi, ..Client::default() };
        (c.current, arrays)
    }) else {
        return Vec::new();
    };
    indices.into_iter().filter_map(|i| array_vertex(memory, current, &client, i)).collect()
}
