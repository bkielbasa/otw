---
program: ovgle2336.c
issues: [2336]
prints: "(#2336) Which I/O calls set the last error when they succeed: GetOverlappedResult and GetOverlappedResultEx of finished, pending, failed and never-started OVERLAPPEDs, ReadFile, WriteFile, the file pointer, size, lock, flush and cancel calls on a file opened with and without FILE_FLAG_OVERLAPPED, a named pipe's connect, read, write, peek, cancel and disconnect, a completion port, events and waits, each after SetLastError(0xdead)"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/ovgle2336-windows.txt
---

# ovgle2336: `ovgle2336.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `ovgle2336.c` (MSVC `/MT`, x64 and x86; workflow `ovgle2336.yml`) | `LABEL ret=N gle=N` for each call made after SetLastError(0xdead): 57005 is "left alone". | `crates/otw-win32-core/src/win32/testdata/ovgle2336-windows.txt`, replayed by `overlapped_error::tests` in a 32-bit and a 64-bit process |

## Runs

- Run 51915115334 (2026-12-26, branch `ci-2332`, deleted): Windows
  Server 2025 and 2022, x64 and x86, the same lines.
- Run 51914896963 (the same day and branch): not kept; it asked
  GetOverlappedResult with a NULL count, which raises an access
  violation on Windows, and stopped there.

## What it showed

- GetOverlappedResult and GetOverlappedResultEx that return TRUE set the
  last error to 0, always: a finished write or read of a file, a pipe's
  connect, read and write, an OVERLAPPED of zeros no call was made with,
  and that one with a value that is no handle (the handle is not looked
  at when nothing is waited for).
- FALSE: ERROR_IO_INCOMPLETE (996) while Internal is STATUS_PENDING and
  nothing is waited for, else the status' error (38, 234, 995).
- Nothing else that succeeds touches the last error: ReadFile and
  WriteFile (also at the end of the file: TRUE, 0 bytes; also with an
  OVERLAPPED on a handle that is not overlapped), SetFilePointer(Ex),
  GetFileSize(Ex), GetFileType, FlushFileBuffers, SetEndOfFile, LockFile,
  UnlockFile, LockFileEx, UnlockFileEx, ReadFileEx, WriteFileEx, SleepEx
  returning WAIT_IO_COMPLETION, CancelIo (TRUE also with nothing under
  way), CancelIoEx that cancelled, DuplicateHandle, CloseHandle,
  DeleteFile, PeekNamedPipe, SetNamedPipeHandleState, GetNamedPipeInfo,
  DisconnectNamedPipe, CreateIoCompletionPort, PostQueuedCompletionStatus,
  GetQueuedCompletionStatus(Ex), SetEvent, ResetEvent, and the waits
  (signalled or timed out).
- CreateFile with OPEN_EXISTING that succeeds sets it to 0 (the pipe's
  client end).
- The failures: CancelIoEx with nothing to cancel ERROR_NOT_FOUND (1168),
  ConnectNamedPipe of a connected pipe ERROR_PIPE_CONNECTED (535), an
  empty port WAIT_TIMEOUT (258), overlapped calls under way
  ERROR_IO_PENDING (997).
