//! A path function given an empty name or NULL (#1915): Windows turns
//! the name into an NT path before anything is opened and fails there,
//! the same for 32- and 64-bit programs (`empty1915.c`, replayed by
//! `kernel32::empty_path_tests`). OTW's own path functions took "" for the
//! current folder: VS Code's Chromium opened "" for its ICU data, got the
//! folder and mapped it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_NAME: u32 = 123;
const INVALID: u32 = u32::MAX;

/// A function's (argument count, value, last error) when its path, its
/// first argument, is empty or NULL.
fn failure(name: &str) -> Option<(usize, u32, u32)> {
    let base = name.strip_suffix('A').or_else(|| name.strip_suffix('W'))?;
    Some(match base {
        "CreateFile" => (7, INVALID, ERROR_PATH_NOT_FOUND),
        "GetFileAttributes" => (1, INVALID, ERROR_PATH_NOT_FOUND),
        "GetFileAttributesEx" => (3, 0, ERROR_PATH_NOT_FOUND),
        "FindFirstFile" => (2, INVALID, ERROR_PATH_NOT_FOUND),
        "FindFirstFileEx" => (6, INVALID, ERROR_PATH_NOT_FOUND),
        "GetFullPathName" => (4, 0, ERROR_INVALID_NAME),
        "GetLongPathName" => (3, 0, ERROR_PATH_NOT_FOUND),
        "LoadLibrary" => (1, 0, ERROR_INVALID_PARAMETER),
        "LoadLibraryEx" => (3, 0, ERROR_INVALID_PARAMETER),
        "CreateDirectory" => (2, 0, ERROR_PATH_NOT_FOUND),
        "RemoveDirectory" | "DeleteFile" => (1, 0, ERROR_PATH_NOT_FOUND),
        "SetCurrentDirectory" => (1, 0, ERROR_INVALID_NAME),
        _ => return None,
    })
}

/// Whether the string at `at` (wide or not) is empty or NULL.
fn empty(memory: &mut dyn GuestMemory, at: u64, wide: bool) -> bool {
    let Ok(at) = u32::try_from(at) else {
        // (Above 4 GiB: a string there, not read here.)
        return false;
    };
    at == 0 || memory.read_bytes(at, if wide { 2 } else { 1 }).is_some_and(|unit| unit.iter().all(|&b| b == 0))
}

/// The call failed as Windows fails it, when `name` is a path function
/// and its path (`first`, its first argument) is empty or NULL.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, first: u64) -> Option<ApiOutcome> {
    let (count, value, error) = failure(name)?;
    if !empty(memory, first, name.ends_with('W')) {
        return None;
    }
    if std::env::var_os("OTW_TRACE_FILES").is_some() {
        eprintln!("[file] {name} of an empty name: error {error}");
    }
    ctx.shared.borrow_mut().last_error = error;
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn only_path_functions_of_an_empty_name_fail_here() {
        let ctx = ApiContext::default();
        let mut m = crate::win32::nt6::testing::Sparse::new(8);
        m.write_bytes(0x100, &[0, 0, b'x', 0, 0, 0]).unwrap();
        // "" in both widths, and "x".
        assert_eq!(call(&ctx, &mut m, "CreateFileW", 0x100).map(|o| o.value), Some(INVALID));
        assert_eq!(ctx.shared.borrow().last_error, ERROR_PATH_NOT_FOUND);
        assert_eq!(call(&ctx, &mut m, "GetFullPathNameA", 0).map(|o| (o.value, o.arg_count)), Some((0, 4)));
        assert_eq!(ctx.shared.borrow().last_error, ERROR_INVALID_NAME);
        assert!(call(&ctx, &mut m, "CreateFileA", 0x102).is_none());
        assert!(call(&ctx, &mut m, "CreateFileW", 0x102).is_none());
        // Not a path function, or a name ending as one would.
        assert!(call(&ctx, &mut m, "GetModuleHandleW", 0).is_none());
        assert!(call(&ctx, &mut m, "CreateFile2", 0).is_none());
    }
}
