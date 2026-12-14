//! The GPU code of OTW's Direct3D 11, OpenGL and HLSL compiler, as a
//! library of its own (#402): it uses nothing of OTW but `otw-platform`,
//! so a change here rebuilds this crate and what uses it, and its tests
//! build and run on their own (`cargo test -p otw-shader`).
//!
//! `otw-vm` re-exports the modules where they were before the split
//! (`win32::d3d11::{dxbc, bc, format, tessellator}`,
//! `win32::opengl::glsl`, `win32::raster`).

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;
// `format!`, `vec!`, ... and without std `eprintln!` and the like: the
// macros `otw-platform` exports at its root.
#[allow(unused_imports)]
#[macro_use]
extern crate otw_platform as otw_platform_macros;

/// What OTW needs from the system it runs on; every module names it `std`.
pub use ::otw_platform as platform;

/// Block-compressed textures (BC1-BC7): decoding.
pub mod bc;
/// Shader bytecode (DXBC): the container, its program and the interpreter.
pub mod dxbc;
/// DXGI formats: sizes, and texels to and from floats.
pub mod format;
/// GLSL: lexer, parser, types and the code generator to DXBC.
pub mod glsl;
/// The rasterizer: triangles, lines and points to fragments; sampling.
pub mod raster;
/// The fixed-function tessellator of hull and domain shaders.
pub mod tessellator;

/// The tests run on a heap that, like the bare-metal kernel's, refuses a
/// block too large to give, and counts a thread's allocations (#348).
#[cfg(test)]
#[global_allocator]
static TEST_HEAP: otw_platform::sized::TestHeap = otw_platform::sized::TestHeap;
