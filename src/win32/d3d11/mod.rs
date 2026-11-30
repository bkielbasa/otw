//! Direct3D 11 and DXGI on OTW's software rasterizer, for 64-bit
//! programs: a software device like Windows' WARP (`api`, `com`), its
//! pipeline (`pipeline`, `format`) and the shader bytecode (DXBC)
//! interpreter its pipeline runs shaders with (`dxbc`).

pub mod api;
pub mod com;
pub mod dxbc;
pub mod format;
pub mod pipeline;

pub use api::{arg_count, call, handles};
