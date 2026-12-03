---
title: "fs:[0x24] and the window's thread: the places a program finds a thread id"
date: 2026-12-03
issue: [112, 111, 104]
tags: [kernel, processes, user32, testing]
description: "Thread ids became system-wide, but two places still gave the wrong one: a 32-bit thread block with nothing at NT's ClientId offsets, and another process's window reported as its process's first thread. A hand-built test program reads fs:[0x24] the way NT's GetCurrentThreadId does."
---

A follow-up to [Thread 3 of which process?](2026-12-01-thread-ids-and-silent-stubs.md),
where OTW's thread ids became system-wide: every process and thread id
now comes from one counter, as on Windows. That fixed the API answers
(`GetCurrentThreadId`, `OpenThread`, Toolhelp). It left two places where
a program finds a thread id *without* asking the function that was fixed.

## Part 1: the id in the thread block

### What NT keeps at fs:[0x20]

On 32-bit Windows NT, `FS` points at the thread's TEB, and the TEB starts
with the NT_TIB (exception list, stack bounds, `Self` at 0x18) followed
by the thread's `CLIENT_ID`:

| offset | NT (TEB) | Windows 95 (TIB/TDB) |
|---|---|---|
| 0x00 | ExceptionList | ExceptionList |
| 0x04 / 0x08 | StackBase / StackLimit | StackTop / StackLow |
| 0x18 | Self | pTIBSelf |
| **0x20** | **ClientId.UniqueProcess** | DebugContext |
| **0x24** | **ClientId.UniqueThread** | pCurrentPriority |
| 0x2C | ThreadLocalStoragePointer | pvTLSArray |
| 0x30 | ProcessEnvironmentBlock | pProcess (the PDB) |

NT's own `GetCurrentThreadId` is three instructions:

```
mov eax, fs:[0x18]     ; the TEB
mov eax, [eax+0x24]    ; ClientId.UniqueThread
ret
```

and compilers and runtimes inline the same read (`mov eax, fs:[0x24]`)
where they want the id cheaply, for example to tell whether the running
thread owns a lock. They never call anything, so no API fix reaches them.

### What OTW's 32-bit thread block had

OTW's 32-bit thread block began life as a Windows 95 one: the first
32-bit programs it ran were Windows 95 programs, and the headless runner
still fills in some Windows 95 fields (a 16-bit thunk list at 0x10, a
selector at 0x0C). Nothing was written at 0x20 or 0x24, so both read 0.
A new thread's block was a copy of the first thread's, so even a value
written there would have named the first thread on every thread. The
64-bit TEB had been given ClientId (at gs:[0x40]/gs:[0x48]) in #86; the
32-bit one had been left out.

```mermaid
flowchart LR
    subgraph before["Before"]
        A1["thread 0x1004<br/>fs:[0x20] = 0<br/>fs:[0x24] = 0"]
        A2["thread 0x100C (copy)<br/>fs:[0x20] = 0<br/>fs:[0x24] = 0"]
    end
    subgraph after["After (NT-flavoured program)"]
        B1["thread 0x1004<br/>fs:[0x20] = pid 0x1000<br/>fs:[0x24] = 0x1004"]
        B2["thread 0x100C (copy, then its own)<br/>fs:[0x20] = pid 0x1000<br/>fs:[0x24] = 0x100C"]
    end
    before --> after
```

### Only for programs told they run on NT

OTW tells a 32-bit program it runs on Windows 95 unless the program asks
for more: a subsystem version of 5 or later in its header, or imports
that only NT has. A Windows 95 program on Windows 95 finds a debug
context and a pointer at those offsets, not ids, so the ids go only into
the thread blocks of programs that are told they run on NT (the same test
that decides what `GetVersionEx` answers). Both runners do it the same
way, through one function in `kernel::layout` that builds a new thread's
block from the first thread's: its own exception chain, stack bounds and
self pointer, and for an NT program its own ClientId.

```mermaid
sequenceDiagram
    participant P as program (thread 1)
    participant K as OTW kernel
    participant S as Win32 subsystem
    P->>K: CreateThread(start, param)
    K->>S: new_thread_id()
    S-->>K: 0x100C (system-wide)
    K->>S: windows_version(), process_id()
    S-->>K: 10.0 (NT), 0x1000
    K->>K: thread_tib32(first block, stack, self, ClientId 0x1000/0x100C)
    K-->>P: handle
    Note over K: the new thread runs with FS at its own block:<br/>fs:[0x24] = 0x100C = GetCurrentThreadId()
```

(The id is now taken before the block is written; before, it was taken
after, which is one reason the copy could not have named the new thread.)

### A test program that reads fs:[0x24]

No real program in OTW's test set failed visibly on this, so the check is
a hand-built PE (`scripts/build-tids-pe.py`, no compiler needed: the
script emits the machine code, headers and imports). Its header asks for
Windows 2000. Its first thread calls `GetCurrentThreadId` and
`GetCurrentProcessId` and compares each answer with `fs:[0x24]` and
`fs:[0x20]`; then it starts a second thread that does the same, and also
checks that its `fs:[0x24]` is not the first thread's id. The exit code
says which check failed.

Before the fix it exits with 1 (the first thread's `fs:[0x24]` is 0);
after it, with 0, on the headless runner (`tests/tids_vm.rs`) and on the
bare-metal kernel in a VM, started from the Run dialog:

```
OTW kernel: C:\OTW\TIDS.EXE ran 0 ms, 9 system calls, 2 threads
OTW kernel: TIDS.EXE exited with 0
```

Unit tests
pin the block a new thread gets, for an NT program and for a Windows 95
one (whose fields at 0x20 stay as they were).

## Part 2: whose thread is that window?

`GetWindowThreadProcessId(hwnd)` answers with the thread that created the
window. OTW keeps one system-wide table of windows (window handle to
process) so that a process can send to, post to and ask about another
process's windows. It did not keep the thread: for another process's
window, OTW answered with that process's first thread.

That is right for the many programs that make all their windows on their
main thread, and wrong for the ones that don't: an installer's progress
window made by a worker thread, Firefox's windows. A caller that then
does `PostThreadMessage(tid, ...)` or `AttachThreadInput(mine, tid, TRUE)`
talks to the wrong thread.

```mermaid
sequenceDiagram
    participant A as process A
    participant T as system window table
    participant B2 as process B, thread 0x1010
    B2->>T: CreateWindow -> hwnd (B, thread 0x1010)
    A->>T: GetWindowThreadProcessId(hwnd)
    Note over T: before: (B, B's first thread 0x100C)<br/>after: (B, 0x1010)
    T-->>A: pid B, tid 0x1010
```

The table now keeps each window's thread next to its process, noted when
the window is created; a window whose thread was never noted still falls
back to the process's first thread.

## Part 3: whose message box?

A small one found with the taskbar work of #100: `MessageBox(NULL, ...)`
was made owned by the program's active window. On Windows a message box
without a window is unowned: it gets its own taskbar button and disables
nothing. Since the taskbar follows Windows' rule (owned windows get no
button), such a box had no button on OTW. It is now unowned, still
centred on the active window when there is one; `MessageBox(hwnd, ...)`
stays owned by `hwnd`'s top-level window.

## What it teaches

- A fix to an API is not a fix to the data the API reads. NT's
  `GetCurrentThreadId` is a memory read, and so is plenty of code that
  never calls it; the TEB is part of the ABI.
- The same structure at the same address can mean different things to
  different Windows versions. OTW decides per program which one it is
  emulating, and the thread block has to follow that decision too.
- When a table maps handles to owners, ask what granularity callers
  need. "Which process" was enough to route a message; "which thread" is
  what the API promises.
