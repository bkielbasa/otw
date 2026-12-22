---
program: xproc1380.c
issues: [1380, 1429, 1450]
prints: "What access a handle has in another process: put there by DuplicateHandle, duplicated out of its parent by the child, or inherited, for sections, events, mutexes, semaphores, process, thread and file handles (#1380)"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/xproc1380-windows.txt
  - crates/otw-win32-core/src/win32/testdata/xproc1429-windows.txt
  - crates/otw-win32-core/src/win32/testdata/xproc1450-windows.txt
---

# xproc1380: `xproc1380.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `xproc1380.c` (`cl /nologo /W3 /MT xproc1380.c`, x64 and x86; workflow `xproc1380.yml` on branch `ci-1380`, Server 2025 and Server 2022 in a matrix) | For a paging-file section and a file's (PAGE_READWRITE), an event, a mutex, a semaphore, a handle to the parent process, one to a thread of the parent and a file: the parent starts a child of itself (suspended), puts a handle into it with DuplicateHandle (a reduced mask, DUPLICATE_SAME_ACCESS, 0, MAXIMUM_ALLOWED, more than the source had, GENERIC_READ, DUPLICATE_CLOSE_SOURCE, the pseudo handles), or the child duplicates one out of the parent (PROCESS_DUP_HANDLE), or inherits one (bInheritHandles, PROC_THREAD_ATTRIBUTE_HANDLE_LIST). One line per case: what the parent saw, then the child's NtQueryObject GrantedAccess, what the handle lets it do (MapViewOfFile read/write/copy, a wait and SetEvent, ReleaseMutex, ReleaseSemaphore, GetProcessId/GetExitCodeProcess, GetThreadId/GetExitCodeThread, ReadFile/WriteFile), the same for its own copy with the kind's every right, and the mask of its DUPLICATE_SAME_ACCESS copy. | `crates/otw-win32-core/src/win32/testdata/xproc1380-windows.txt` (every line but the pointer size and exit code; the four runs printed the same), replayed by `sync::xproc_access_tests` for 64-bit and 32-bit programs |

What it showed (64-bit and 32-bit alike, Server 2025 and 2022 alike):

- A handle put into another process, or duplicated out of another, is granted by the rules of a copy within one process (`access1336.c`, `map1368.c`): DUPLICATE_SAME_ACCESS the source's; else the mask asked for, generic rights mapped, even more than the source had; 0 and MAXIMUM_ALLOWED nothing. DUPLICATE_CLOSE_SOURCE closes the source (its GetHandleInformation then fails with ERROR_INVALID_HANDLE) and changes nothing of the copy's. GetCurrentProcess and GetCurrentThread put into the child with a mask give a handle with that mask.
- An inherited handle has its parent's mask, with bInheritHandles and with PROC_THREAD_ATTRIBUTE_HANDLE_LIST alike.
- The child may duplicate any handle it got to itself with the kind's every right (0xF001F, 0x1F0003, 0x1F0001, 0x1FFFFF), whatever the handle was granted, sections, events, mutexes, semaphores, processes and threads alike; a file's copy with FILE_ALL_ACCESS fails with ERROR_ACCESS_DENIED (the file's security is checked), and the parent's DuplicateHandle of a FILE_GENERIC_READ file handle into the child with FILE_ALL_ACCESS fails the same.
- An event, a mutex or a semaphore duplicated with GENERIC_READ gets 0x20001 (STANDARD_RIGHTS_READ and the QUERY_STATE right): it can be neither waited on nor set or released. A full handle reports 0x1F0003 (event, semaphore) or 0x1F0001 (mutex).
- SetEvent needs EVENT_MODIFY_STATE and ReleaseSemaphore SEMAPHORE_MODIFY_STATE (else ERROR_ACCESS_DENIED); ReleaseMutex needs no right (a handle that could not wait fails it with ERROR_NOT_OWNER). A wait needs SYNCHRONIZE; GetProcessId and GetExitCodeProcess PROCESS_QUERY_LIMITED_INFORMATION, GetThreadId and GetExitCodeThread THREAD_QUERY_LIMITED_INFORMATION (as `access1336.c` showed).
- A file handle's mask: FILE_GENERIC_READ 0x120089 reads and does not write; a file opened for reading and writing reports 0x12019F.

Round pull1429 (`xproc1380.exe pull1429`, #1429; kept as `testdata/xproc1429-windows.txt`, every line but the pointer size and exit code, the four runs the same; replayed by `sync::xproc_access_tests`) pulls only:

- GetCurrentProcess duplicated out of the parent is the parent; GetCurrentThread duplicated out of it is the calling thread of the child itself (the pseudo thread handle is resolved in the caller), with the mask asked for (DUPLICATE_SAME_ACCESS: every right).
- A parent opened without PROCESS_DUP_HANDLE (PROCESS_QUERY_LIMITED_INFORMATION) refuses every pull with ERROR_ACCESS_DENIED.
- A DUPLICATE_SAME_ACCESS pull with DUPLICATE_CLOSE_SOURCE keeps the source's mask and closes the parent's handle, for every kind.
- (The run also had a pull of a handle the parent closed before: Windows gave the value to CreateProcess's handles, so the child pulled those; the mode was dropped from the probe and its lines from the kept data.)

Round pull1450 (`xproc1380.exe pull1450`, #1450; kept as `testdata/xproc1450-windows.txt`, every line but the pointer size and exit code, the four runs the same; replayed by `sync::pull_tests`): the parent pulls out of a holder (this program again) a fresh event, mutex (owned), semaphore, waitable timer or process handle the holder made and never shared:

- Out of a holder asleep (Sleep(INFINITE)) and out of one asleep and suspended (SuspendThread on its only thread), the pull works with the source's every right (DUPLICATE_SAME_ACCESS: 0x1F0003, 0x1F0001, 0x1F0003, 0x1F0003, 0x1FFFFF).
- Out of a holder that ended (its process handle signalled), it fails with ERROR_ACCESS_DENIED for every kind, the process handle included.

## Runs

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 51078634763 | 2026-12-22 | Server 2025 and Server 2022, x64 and x86, the same output for each | `ci-1380` (deleted) |
| 51144713308 | 2026-12-22 | Server 2025 and Server 2022, x64 and x86, round pull1429 (and the first round again, unchanged) | `ci-1429` (deleted) |
| 51168125722 | 2026-12-22 | Server 2025 and Server 2022, x64 and x86, round pull1450 (the other rounds again, unchanged) | `ci-1450` (deleted) |
