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

#[cfg(all(test, feature = "std"))]
#[path = "overlapped_error_tests.rs"]
mod tests;
