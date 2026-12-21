---
program: handle1223.c
issues: [1223]
prints: "What GetFileType, Get/SetHandleInformation, GetFileSizeEx, FlushFileBuffers, DuplicateHandle and CloseHandle answer for a closed handle, a value never handed out, NULL, the pseudo handles, the standard values, a file and an event (#1223)"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/handle1223-windows.txt
---

# handle1223: `handle1223.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `handle1223.c` (`cl /nologo /W3 handle1223.c`, x64 and x86; a workflow of its own on branch `ci-1223`, Server 2025 and Server 2022 in a matrix) | For each value one line: GetFileType (with GetLastError when set), GetHandleInformation's flags, SetHandleInformation (clearing HANDLE_FLAG_INHERIT), GetFileSizeEx, FlushFileBuffers, DuplicateHandle (same access, into this process) and CloseHandle, each `ok` or `err N`. The values: a file handle already closed, 0x7FFC (never handed out), NULL, -1, -2, a file, an event, then -10, -11, -12 without and with CloseHandle, and -11 once closed. | `crates/otw-win32-core/src/win32/testdata/handle1223-windows.txt` (Server 2025 x64; the other three runs printed the same), replayed by `spawn::handle_none_tests` |

What it showed (64-bit and 32-bit alike):

- A closed handle, a value never handed out and NULL: GetFileType is FILE_TYPE_UNKNOWN with ERROR_INVALID_HANDLE (6), and every other call fails with 6, CloseHandle too.
- -1 and -2: GetFileType FILE_TYPE_UNKNOWN with 6; GetHandleInformation succeeds with flags 0; SetHandleInformation fails with ERROR_ACCESS_DENIED (5); GetFileSizeEx and FlushFileBuffers fail with 6; DuplicateHandle and CloseHandle succeed.
- An event: GetFileType FILE_TYPE_UNKNOWN with 6, FlushFileBuffers and GetFileSizeEx fail with 6; the handle calls succeed.
- AllocConsole failed on the runner (it has a console): the standard values were pipes there, so their lines are not replayed. CloseHandle(-11) closes the standard output itself: afterwards -11 is no handle.

## Runs

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 50840269156 | 2026-12-21 | Server 2025 and Server 2022, x64 and x86, the same output | `ci-1223` (deleted) |
