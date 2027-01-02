//! OpenGL (`opengl32.dll`, its WGL functions and GDI32's pixel-format
//! ones, and the GLU helpers of `glu32.dll`) on OTW's software
//! rasterizer.
//!
//! `opengl32.dll` exports OpenGL 1.1, Windows' own baseline: immediate
//! mode, vertex arrays, display lists, matrices, lighting, textures,
//! blending, the depth, alpha and scissor tests. Each context has a
//! framebuffer of the window's client size; SwapBuffers (or,
//! single-buffered, glFlush) draws it into the window like any GDI
//! picture. Every context reports OpenGL 3.3 (GLSL 3.30), a
//! compatibility one unless a core profile is asked for; what is
//! past 1.1 comes from wglGetProcAddress (`modern`): GLSL programs
//! (`glsl`, translated to the Direct3D 11 shader interpreter's programs
//! and run by `shading`), buffer, vertex array and framebuffer objects
//! (`objects`, `framebuffer`).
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
pub mod attrib;
pub mod borders;
pub mod clip;
pub mod compress;
pub mod context;
pub mod eval;
pub mod fixed;
pub mod fixed_draw;
pub mod framebuffer;
pub use otw_shader::glsl;
pub mod modern;
pub mod objects;
pub mod order;
pub mod packing;
pub mod pixels;
pub mod profile;
pub mod proxy;
pub mod replay;
pub mod select;
pub mod shading;
pub mod swizzle;
pub mod texbuffer;
pub mod textures;
mod glu;

pub use api::{arg_count, call, handles};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_dual;
#[cfg(test)]
mod tests_modern;
#[cfg(test)]
mod tests_provoking;
#[cfg(test)]
mod tests_quads;
#[cfg(test)]
mod tests_attrib;
#[cfg(test)]
mod tests_lists;
#[cfg(test)]
mod tests_eval;
#[cfg(test)]
mod tests_proxy;
#[cfg(test)]
mod tests_levels;
#[cfg(test)]
mod tests_limits;
#[cfg(test)]
mod tests_borders;
#[cfg(test)]
mod tests_fixed;
#[cfg(test)]
mod tests_clip;
#[cfg(test)]
mod tests_getters;
#[cfg(test)]
mod tests_gl13_15;
#[cfg(test)]
mod tests_gl20;
#[cfg(test)]
mod tests_multisample;
#[cfg(test)]
mod tests_packing;
#[cfg(test)]
mod tests_unpack;
#[cfg(test)]
mod tests_depth_pixels;
#[cfg(test)]
mod tests_compressed;
#[cfg(test)]
mod tests_pixel_ops;
#[cfg(test)]
mod tests_select;
#[cfg(test)]
mod tests_textures;
#[cfg(test)]
mod tests_timing;
#[cfg(test)]
mod tests_video;
#[cfg(test)]
mod tests_replay;
#[cfg(test)]
mod tests_egui;
#[cfg(test)]
mod tests_calls;
#[cfg(test)]
mod tests_plain;
#[cfg(test)]
mod tests_bands;
#[cfg(test)]
mod tests_spans;
#[cfg(test)]
mod tests_blit;
#[cfg(test)]
mod tests_high;
#[cfg(test)]
mod tests_swizzle;
#[cfg(test)]
mod tests_geometry;
#[cfg(test)]
mod tests_order;
