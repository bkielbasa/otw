//! A 64-bit program's maths calls take a short way to the C runtime
//! (#2860), as its heap calls do (`crt_heap64`, #2196).
//!
//! `pow`, `sinf`, `lrintf` and the others work on the XMM registers
//! alone: no memory, no errno, no last error, nothing of the process. The
//! usual way first serves what any call may need and then asks the parts
//! of the C runtime one by one. A compiler makes no code of its own for
//! them, so a program that fills a table makes them by the million:
//! Shotcut 26.11's main thread makes 7 million calls while it starts, and
//! 4 million of them are these (its plugins' tables).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::{ApiOutcome, GuestMemory};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::Args;

/// Whether `dll` is the universal C runtime as programs import its maths:
/// the API set's, or its own name. (Looked at first: every call of the
/// program comes by here.)
fn maths_dll(dll: &str) -> bool {
    dll.get(..20).is_some_and(|start| start.eq_ignore_ascii_case("api-ms-win-crt-math-")) || dll.eq_ignore_ascii_case("ucrtbase.dll")
}

/// The call's answer, or None for any other call (which goes the usual
/// way; nothing was done).
pub fn call(memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &Args) -> Option<ApiOutcome> {
    if !args.x64() || !maths_dll(dll) {
        return None;
    }
    crate::win32::ucrt::maths_alone(memory, name.as_str()?)
}
