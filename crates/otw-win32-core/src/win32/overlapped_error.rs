//! The last error after an I/O call that succeeded (#2336). The MSYS2
//! runtime reads GetLastError after a GetOverlappedResult that returned
//! TRUE and took OTW's stale ERROR_IO_PENDING for a failure.
//!
//! As measured on Windows (`scripts/windows-oracle/ovgle2336.c`, Server
//! 2025 and 2022, x64 and x86 alike; kept as
//! `testdata/ovgle2336-windows.txt`, each call made after
//! SetLastError(0xdead)):
//!
//! - GetOverlappedResult and GetOverlappedResultEx that return TRUE set
//!   the last error to 0 ([`ON_SUCCESS`]): for a file's and a pipe's
//!   finished read, write and connect, and for an OVERLAPPED of zeros no
//!   call was made with, whatever the handle (it is not looked at when
//!   nothing is waited for).
//! - CreateFile that opened something that was there sets it to 0 too.
//! - No other call that succeeds touches it ([`keeps`]): ReadFile,
//!   WriteFile, the file pointer, size, type, flush, end-of-file and lock
//!   calls, ReadFileEx, WriteFileEx, CancelIo, CancelIoEx,
//!   DuplicateHandle, CloseHandle, DeleteFile, PeekNamedPipe,
//!   SetNamedPipeHandleState, GetNamedPipeInfo, DisconnectNamedPipe,
//!   CreateIoCompletionPort, PostQueuedCompletionStatus,
//!   GetQueuedCompletionStatus(Ex), SetEvent, ResetEvent and the waits.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The last error GetOverlappedResult(Ex) leaves when it returns TRUE.
pub const ON_SUCCESS: u32 = 0;

/// Whether KERNEL32's `name`, having succeeded, leaves the last error as
/// it was (the calls measured).
pub fn keeps(name: &str) -> bool {
    matches!(
        name,
        "ReadFile"
            | "WriteFile"
            | "ReadFileEx"
            | "WriteFileEx"
            | "SetFilePointer"
            | "SetFilePointerEx"
            | "GetFileSize"
            | "GetFileSizeEx"
            | "GetFileType"
            | "FlushFileBuffers"
            | "SetEndOfFile"
            | "LockFile"
            | "UnlockFile"
            | "LockFileEx"
            | "UnlockFileEx"
            | "CancelIo"
            | "CancelIoEx"
            | "DuplicateHandle"
            | "CloseHandle"
            | "DeleteFileA"
            | "DeleteFileW"
            | "PeekNamedPipe"
            | "SetNamedPipeHandleState"
            | "GetNamedPipeInfo"
            | "DisconnectNamedPipe"
            | "CreateIoCompletionPort"
            | "PostQueuedCompletionStatus"
            | "GetQueuedCompletionStatus"
            | "GetQueuedCompletionStatusEx"
            | "SetEvent"
            | "ResetEvent"
            | "WaitForSingleObject"
            | "WaitForMultipleObjects"
    )
}

/// Whether `value` is what `name` (one of [`keeps`]) returns when it
/// succeeded: anything but FALSE, or but the -1 of the calls that return
/// a number (INVALID_SET_FILE_POINTER, INVALID_FILE_SIZE, WAIT_FAILED).
pub fn succeeded(name: &str, value: u32) -> bool {
    match name {
        "SetFilePointer" | "GetFileSize" | "WaitForSingleObject" | "WaitForMultipleObjects" => value != u32::MAX,
        _ => value != 0,
    }
}

/// The last error each call of [`keeps`] was made with, by thread, kept
/// while the thread is off the CPU in the call (#2968).
///
/// A thread that comes off the CPU in a wait makes its whole call again
/// when it runs next, and the first try may have set the last error on its
/// way out (GetQueuedCompletionStatus with no packet yet: WAIT_TIMEOUT).
/// The call made again that succeeds leaves the last error the program
/// made the call with, not what that first try left: Asio reads
/// GetLastError after a GetQueuedCompletionStatus that returned TRUE and
/// takes what it finds for the operation's result, so a receive that
/// ended while its thread waited for the packet "failed" with error 258,
/// its bytes thrown away with the connection.
#[derive(Debug, Default)]
pub struct MadeWith(std::collections::BTreeMap<u32, Vec<(String, u32)>>);

/// The last error `thread`'s call of `name` was made with: `now`, or the
/// first call's if this is that call made again.
pub fn made_with(shared: &mut crate::win32::SharedState, thread: u32, name: &str, now: u32) -> u32 {
    let in_a_call = crate::win32::sync::limits::in_a_call(&shared.sync, thread);
    let kept = &mut shared.sync.made_with;
    if !in_a_call {
        // (Off the CPU in a call it never made again.)
        kept.0.remove(&thread);
        return now;
    }
    let Some(calls) = kept.0.get_mut(&thread) else {
        return now;
    };
    match calls.iter().position(|(call, _)| call == name) {
        Some(at) => calls.swap_remove(at).1,
        None => now,
    }
}

/// Whether `thread` came off the CPU in its call of `name`, made with the
/// last error `before`: the call is not over, and is made again.
pub fn waits_on(shared: &mut crate::win32::SharedState, thread: u32, name: &str, before: u32) -> bool {
    let waits = shared.sync.waits_for_thread(thread);
    if waits {
        shared.sync.made_with.0.entry(thread).or_default().push((String::from(name), before));
    }
    waits
}

#[cfg(all(test, feature = "std"))]
#[path = "overlapped_error_tests.rs"]
mod tests;

#[cfg(all(test, feature = "std"))]
#[path = "overlapped_error_again_tests.rs"]
mod again_tests;
