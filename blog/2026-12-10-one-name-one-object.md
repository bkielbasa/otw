---
title: "One name, one object: named and duplicated mutexes, events and semaphores shared across processes, and a mutex that was never abandoned"
date: 2026-12-10
issue: [290, 291]
tags: [concurrency, processes, kernel32, sandbox, firefox, testing]
description: "A named event, mutex or semaphore was an object of each process's own, so another process opening the name got a second object. A mutex given to another process became an event nothing ever set, and a semaphore could not be given at all. Now all three live in one session-wide namespace with Windows' rules, and a mutex whose owner ends is abandoned."
---

OTW runs unmodified Windows programs on its own kernel. Most of what a
program does stays inside its own process, so OTW keeps a process's
synchronisation objects (events, mutexes, semaphores, waitable timers) in
that process's own state: a wait on them takes no lock but the process's,
which matters for programs like VLC that wait thousands of times a second.

Windows keeps them in the kernel, and that is where some of them must be,
because two processes can see the same one. There are three ways in:

1. **A name.** `CreateMutexW(NULL, TRUE, L"MyApp-SingleInstance")` in one
   process and the same call in another give two handles to *one* mutex;
   the second call fails over to opening it and sets `ERROR_ALREADY_EXISTS`.
2. **`DuplicateHandle`** into another process.
3. **Inheritance**: a handle marked inheritable, or listed in
   `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`, reaches a child process.

OTW handled one case of one of these: an *event* given to another process
with `DuplicateHandle` (the NSIS UAC plug-in's two installers ping each
other that way) moved into the kernel objects shared by all processes. The
rest did not work.

## The symptom

While fixing #281 (a lone thread's endless wait on something another
process could still set "succeeded" at once), the tests showed three holes:

| What the program does | Windows | OTW before |
|---|---|---|
| Process B creates or opens a name A created | the same object, `ERROR_ALREADY_EXISTS` | a new object of B's own, no error |
| A `SetEvent`s a named event B waits on | B's wait ends | B waits for good |
| A second instance's `CreateMutex` of a single-instance guard's name | `ERROR_ALREADY_EXISTS`: "already running" | success: two instances |
| `OpenMutex` of a name an event has | `ERROR_INVALID_HANDLE` | the event |
| A `DuplicateHandle`s a mutex into B; A releases it, or ends | B's wait ends (`WAIT_OBJECT_0` / `WAIT_ABANDONED`) | B's handle is an event nothing ever sets |
| `DuplicateHandle` of a semaphore | a handle in B | `ERROR_INVALID_HANDLE` ("not shareable") |
| A thread ends holding a mutex (any process) | the next wait gets `WAIT_ABANDONED` | `WAIT_OBJECT_0`, as if released |

The mutex row came from a deliberate shortcut. Chromium's sandbox (which
Firefox uses) gives every sandboxed child a handle to a mutex the broker
holds for as long as it runs; the child waits on it to learn that the
broker died. OTW gave the child a manual-reset event that was never set:
right while the broker ran, and wrong once it ended. Since #281 a lone
thread waiting on it would park for good rather than "succeed", so the
shortcut had to go.

## The cause

The names lived in a `HashMap<String, u32>` in each process's
`SyncState`, lower-cased. Each process had its own map, so a name was only
ever found again by the process that made it. And lower-casing was wrong
too: Windows compares the names of events, mutexes, semaphores and
sections case-sensitively (only the `Global\` and `Local\` prefixes, which
are object-directory symbolic links, are matched in any case).

The kernel objects every process shares (`kobj`) already had a namespace:
named sections and job objects lived there. They had a shared event too,
for the UAC case. So the fix generalises those rather than adding a third
mechanism.

## The fix

```mermaid
flowchart LR
    subgraph A["Process A (SyncState)"]
        AL["own objects<br/>(unnamed, never shared):<br/>no lock but A's"]
        AS["shared: handle → kobj"]
    end
    subgraph B["Process B (SyncState)"]
        BL["own objects"]
        BS["shared: handle → kobj"]
    end
    subgraph K["kobj (one lock, every process)"]
        N["names: one namespace<br/>sections, jobs,<br/>events, mutexes, semaphores"]
        E["Event {manual, signaled}"]
        M["Mutex {owner thread, owner pid,<br/>count, abandoned}"]
        S["Semaphore {count, max}"]
    end
    AS --> E & M & S
    BS --> E & M & S
    N --> E & M & S
```

- **One kind of shared object, three shapes.** `kobj::Object` gained
  `Mutex` and `Semaphore` next to `Event`. A process's handle to one is
  noted in its `SyncState::shared`, and every operation on such a handle
  (wait, `SetEvent`, `ReleaseMutex`, `ReleaseSemaphore`, `PulseEvent`) goes
  to `kobj`, which wakes the waiters of *every* process with a handle.
- **Named objects are born shared.** `CreateEvent/Mutex/Semaphore` with a
  name go straight to `kobj::create_sync`, which looks the name up in the
  one namespace sections and jobs use: the same kind there gives a new
  handle and `ERROR_ALREADY_EXISTS` (a mutex is then *not* taken, whatever
  `bInitialOwner` said); another kind gives `ERROR_INVALID_HANDLE`. `Open*`
  checks the kind the same way, or says `ERROR_FILE_NOT_FOUND`. The name
  key: `Local\x` and `x` are the session's `x`, `Global\x` the system's,
  the rest case-sensitive.
- **Unnamed objects stay the process's own** until it gives one away:
  `DuplicateHandle` into another process, `SetHandleInformation(...,
  HANDLE_FLAG_INHERIT)` or a handle list for a child moves its state into
  `kobj` (`sync::share`, the old `share_event` generalised) and from then
  on it lives only there. VLC's waits on its own events never touch the
  shared lock. (An object made inheritable through the `SECURITY_ATTRIBUTES`
  of its `Create*` call is not shared yet: that would also make every
  64-bit child started with `bInheritHandles` a "helper" sharing its
  parent's handles, a change of its own, #296.)
- **An object lives while a process has a handle to it.** Closing the last
  handle removes it and its name, so the next instance of a program that
  guards itself with a named mutex is the first again.
- **Abandonment.** A mutex records the thread that owns it (thread ids are
  system-wide in OTW) and that thread's process. When a thread ends, the
  mutexes it held, in the process's own state and in `kobj`, become free
  and `abandoned`; when a process ends, `close_all` does the same for all
  of its threads before closing its handles. The next wait to take one gets
  `WAIT_ABANDONED_0 + index` (`STATUS_ABANDONED_WAIT_0` through
  `NtWaitForSingleObject`, the same number), and only that one.

A wait on several handles, some shared, looks at and takes the shared ones
under one hold of the `kobj` lock, so another process cannot take one
between the look and the take of a `WaitForMultipleObjects(..., TRUE, ...)`.

```mermaid
sequenceDiagram
    participant B as Process B (sandboxed child)
    participant K as kobj
    participant A as Process A (broker)
    A->>K: CreateMutex(owned) ... DuplicateHandle into B
    Note over K: Mutex{owner: A's thread}
    B->>K: WaitForSingleObject(mutex, INFINITE)
    Note over B: not free: parks
    A--xA: ends
    A->>K: close_all(A): abandon A's mutexes
    K-->>B: woken: WAIT_ABANDONED_0, B's thread owns it
```

## How it is tested

The tests are unit tests of OTW's code with two simulated processes (each
an `ApiContext` with its own process id and system-wide thread ids, as the
runners start them), no VM and no real program:

- a named event made in A and created again in B gives B
  `ERROR_ALREADY_EXISTS` and the same auto-reset event: A's `SetEvent`
  ends a wait in B, which takes it; a lone thread of A, waiting for good,
  is woken when B sets it 50 ms later;
- names are case-sensitive, `Local\` is no prefix, `Global\` is a
  namespace of its own; an event's name refused for a mutex or semaphore
  with `ERROR_INVALID_HANDLE`;
- a single-instance mutex: the second `CreateMutex` says it exists, does
  not own it, cannot release it (`ERROR_NOT_OWNER`); ownership and
  recursion counts as A and B take turns; the name is free once the last
  handle closes;
- `WAIT_ABANDONED` when the owning thread ends (once), when the owning
  process ends (a lone thread waiting in the other process is woken), in
  the process's own mutexes too, and from a wait on all;
- a mutex `DuplicateHandle`d into B signals there when A releases it, and
  is abandoned there when A ends; a semaphore `DuplicateHandle`d into B
  counts the same in both (and refuses a release past its maximum in
  either);
- unnamed objects stay in the process's own state.

## What it teaches

Two shortcuts that were each right for the program that prompted them (a
per-process map of names for programs that only ever opened their own; an
event nothing sets for a broker that never ended in the tests) added up to
a model that was wrong for every program that uses names to talk to *another*
process. On Windows the object, not the handle, is the unit of identity,
and everything else (`ERROR_ALREADY_EXISTS`, the kind check, lifetime by
handle count, abandonment) follows from the object living in one place. Keeping the
fast path for objects that never leave their process is fine, as long as
an object that does leave moves to that one place for good.
