//! A batch file given to CreateProcess (#2963): Windows starts the command
//! interpreter for it. GNU make writes a recipe with quotes in it to a
//! `.bat` and starts that, so no project of Dev-C++ was built.
//!
//! As `scripts/windows-oracle/bat2963.c` measured it
//! (`testdata/bat2963-windows.txt`; Server 2025 and 2022, x64 and x86
//! alike): `%ComSpec% /c LINE` with the caller's ComSpec, the system's cmd
//! when it has none, and error 2 when that is not there. LINE is the
//! command line as the child would get it, between quotes when it begins
//! with one; the file's path between quotes when there is no line. An
//! empty file is refused as no program, and a program is one whatever its
//! name.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::launch::program_candidates;
use crate::win32::{assoc, env, ApiContext};
use std::io::Read;

/// Whether the file at guest path `path` is a batch file to be run by the
/// command interpreter.
pub(super) fn is_batch(path: &[u8]) -> bool {
    if !assoc::is_batch(&String::from_utf8_lossy(path)) {
        return false;
    }
    let mut start = Vec::new();
    let file = crate::win32::crt::host_path(path).and_then(|host| std::fs::File::open(host).ok());
    file.is_some_and(|file| file.take(2).read_to_end(&mut start).is_ok()) && !start.is_empty() && start != b"MZ"
}

/// The caller's command interpreter, as its ComSpec names it, and the
/// places it may be.
pub(super) fn interpreter(ctx: &ApiContext) -> (Vec<u8>, Vec<Vec<u8>>) {
    let named = env::get(ctx, "ComSpec").filter(|name| !name.is_empty());
    let name = named.unwrap_or_else(|| env::COMSPEC_NT.1.to_string()).into_bytes();
    let places = program_candidates(ctx, &name, b"");
    (name, places)
}

/// The command line `interpreter` runs the batch file `path` with, whose
/// own is `line`.
pub(super) fn command_line(interpreter: &[u8], line: &[u8], path: &[u8]) -> Vec<u8> {
    let (quote, line): (&[u8], _) = match line.first() {
        None => (b"\"", path),
        Some(b'"') => (b"\"", line),
        Some(_) => (b"", line),
    };
    [interpreter, b" /c ", quote, line, quote].concat()
}

#[cfg(all(test, feature = "std"))]
#[path = "batch_file_tests.rs"]
mod tests;
