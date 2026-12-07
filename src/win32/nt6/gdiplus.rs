//! GDI+ for 64-bit programs: the flat API is `win32::gdiplus`'s, for
//! every ABI (floats in XMM or S registers by the function's signature).

pub use crate::win32::gdiplus::{arg_count, call, is_gdiplus};

/// GDI+'s objects live in `SharedState::gdiplus`.
#[derive(Debug, Default)]
pub struct State;
