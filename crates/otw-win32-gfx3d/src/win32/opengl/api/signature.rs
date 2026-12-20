//! Which functions the OpenGL DLLs have and each one's signature: its argument count and which arguments are floats or doubles.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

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
    super::super::modern::signature(name)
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
pub(super) fn family_of(name: &str) -> Option<(&'static str, &str)> {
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
pub(super) fn slots(sig: &str) -> usize {
    sig.chars().map(|c| if c == 'd' || c == 'q' { 2 } else { 1 }).sum()
}

/// The argument count the loader pops (32-bit) or reads (x64).
pub fn arg_count(name: &str, x64: bool) -> Option<usize> {
    let sig = signature(name)?;
    Some(if x64 { sig.len() } else { slots(sig) })
}
