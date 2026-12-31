//! The pipe calls given a handle that is no pipe end (#1838, #1851): each
//! fails with the error Windows gives for that kind of handle, its
//! outputs untouched, and the program goes on. As measured (`pipe1518.c`
//! rounds n1838 and x1851, Server 2025 and 2022, x64 and x86 alike):
//!
//! | handle | Peek, Connect, Disconnect | GetInfo, Get*State | SetState | Transact |
//! |---|---|---|---|---|
//! | INVALID_HANDLE_VALUE, NULL, closed, an event, GetCurrentThread() | 6 | 6 | 6 | 6 |
//! | a file or folder opened to write | 1 | 87 | 87 | 1 |
//! | a file or folder opened to read only | 1 | 87 | 5 | 5 |
//! | a console's input or output | 1 | 1 | 1 | 1 |
//!
//! (6 ERROR_INVALID_HANDLE, 1 ERROR_INVALID_FUNCTION: the file system's
//! STATUS_INVALID_DEVICE_REQUEST for a pipe control code, 87
//! ERROR_INVALID_PARAMETER: NtQuery/SetInformationFile's pipe classes of a
//! file object of another kind, 5 ERROR_ACCESS_DENIED: the handle lacks
//! the write access the call needs before its kind is looked at.)
//! Audacity 4 peeks at the INVALID_HANDLE_VALUE a CreateFileW of a pipe
//! no one serves gave it, and SumatraPDF's installer sets its read mode.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const ERROR_INVALID_FUNCTION: u32 = 1;

/// What a pipe call asks of its handle (the table's columns).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Ask {
    /// PeekNamedPipe, ConnectNamedPipe, DisconnectNamedPipe.
    Control,
    /// GetNamedPipeInfo, GetNamedPipeHandleState.
    Query,
    /// SetNamedPipeHandleState.
    Set,
    /// TransactNamedPipe.
    Transact,
}

/// The error a GetNamedPipeInfo or GetNamedPipeHandleState of `handle`,
/// which is no pipe end, fails with.
pub(super) fn error(ctx: &ApiContext, handle: u32) -> u32 {
    error_of(ctx, handle, Ask::Query)
}

/// The error a pipe call asking `ask` of `handle`, which is no pipe end,
/// fails with.
pub(super) fn error_of(ctx: &ApiContext, handle: u32, ask: Ask) -> u32 {
    if crate::win32::dlls::registry::console().is_console(ctx, handle) {
        return ERROR_INVALID_FUNCTION;
    }
    let me = pid(ctx);
    let (file, held) = {
        let shared = ctx.shared.borrow();
        let held = shared.files.contains_key(&handle);
        (held || shared.file_paths.contains_key(&handle), held)
    };
    let file = file || kobj::with(|k| matches!(k.get(me, handle), Some(Object::File { .. })));
    if !file {
        return ERROR_INVALID_HANDLE;
    }
    // (A file held here with no write access; one another process gave
    // counts as writable.)
    let writable = !held || crate::win32::crt::opened_to_write(ctx, handle);
    match ask {
        Ask::Control => ERROR_INVALID_FUNCTION,
        Ask::Query => ERROR_INVALID_PARAMETER,
        Ask::Set if writable => ERROR_INVALID_PARAMETER,
        Ask::Transact if writable => ERROR_INVALID_FUNCTION,
        Ask::Set | Ask::Transact => ERROR_ACCESS_DENIED,
    }
}

/// CancelIo (`ex` false) or CancelIoEx of `handle`, no pipe end, nothing
/// of it under way (no folder watch's or console read's either), when it
/// is a file's, a folder's or a console's (None: it is not; a socket's is
/// its leaf's): Err(error) to fail with, Ok(()) for TRUE. As measured
/// (`pipe1518.c` round x1851, `nb3-*`): CancelIo TRUE, CancelIoEx
/// ERROR_NOT_FOUND (1168) with an OVERLAPPED or without; the last error
/// left. (INVALID_HANDLE_VALUE, NULL, a closed handle, an event, the
/// thread's pseudo handle: ERROR_INVALID_HANDLE for both.)
pub(super) fn no_io_under_way(ctx: &ApiContext, handle: u32, ex: bool) -> Option<Result<(), u32>> {
    let io = crate::win32::dlls::registry::console().is_console(ctx, handle) || error_of(ctx, handle, Ask::Query) == ERROR_INVALID_PARAMETER;
    io.then_some(if ex { Err(1168) } else { Ok(()) })
}

#[cfg(test)]
#[path = "not_pipe_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "not_pipe_x1851_tests.rs"]
mod x1851_tests;
#[cfg(test)]
#[path = "bad_handle_tests.rs"]
mod bad_handle_tests;
