---
program: access1336.c
issues: [1336]
prints: "Which access right GetThreadId, GetProcessIdOfThread, NtQueryInformationThread, GetExitCodeThread, GetProcessId, NtQueryInformationProcess, GetExitCodeProcess and WaitForSingleObject need, and what access OpenThread, OpenProcess, DuplicateHandle, CreateThread and the pseudo handles grant (#1336)"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/access1336-windows.txt
---

# access1336: `access1336.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `access1336.c` (`cl /nologo /W3 /MT access1336.c`, x64 and x86; workflow `access1336.yml` on branch `ci-1336`, Server 2025 and Server 2022 in a matrix) | A worker thread of its own (made suspended) and its own process, opened with one right at a time, and handles made by CreateThread, the pseudo handles and DuplicateHandle (a mask, or DUPLICATE_SAME_ACCESS). One line per handle: whether it opened (`open err N` else), its granted access (NtQueryObject's ObjectBasicInformation), then each call's result and GetLastError (or NTSTATUS). Ids as names (`self.pid`, `worker.tid`, `other`). | `crates/otw-win32-core/src/win32/testdata/access1336-windows.txt` (every line but the pointer size and exit code; the four runs printed the same), replayed by `sync::access_tests` for 64-bit and 32-bit programs |

What it showed (64-bit and 32-bit alike, Server 2025 and 2022 alike):

- OpenThread and OpenProcess with no right fail with ERROR_ACCESS_DENIED (5), also of the process's own thread and process.
- The granted mask is what was asked, with: THREAD_QUERY_INFORMATION bringing THREAD_QUERY_LIMITED_INFORMATION (0x40 gives 0x840), THREAD_SET_INFORMATION THREAD_SET_LIMITED_INFORMATION (0x420), THREAD_SUSPEND_RESUME THREAD_RESUME (0x1002), PROCESS_QUERY_INFORMATION PROCESS_QUERY_LIMITED_INFORMATION (0x1400). Generic rights of a thread: read 0x20848, write 0x21437, execute 0x121800; of a process: read 0x21410, write 0x23BEA, execute 0x121001; GENERIC_ALL and MAXIMUM_ALLOWED 0x1FFFFF.
- DuplicateHandle with DUPLICATE_SAME_ACCESS keeps the source's mask (the pseudo handles' and CreateThread's are 0x1FFFFF); without it the copy gets the mask asked for, mapped as above, even more than the source had (SYNCHRONIZE to QUERY_LIMITED, QUERY_LIMITED to GENERIC_READ), and 0 for 0 or for MAXIMUM_ALLOWED. A copy with 0 succeeds and can do none of the calls.
- Thread: GetThreadId, GetProcessIdOfThread, GetExitCodeThread and NtQueryInformationThread class 0 need THREAD_QUERY_LIMITED_INFORMATION; classes 9 (start address) and 16 (I/O pending) need THREAD_QUERY_INFORMATION. Process: GetProcessId, GetExitCodeProcess and NtQueryInformationProcess class 0 need PROCESS_QUERY_LIMITED_INFORMATION. Without: 0 with ERROR_ACCESS_DENIED, STATUS_ACCESS_DENIED (0xC0000022) from the Nt calls.
- WaitForSingleObject needs SYNCHRONIZE: without it WAIT_FAILED with ERROR_ACCESS_DENIED.

## Runs

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 51031911907 | 2026-12-22 | Server 2025 and Server 2022, x64 and x86, the same output for each | `ci-1336` (deleted) |
