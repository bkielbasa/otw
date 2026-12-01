---
title: "When CreateProcess stopped blocking: the bugs a synchronous child had been hiding"
date: 2026-11-29
issue: [3]
tags: [processes, concurrency, registry, installer, kernel32]
description: "What changed when CreateProcess stopped running the child inside the parent's call, and the shared-state bugs, like a last-writer-wins registry, that serial children hid."
---

For a long time OTW's `CreateProcess` had an unusual implementation: the
child ran **inside the parent's call**. The parent was frozen until the
child ended, and only then did `CreateProcess` return. Only `ShellExecute`
and elevated children ran alongside their parent.

That works surprisingly often, because many programs start a child and wait
for it anyway. This post is about what it broke, what fixing it took, and,
the most interesting part, which bugs had been invisible all along because
nothing ever ran at the same time.

## What a synchronous child breaks

From the issue:

- NSIS's `Exec`, and the "Run <program>" checkbox on an installer's Finish
  page: the installer stayed open until the program closed.
- Launchers and updaters that start another program and keep running, or
  wait with a timeout.
- Programs that start a helper and talk to it over pipes, window messages
  or events. A parent could not read a child's output while it ran.

## The change

`CreateProcess` now returns at once with handles to the new process, which
runs on its own: on bare metal as a kernel task of its own, on whatever CPU
the scheduler gives it; in the headless Linux test runner on a host thread
with its own emulated CPU.

```mermaid
sequenceDiagram
    participant P as Parent
    participant O as OTW
    participant C as Child
    rect rgba(200, 0, 0, 0.08)
    Note over P,C: Before: the child runs inside the parent's call
    P->>O: CreateProcess
    O->>C: run
    Note over P: frozen
    C-->>O: ends
    O-->>P: returns (the child is already gone)
    end
    rect rgba(0, 160, 0, 0.08)
    Note over P,C: After: the child runs alongside
    P->>O: CreateProcess
    O->>C: start (own task or host thread)
    O-->>P: returns at once with process and thread handles
    par
        P->>P: keeps running, reads the child's pipe
    and
        C->>C: runs
    end
    P->>O: WaitForSingleObject(process)
    C-->>O: ends
    O-->>P: wait satisfied, GetExitCodeProcess gives the code
    end
```

Both use one module, `src/win32/spawn.rs`, which
replaced the separate `ShellExecute` and elevation paths. The commit
(c10c1b1) lists what had to work as on Windows:

- `WaitForSingleObject`/`WaitForMultipleObjects` on the process or thread
  handle wait for its end, also from a thread that is off the CPU;
  `GetExitCodeProcess` and `GetExitCodeThread` return `STILL_ACTIVE` until
  then.
- `CREATE_SUSPENDED` starts on `ResumeThread`.
- With `bInheritHandles`, inheritable handles keep their numbers in the
  child.
- `STARTUPINFO`'s standard handles (`STARTF_USESTDHANDLES`), otherwise the
  parent's, reach `GetStdHandle` and the C runtimes' stdin and stdout.
- `CreatePipe` and `ReadFile`, `WriteFile`, `PeekNamedPipe`, `GetFileType`,
  `SetHandleInformation` on pipes, for 32-bit programs too.
- `TerminateProcess` of a running child ends it with the given code, closes
  its handles, and breaks its pipes.

## What had been hiding

The issue's closing comment lists three problems "that only stayed hidden
while children ran inside their parent's call".

**The registry was last-writer-wins.** Each host thread, and each kernel
task, kept **its own copy** of the registry and wrote all of it back when
it saved. When processes ran one after another that was indistinguishable
from a shared registry. As soon as two ran at once, a program did not see
what another had not yet saved, and the last one to save overwrote the
other's changes:

```mermaid
sequenceDiagram
    participant A as Process A (own copy)
    participant D as Saved registry
    participant B as Process B (own copy)
    D->>A: load the whole tree
    D->>B: load the whole tree
    A->>A: write key X
    B->>B: write key Y
    A->>D: save the whole tree (has X)
    B->>D: save the whole tree (has Y, not X)
    Note over D: X is lost, and B never saw it
```

The fix (commit 53b99aa) made every process work on the
same tree, as on Windows: one per drive C:, with the eight most recently
used trees kept in memory.

**Waits did not see a child's exit.** A thread waiting off the CPU never
noticed that a child process had ended: a case that could not arise while
every child finished inside `CreateProcess`.

**Scripted test input got lost between parent and child.** The headless
runner feeds programs scripted input. Now that two programs run at once,
the input is lent to the new program and given back when it ends (to the
nearest ancestor still running), and meanwhile the parent neither reads the
script again nor exits for being idle.

## Checking it

All 789 tests passed and the real-installer tests (IE5, IrfanView 32/64,
Notepad++, NotepadNext) passed. On bare metal a parent ended while its
child ran on, and a child's output was read through a pipe. Firefox loaded
pages over HTTP and HTTPS in two tabs, closed normally with exit code 0,
and every `firefox.exe` process ended.

One more thing was found and fixed along the way: on the old code,
Firefox's launcher process **became the browser itself** after the browser
exited, and never exited cleanly.

What was left over is instructive too. Firefox's launcher starts the
browser suspended and prepares it with `WriteProcessMemory` and
`VirtualAllocEx`. At this point those calls only worked on the calling
process, so the launcher killed the browser and ran as the browser itself.
(Cross-process memory calls came later, with the sandbox work.)

## What it teaches

- **Serial execution hides shared-state bugs.** A per-process copy of a
  shared database is correct exactly as long as nothing overlaps. Changing
  scheduling is a good way to find out which "shared" state is really
  shared.
- **Process creation is a bundle of contracts.** Handle inheritance by
  number, standard handles, suspended start, `STILL_ACTIVE`, and pipe
  semantics all assume the parent keeps running.
- **Test harnesses have concurrency bugs too.** Scripted input had a single
  owner by accident; with concurrent processes it needed an explicit
  hand-off.
