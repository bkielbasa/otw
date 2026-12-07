//! OpenGL (`opengl32.dll`, its WGL functions and GDI32's pixel-format
//! ones, and the GLU helpers of `glu32.dll`) on OTW's software
//! rasterizer.
//!
//! What a program gets is OpenGL 1.1, Windows' own baseline: immediate
//! mode, vertex arrays, display lists, matrices, lighting, textures
//! (base level), blending, the depth, alpha and scissor tests. Each
//! context has a framebuffer of the window's client size; SwapBuffers (or,
//! single-buffered, glFlush) draws it into the window like any GDI
//! picture. No shaders: programs that want OpenGL 2 or later see 1.1 and
//! take their fallbacks (ANGLE and Firefox go through Direct3D 11 on
//! Windows, see `win32::d3d11`).
//!
//! Arguments arrive raw: each function's signature (`api::signature`)
//! says which are integers or pointers, floats or doubles, for both the
//! 32-bit stack (a double is two slots) and the x64 registers (floats in
//! XMM0-3 by position).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod api;
pub mod context;
pub mod framebuffer;
pub mod glsl;
pub mod modern;
pub mod objects;
pub mod pixels;
pub mod shading;
mod glu;

pub use api::{arg_count, call, handles};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_modern;
