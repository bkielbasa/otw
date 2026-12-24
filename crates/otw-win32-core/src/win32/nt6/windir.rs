//! GetSystemWindowsDirectoryW and GetSystemWindowsDirectoryA, which the
//! Delphi run-time imports (#1850): the Windows folder all users of a
//! machine share, on a machine of one user its one Windows folder
//! (GetWindowsDirectory's, C:\WINDOWS).
//!
//! As Windows answered (testdata/mui1850-windows.txt): the length
//! without the NUL; with a buffer too small for the path and its NUL (or
//! none) the size needed, the buffer untouched.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

/// The Windows folder, as GetWindowsDirectoryA gives it.
pub const WINDOWS: &str = "C:\\WINDOWS";

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, "GetSystemWindowsDirectoryW" | "GetSystemWindowsDirectoryA").then_some(2)
}

pub fn call(_ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let wide = match name {
        "GetSystemWindowsDirectoryW" => true,
        "GetSystemWindowsDirectoryA" => false,
        _ => return None,
    };
    // (buffer, size in characters)
    let (buffer, size) = (a[0] as u32, a[1] as u32);
    let length = super::text_units(WINDOWS, wide);
    if buffer == 0 || size <= length {
        return Some(u64::from(length + 1));
    }
    super::write_text(memory, buffer, WINDOWS, wide);
    Some(u64::from(length))
}

#[cfg(test)]
#[path = "windir_tests.rs"]
mod tests;
