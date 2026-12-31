//! `fgetc` and `getc` of a disk file take a short way to the C runtime
//! (#2981), as a 64-bit program's heap calls do (`crt_heap64`, #2196).
//!
//! A character that waits in the stream's buffer needs nothing of what a
//! call goes through first, and leaves nothing behind but the buffer's
//! place: no errno, no last error, no handle. Programs call them by the
//! hundred thousand: a C++ `ifstream` of Microsoft's library asks the
//! runtime for the stream's own buffer and, given none, reads each
//! character with `fgetc` (PrusaSlicer 2.9.8 reads its profiles so).
//!
//! Whatever is not that goes the usual way, nothing done: a stream on a
//! console, a pipe or a standard descriptor, one with a character given
//! back (`ungetc`) or with written bytes waiting, an empty buffer (the
//! next fill, the file's end, an error), one another thread has locked,
//! and a pointer that is no stream.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::{ApiOutcome, GuestMemory};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::Args;
use crate::win32::ApiContext;

/// Whether `dll!name` is one of them: the universal C runtime's (by its
/// own name or an API set's) or MSVCRT.DLL's, which share their streams.
pub fn serves(dll: &str, name: &str) -> bool {
    matches!(name, "fgetc" | "getc") && (super::crt_heap64::universal_crt(dll) || dll.eq_ignore_ascii_case("msvcrt.dll"))
}

#[cfg(test)]
thread_local! {
    /// Tests: every call goes the usual way (to compare).
    pub(crate) static OFF: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    /// Tests: the calls answered here.
    pub(crate) static TAKEN: core::cell::Cell<u32> = const { core::cell::Cell::new(0) };
}

/// The call's answer, or None for any other call (which goes the usual
/// way; nothing was done).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &Args) -> Option<ApiOutcome> {
    name.as_str().filter(|name| serves(dll, name))?;
    #[cfg(test)]
    if OFF.with(core::cell::Cell::get) {
        return None;
    }
    let file = args.all_wide().first().copied()?;
    let character = u64::from(crate::win32::ucrt::waiting_character(ctx, memory, file)?);
    // (The program's own code reads on from there, #3030.)
    crate::win32::ucrt::getc_window::asked_file(ctx, file);
    #[cfg(test)]
    TAKEN.with(|n| n.set(n.get() + 1));
    // (A 32-bit caller removes the argument itself: cdecl.)
    Some(ApiOutcome::wide(character, usize::from(args.x64())))
}
