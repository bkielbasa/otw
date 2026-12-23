---
program: access1364.c
issues: [1364, 1521]
prints: "Which right each call on a process or thread handle needs when the handle was put into another process (DuplicateHandle with a mask, DUPLICATE_SAME_ACCESS) or inherited: waits, queries, priorities, memory, suspend/resume, contexts, APCs, termination (#1364)"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/access1364-windows.txt
  - crates/otw-win32-core/src/win32/testdata/access1364-nt-windows.txt
---

# access1364: `access1364.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `access1364.c` (`cl /nologo /W3 /MT access1364.c user32.lib`, x64 and x86; workflow `access1364.yml` on branch `ci-1364`, Server 2025 and Server 2022 in a matrix) | For each mask the parent starts a victim (the program again, asleep), allocates a read-write page in it and puts the victim's process handle or its main thread's handle (CreateProcess's) into a child (the program again, started suspended) with DuplicateHandle (the mask, or DUPLICATE_SAME_ACCESS), or lets the child inherit a copy of that mask. One line per case: the child's NtQueryObject GrantedAccess, then each call's return value and last error: WaitForSingleObject, WaitForMultipleObjects, MsgWaitForMultipleObjects, GetExitCodeProcess/Thread, GetProcessId/GetThreadId, GetProcessIdOfThread, GetProcessTimes/GetThreadTimes, Get/SetPriorityClass, Get/SetThreadPriority, IsWow64Process, QueryFullProcessImageNameW, Read/WriteProcessMemory, VirtualQueryEx, VirtualProtectEx, VirtualAllocEx, SuspendThread, ResumeThread, Get/SetThreadContext, QueueUserAPC, TerminateProcess/TerminateThread (last). | `crates/otw-win32-core/src/win32/testdata/access1364-windows.txt` (every line but the pointer size and exit code; the four runs printed the same), replayed by `sync::call_access_tests` for 64-bit and 32-bit programs |

What it showed (64-bit and 32-bit alike, Server 2025 and 2022 alike):

- Every refused call fails with ERROR_ACCESS_DENIED, returning what it returns on any failure: 0 (FALSE, NULL), WAIT_FAILED for the three waits, -1 for SuspendThread and ResumeThread, THREAD_PRIORITY_ERROR_RETURN (0x7FFFFFFF) for GetThreadPriority. A pushed and an inherited handle of one mask behave alike.
- Process: the waits need SYNCHRONIZE; GetExitCodeProcess, GetProcessId, GetProcessTimes, GetPriorityClass, IsWow64Process, QueryFullProcessImageNameW and VirtualQueryEx PROCESS_QUERY_LIMITED_INFORMATION; SetPriorityClass PROCESS_SET_INFORMATION (PROCESS_SET_LIMITED_INFORMATION is not enough); ReadProcessMemory PROCESS_VM_READ; WriteProcessMemory PROCESS_VM_WRITE and PROCESS_VM_OPERATION both (either alone is refused); VirtualProtectEx and VirtualAllocEx PROCESS_VM_OPERATION; TerminateProcess PROCESS_TERMINATE. PROCESS_DUP_HANDLE alone allows none of them.
- Thread: the waits need SYNCHRONIZE; GetExitCodeThread, GetThreadId, GetProcessIdOfThread, GetThreadTimes and GetThreadPriority THREAD_QUERY_LIMITED_INFORMATION; SetThreadPriority THREAD_SET_LIMITED_INFORMATION; SuspendThread THREAD_SUSPEND_RESUME; ResumeThread THREAD_RESUME (0x1000) alone; GetThreadContext THREAD_GET_CONTEXT; SetThreadContext and QueueUserAPC THREAD_SET_CONTEXT; TerminateThread THREAD_TERMINATE.
- Granted masks: PROCESS_QUERY_INFORMATION gives 0x1400, PROCESS_SET_INFORMATION 0x2200 (it brings PROCESS_SET_LIMITED_INFORMATION), PROCESS_VM_WRITE | PROCESS_VM_OPERATION 0x1028 (the pair, and neither alone, brings PROCESS_QUERY_LIMITED_INFORMATION); THREAD_QUERY_INFORMATION 0x840, THREAD_SET_INFORMATION 0x420, THREAD_SUSPEND_RESUME 0x1002; the generic rights as `access1336.c` measured. DUPLICATE_SAME_ACCESS of CreateProcess's handles gives 0x1FFFFF.

Round 2 (#1521, the same program, the cases again with `ntprocess` / `ntthread`): the NTDLL forms and VirtualFreeEx, each printed as `LABEL 0xSTATUS` (VirtualFreeEx `LABEL VALUE err N`); kept as `access1364-nt-windows.txt` (the x64 run; the x86 and the Server 2022 runs printed the same), replayed by `sync::call_access_tests` with the first round. A refused call returns STATUS_ACCESS_DENIED (0xC0000022), sets no last error:

- Process: NtReadVirtualMemory PROCESS_VM_READ; NtWriteVirtualMemory PROCESS_VM_WRITE alone (WriteProcessMemory needs PROCESS_VM_OPERATION as well); NtQueryVirtualMemory PROCESS_QUERY_LIMITED_INFORMATION; NtAllocateVirtualMemory, NtProtectVirtualMemory, NtFreeVirtualMemory and VirtualFreeEx (FALSE, ERROR_ACCESS_DENIED) PROCESS_VM_OPERATION; NtTerminateProcess PROCESS_TERMINATE; NtQueryInformationProcess classes 0, 4, 26 and 27 PROCESS_QUERY_LIMITED_INFORMATION (class 3, ProcessVmCounters, returned a length mismatch for every mask, unmeasured); NtDuplicateObject PROCESS_DUP_HANDLE of the source process's handle and of the target's (the source handle was one the victim has; with the right the call went through).
- Thread: NtSuspendThread THREAD_SUSPEND_RESUME; NtResumeThread THREAD_RESUME; NtGetContextThread THREAD_GET_CONTEXT; NtSetContextThread and NtQueueApcThread THREAD_SET_CONTEXT; NtTerminateThread THREAD_TERMINATE; NtQueryInformationThread classes 0 and 1 THREAD_QUERY_LIMITED_INFORMATION, class 9 (ThreadQuerySetWin32StartAddress) THREAD_QUERY_INFORMATION; NtSetInformationThread classes 2 and 3 THREAD_SET_LIMITED_INFORMATION, class 17 (ThreadHideFromDebugger) THREAD_SET_INFORMATION.
- The information length is checked before the right for ProcessBasicInformation and ThreadBasicInformation (a wrong length returned STATUS_INFO_LENGTH_MISMATCH for every mask; the kept lines use the right lengths for each architecture).

(A request for more access than the source had is granted as asked for process and thread handles: `xproc1380.c`'s "push all of reduced"; Microsoft's DuplicateHandle documentation: "In some cases, the new handle can have more access rights than the original handle.")

## Runs

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 51242212790 | 2026-12-23 | Server 2025 and Server 2022, x64 and x86, the same output for each | `ci-1364` (deleted) |
| 51249763674 | 2026-12-23 | round 2 (#1521): Server 2025 and Server 2022, x64 and x86, the same output for each | `ci-1521` (deleted) |
