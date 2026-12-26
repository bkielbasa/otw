//! The window values the 32-bit Get/SetWindowLong of a 64-bit program
//! refuse (#2261).
//!
//! In a 64-bit process GWLP_WNDPROC (-4), GWLP_HINSTANCE (-6) and
//! GWLP_HWNDPARENT (-8) are pointers, and GetWindowLongA/W and
//! SetWindowLongA/W answer 0 with ERROR_INVALID_INDEX for them, changing
//! nothing; a 32-bit process's read and set them
//! (`scripts/windows-oracle/gui2261b.c`, part `winlong`, the same on
//! Server 2025 and 2022). GetWindowWord answers 0 with
//! ERROR_INVALID_INDEX for GWLP_WNDPROC and GWLP_HWNDPARENT in both.
//! OTW's set the low half: a window procedure of 0xDEADBEEF, called
//! when the window was destroyed.

pub const ERROR_INVALID_INDEX: u32 = 1413;

/// Whether `index` is a value only Get/SetWindowLongPtr reach in a
/// 64-bit process.
pub fn pointer_only(index: u32) -> bool {
    matches!(index as i32, -4 | -6 | -8)
}

/// Whether GetWindowWord refuses `index` (in either width).
pub fn no_word(index: u32) -> bool {
    matches!(index as i32, -4 | -8)
}

#[cfg(test)]
#[path = "long_index_tests.rs"]
mod tests;
