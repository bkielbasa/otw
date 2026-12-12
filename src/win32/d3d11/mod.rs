//! Direct3D 11 and DXGI on OTW's software rasterizer, for 64-bit and
//! 32-bit programs: a software device like Windows' WARP (`api`, `com`),
//! its pipeline (`pipeline`, `format`, block-compressed textures in
//! `bc`, the fixed-function tessellator in `tessellator`) and the shader
//! bytecode (DXBC) interpreter its pipeline runs shaders with (`dxbc`).

pub mod api;
pub mod bc;
pub mod com;
pub mod dcomp;
pub mod dxbc;
pub mod format;
pub mod pipeline;
pub mod stats;
pub mod tessellator;

pub use api::{arg_count, arg_count32, call, handles};
