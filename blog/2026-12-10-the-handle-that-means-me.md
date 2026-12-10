---
title: "The handle that means \"me\": what a child inherits, and a copy that was its original"
date: 2026-12-10
issue: [298, 299, 300]
tags: [processes, kernel32, testing]
description: "A child got every file its parent had open, inheritable or not, and none of its process or thread handles; and the classic way to hand a child a handle to its parent, DuplicateHandle(GetCurrentProcess()), gave back the pseudo handle itself, which in the child means the child."
---

OTW runs unmodified Windows programs on its own kernel. #296 made the
events, mutexes and semaphores a parent marks inheritable reach its child.
That left the rest of what a process holds: its files, and its handles to
processes and threads. Three bugs were found there, and one of them hid
behind a fourth.

On Windows a handle reaches a child only when two things are true:

| The handle | The call |
|---|---|
| is marked inheritable: `SECURITY_ATTRIBUTES.bInheritHandle` in the call that made it, `bInheritHandle` of `OpenProcess`/`OpenThread`/`DuplicateHandle`, or `SetHandleInformation(h, HANDLE_FLAG_INHERIT, ...)` | `CreateProcess(..., bInheritHandles = TRUE, ...)`, or the handle is in its `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` |

It then has the handle at the same number, still marked inheritable.

## Two kinds of handle, two sets of rules

OTW keeps two kinds of handles (the previous post, *Two numbering spaces*,
has the numbers). `kobj` holds what processes share: pipes, sections, and
since #291/#296 shared events, mutexes and semaphores. `kobj` knows each
handle's inherit flag, and `spawn::prepare` copies the marked ones into a
new child. Everything else is the process's own: files in
`SharedState::files`, and processes, threads and timers in
`SyncState::objects`. For those, nothing kept an inherit flag at all.

What `prepare` did with them:

```mermaid
flowchart LR
    subgraph Parent["Parent's own handles"]
        F1["file, SA inherit TRUE"]
        F2["file, no SA"]
        P["process handle, SetHandleInformation(INHERIT)"]
        T["thread handle, OpenThread(.., TRUE, ..)"]
    end
    subgraph Before["Child, before"]
        B1["file"]
        B2["file"]
    end
    subgraph After["Child, now"]
        A1["file"]
        A3["process"]
        A4["thread (another process's)"]
    end
    F1 --> B1
    F2 --> B2
    F1 --> A1
    P --> A3
    T --> A4
```

- **Every file** (#298): with `bInheritHandles`, the child got a clone of
  every open file of its parent, whatever the file's flag; `CreateFile`
  never read its `SECURITY_ATTRIBUTES`, and `SetHandleInformation` /
  `GetHandleInformation` answered only for `kobj` handles (for a file,
  `GetHandleInformation` always said "not inheritable", and the child
  got it anyway). On Windows a file opened the default way stays the
  parent's: when the parent closes it, it is closed, sharing violations
  end and a delete-on-close happens, even while the child runs. In OTW the
  child held a clone open until it ended.
- **No process or thread handle** (#299): those were never marked or
  copied. A child told "wait on handle 0x214" (a crash reporter, an
  updater waiting for the program it replaces to exit) waited on a number
  it did not have.

## The handle that means "me"

Writing the test for #299 turned up the surprise. The textbook way for a
parent to give a child a handle to itself is

```c
HANDLE self;
DuplicateHandle(GetCurrentProcess(), GetCurrentProcess(),
                GetCurrentProcess(), &self, SYNCHRONIZE,
                TRUE /* inheritable */, 0);
// "--parent-handle=%p", self
CreateProcess(..., TRUE, ...);
```

`GetCurrentProcess()` is not a handle but a pseudo handle, `-1`
(`0xFFFFFFFF`), that means "the calling process" wherever it is used;
`DuplicateHandle` turns it into a real handle that names this process
from anywhere. OTW's `DuplicateHandle` sends a duplicate within the same
process to KERNEL32's, which knew two cases: a thread handle (or
`GetCurrentThread()`'s pseudo handle, #137) and a file. Anything else came
back as the handle it was given:

```rust
None => args[1],   // the "copy" is the source
```

So `self` was `0xFFFFFFFF`. In the parent it worked by accident: every
call that takes a process handle reads `-1` as "this process". Passed to a
child, the same number means the child:

```mermaid
sequenceDiagram
    participant P as Parent (pid 0x40)
    participant C as Child (pid 0x41)
    P->>P: DuplicateHandle(-1, -1, -1, &self, TRUE)
    Note over P: before: self = 0xFFFFFFFF<br/>now: self = 0x21C, a Process{pid 0x40}
    P->>C: CreateProcess("child --parent-handle=self", bInheritHandles)
    C->>C: WaitForSingleObject(self, INFINITE)
    Note over C: before: -1 is the child itself,<br/>which never ends while it waits
    Note over C: now: 0x21C is its parent;<br/>the wait ends when the parent does
```

A child waiting for its parent to exit waited for itself, which on Windows
too never returns.

## A copy that was its original

#300 said that `DuplicateHandle` of an event, mutex or semaphore within its
own process returned the same number, "so closing the copy closes the
original". The first half was right, for every kind the KERNEL32 path did
not know: events, mutexes, semaphores, process handles, timers. The
second half did not happen, for a reason that is a bug of its own:
`CloseHandle` of a process's own event, mutex, semaphore, timer, thread or
process handle never removes it from `SyncState::objects`. KERNEL32's
`CloseHandle` closes files (and `ipc`'s closes `kobj` handles); the rest
stays valid after it is closed. So the original survived the copy's close,
but only because no close ever did anything to it. That is filed as #305
(a leak of every such object, and handles that stay usable after
`CloseHandle`); fixing it here would have changed which threads' ends are
seen (`thread_ended` looks for a `Thread` object with an exit code).

## The fix

- **Own handles have an inherit flag**: `SharedState::own_inheritable`,
  set by `CreateFile`'s `SECURITY_ATTRIBUTES` (and `CreateFile2`'s, and
  `OBJ_INHERIT` in `NtCreateFile`'s attributes), `OpenProcess`'s and
  `OpenThread`'s `bInheritHandle`, `CreateProcess`'s
  `lpProcessAttributes`/`lpThreadAttributes`, `DuplicateHandle`'s
  `bInheritHandle`, and `SetHandleInformation`; `GetHandleInformation`
  reads it; `CloseHandle` forgets it.
- **`prepare` takes only those** (or those listed in
  `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`): files by number as before, and
  process and thread handles as the child sees them. A process handle
  names the same process; a handle to one of the parent's threads becomes
  a handle to another process's thread (`RemoteThread`), which is
  signalled when the thread ends. The child keeps them inheritable, for
  its own children.
- **Every duplicate is a handle of its own**: `GetCurrentProcess()`'s gives
  a real handle to this process; a process or thread handle's a new handle
  to the same one; an event, mutex or semaphore is shared into `kobj` (as
  #296 already did for an inheritable copy) and the copy gets a number of
  its own, so closing either leaves the other (timers, which `kobj` cannot
  share yet, are #306). `TerminateProcess` takes a
  real handle to the calling process as it takes `-1`.

Standard handles are untouched: `STARTUPINFO`'s go to the child through
`std_handle_for`, whether marked or not, which is how installers and
console programs redirect output through pipes.

One program had to be checked before narrowing the files: WiX's Burn
passes its own executable to the copy of itself it starts, as
`-burn.filehandle.self=<n>` and `-burn.filehandle.attached=<n>`. It opens
the first with an inheritable `SECURITY_ATTRIBUTES` and makes the second
with `DuplicateHandle(..., bInheritHandle = TRUE, ...)`, both of which now
mark the handle, so both still reach the copy.

## The tests

Three unit tests of OTW alone, in `spawn.rs`, with Rust functions standing
in for the programs (each child has its own process id and Win32 state, as
the runners start one):

- a parent opens six files, one per way to mark (or unmark) a handle; a
  child started without `bInheritHandles` has none, one started with it
  has exactly the three marked, inheritable in turn, and reads the
  inherited one;
- a parent starts a child that sleeps, marks its handle inheritable, makes
  an inheritable handle to itself and to one of its threads, and two that
  are not; a second child has the three at their numbers, sees its
  parent's process id and thread id through them, and waits through the
  inherited handle until its sibling ends (exit code 5);
- every duplicate of an event, semaphore, mutex, process or thread handle
  is a new number; what one handle does the other sees; closing either
  leaves the other working.

## What it teaches

A pseudo handle is a value that means something different in every
process. Any path that hands a handle on, to another process or by
inheritance, has to turn it into a real one first, and "return what you
were given" is the one answer that is always wrong for it. And when a bug
report predicts a symptom that does not happen, the reason it does not is
worth finding: here it was a second bug.
