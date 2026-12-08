---
title: "Two paths to the same functions: 206 imports 32-bit Firefox could not reach, and argument counts only stdcall checks"
date: 2026-12-08
issue: [166, 172]
tags: [firefox, kernel32, ntdll, emulation, testing]
description: "32-bit Firefox stopped at QueryUnbiasedInterruptTime, a function OTW had. Its 64-bit dispatch reached every function by name; the 32-bit one only those on hand-kept lists. An audit of every import found 206 such functions, and wiring them up showed why it matters that a 32-bit callee removes its own arguments: 21 argument counts were wrong, and three of them had been quietly breaking 64-bit programs too."
---

After [the C runtime start-up](2026-12-07-the-same-c-runtime-for-32-bit-callers.md)
worked, 32-bit Firefox stopped in mozglue's first DLL initialiser:

```
api KERNEL32.dll!QueryInterruptTime esp=0x001ffd00 ret=0x10019354 args=[001ffd28]
guest execution failed: unimplemented import api-ms-win-core-realtime-l1-1-0.dll!QueryUnbiasedInterruptTime
```

`QueryUnbiasedInterruptTime` was implemented. It writes the interrupt
time, in 100 ns units, to the `ULONGLONG` its one argument points to, and
64-bit Firefox has called it for months. Its 32-bit neighbour,
`QueryInterruptTime`, one line earlier in the trace, worked.

## Two dispatchers

OTW's Win32 subsystem grew 32-bit first (Windows 95 programs), and its
32-bit dispatcher is a long chain of modules asked in turn: "do you know
this function, and how many stack slots does it take?". When 64-bit
programs came, the functions they needed that Windows 95 never had went
into new modules: `nt` (the native API and the KERNEL32 additions of
Vista and later), `nt6` (Windows 8 and 10), `ipc` (pipes and completion
ports). The 64-bit dispatcher asks *every* module, by name.

The 32-bit dispatcher asks those new modules only about names on short
lists: `NT_FOR_32_BIT`, `NT6_FOR_32_BIT`, `IPC_FOR_32_BIT`,
`PIPES_FOR_32_BIT`. Each list was extended when some 32-bit program
stopped at one of their functions: .NET's thread pool added
`GetThreadIOPendingFlag`, 7-Zip added file mappings, programs' Windows 10
start-up checks (#108, #116) added `QueryInterruptTime`.
`QueryUnbiasedInterruptTime` was simply not on a list yet.

Worse, the loader did not notice. Its check, "does OTW implement this
import?", asked every module regardless of the process's bitness, so the
import was bound to a thunk, and the program found out only when it made
the call.

```mermaid
flowchart LR
    C64["64-bit call"] --> A64["ask every module by name"]
    A64 --> NT["nt / nt6 / ipc"]
    C32["32-bit call"] --> A32["the 32-bit chain<br/>(Win95-era modules)"]
    A32 -->|"name on NT_FOR_32_BIT,<br/>NT6_FOR_32_BIT, ..."| NT
    A32 -->|"anything else"| X["unimplemented import"]
```

## Auditing the whole class

One more name on one more list would have moved Firefox to the next
missing function. To see how many there were, I listed every import and
delay-load import of every PE file in the 32-bit Firefox folder (9,544
entries, a 60-line Python parser of the import and delay-import
directories) and asked OTW, for each one from a system DLL: does the
32-bit path have it, does the 64-bit path have it?

206 functions were on the 64-bit path only. They cover most of what a
modern program takes from the system: slim reader/writer locks and
condition variables under their native names (`RtlAcquireSRWLockExclusive`),
one-time initialisation, interlocked singly linked lists, thread-pool
timers and waits, completion ports, `WaitOnAddress`, event tracing,
`PathCch*`, the per-monitor DPI functions, `GetLogicalProcessorInformation`,
`ProcessPrng`, `NtReadFile`, `memcpy` from NTDLL.

The question then was whether the 64-bit code was usable from 32-bit
code at all. It was. The modules were written for the process's pointer
size from the start: they read and write structures through
`GuestMemory::ptr_size` and `write_ptr`, so a `UNICODE_STRING`'s buffer
pointer lands at offset 4 in a 32-bit process and at 8 in a 64-bit one,
an `SLIST_HEADER` is 8 bytes or 16, `GetGUIThreadInfo` checks for a
`cbSize` of 48 or 72. Only the wiring was missing.

## The fix: one fallback, last

A new module (`win32/x86.rs`) puts the 64-bit path's modules behind the
32-bit chain: a function no 32-bit handler knows, and which `ipc`, `nt`
or `nt6` has, is called there with the 32-bit stack. The hand-kept lists
stay, as what they always were in effect: names where the newer code
must answer *before* an older 32-bit handler of the same name.

Two things differ between the conventions, and the module handles both:

- **64-bit values by value take two slots.** Event tracing passes its
  `REGHANDLE`, a `ULONGLONG`, by value: `EventWrite(handle, descriptor,
  count, data)` is four arguments and five stack slots. The module joins
  the two slots before the shared code sees them.
- **Who removes the arguments.** Windows' 32-bit APIs are `stdcall`: the
  callee pops its arguments on return, and the count OTW returns is what
  the return path adds to ESP. NTDLL's `memcpy`, `memset`, `memmove` and
  `memcmp` are `cdecl`, and their caller pops.

```mermaid
sequenceDiagram
    participant G as 32-bit Firefox
    participant D as 32-bit dispatch
    participant X as x86 fallback
    participant N as nt (shared code)
    G->>D: push ptr, call QueryUnbiasedInterruptTime
    D->>D: no 32-bit handler knows it
    D->>X: slots [0x001ffd28]
    X->>N: QueryUnbiasedInterruptTime([0x001ffd28])
    N-->>X: TRUE, ULONGLONG written
    X-->>D: value 1, pop 1 slot (stdcall)
    D-->>G: ret 4
```

## Argument counts that never mattered before

On x64 the caller cleans up, and the first four arguments are in
registers. An argument count that is too large reads a few unused
registers or stack slots; nothing breaks. Several of the 64-bit tables
had used that freedom: `NtReadFile`, `NtOpenDirectoryObject` and
`NtCancelIoFileEx` were all in one group "of 10". For a 32-bit stdcall
callee the count is the number of bytes `ret` removes. One too many, and
the caller's next local variable disappears from its stack.

So the audit also checked every one of the 206 against Windows'
prototypes. Twenty-one were wrong:

| function | had | Windows |
|---|---|---|
| `NtReadFile`, `NtWriteFile` | 10 | 9 |
| `NtOpenDirectoryObject`, `NtCancelIoFileEx` | 10 | 3 |
| `NtQueryDirectoryObject` | 10 | 7 |
| `EventSetInformation` | 5 | 4 (5 slots) |
| `EventWriteTransfer` | 5 | 6 (7 slots) |
| `UnlockFileEx` | 6 | 5 |
| `SetWaitableTimerEx`, `UpdateProcThreadAttribute` | 6 | 7 |
| `CopyFile2`, `GetLogicalProcessorInformationEx` | 4 | 3 |
| `WaitForThreadpool{Timer,Wait}Callbacks` | 3 | 2 |
| `Get/SetCurrentProcessExplicitAppUserModelID` | 3 | 1 |
| `CoGetObjectContext` | 3 | 2 |
| `VirtualUnlock` | 1 | 2 |
| `PathCchCombine` | 3 | 4 |
| `GetOverlappedResult` / `GetOverlappedResultEx` | 3 / 4 | 4 / 5 |

The last two rows, and `CoGetObjectContext`, were bugs for 64-bit programs as well. A count that is
too *small* means the dispatcher never reads the last argument: a 64-bit
`PathCchCombine(out, size, first, second)` combined `first` with an empty
string, because `second` (in R9) was never read; `GetOverlappedResult`
never saw its `bWait` flag, so it never waited. `CoGetObjectContext`
wrote its "no object" to the wrong argument.

## Pinning it

Unit tests call through the subsystem's own entry point, as the CPU
backends do, with 32-bit stack slots:

- `QueryUnbiasedInterruptTime` through `api-ms-win-core-realtime-l1-1-0`
  and through KERNEL32 writes the time and pops one slot;
- all 206 audited imports resolve for a 32-bit caller with Windows' slot
  counts (the table is the audit's output, by DLL as Firefox imports
  them);
- a `UNICODE_STRING` and an `SLIST_HEADER` come out in the 32-bit layout;
- `EventRegister` / `EventWrite` / `EventUnregister` take their handle in
  two slots and pop all of them; `memcpy` pops none.

`RtlCaptureContext` stays 64-bit only: OTW's fills in an x64 `CONTEXT`.
The x64-only function-table exports (`RtlAddFunctionTable` and its kin)
stay off the 32-bit path, as they are absent from a 32-bit NTDLL.

## How far 32-bit Firefox gets now

In the headless runner, mozglue's initialisers and `firefox.exe`'s C
runtime start-up run, and `main` starts. Then mozglue's allocator asks
for its first 1 MiB chunk, and the run turns into 3.2 million calls of
one loop:

```
VirtualAlloc(NULL,     0x100000, MEM_RESERVE|MEM_COMMIT) -> 0x00803000  (not 1 MiB aligned)
VirtualFree(0x00803000)
VirtualAlloc(NULL,     0x1ff000, ...)                    -> 0x00803000
VirtualFree(0x00803000)
VirtualAlloc(0x00900000, 0x100000, ...)                  -> 0x00803000  (not where it asked)
VirtualFree(0x00803000)
... again
```

jemalloc reserves the chunk size plus the alignment, frees it, and asks
for the aligned address inside the range it just had. A 32-bit process's
`VirtualAlloc` in OTW is still served from its heap: it ignores the
requested address and is not on Windows' 64 KiB allocation granularity.
That is the next gap, filed as #172.

## What it teaches

- When a function is "missing", ask whether the code is missing or only
  the path to it. Here the code was there, and written for both widths.
- An opt-in list grows one entry per crash. An audit against a real
  program's full import table finds the whole class at once.
- A calling convention that forgives wrong argument counts hides them.
  x64's caller-cleanup let 21 counts drift; moving the same code
  under stdcall made them matter, and checking them found three that had
  been dropping arguments on x64 all along.
