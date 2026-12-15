//! Direct3D 11 and DXGI on OTW's software rasterizer, for 64-bit and
//! 32-bit programs: a software device like Windows' WARP (`api`, `com`),
//! its pipeline (`pipeline`, `format`, block-compressed textures in
//! `bc`, the fixed-function tessellator in `tessellator`) and the shader
//! bytecode (DXBC) interpreter its pipeline runs shaders with (`dxbc`).

pub mod api;
pub mod com;
pub mod dcomp;
pub mod pipeline;
pub mod stats;
pub mod video;
// The shader interpreter, formats and tessellator are the crate
// `otw-shader` (#402), here where they were.
pub use otw_shader::{bc, dxbc, format, tessellator};
#[cfg(test)]
mod compiled_shader_tests;

pub use api::{arg_count, arg_count32, call, handles};
