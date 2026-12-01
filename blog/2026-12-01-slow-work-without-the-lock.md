---
title: "Reading a file without holding the door: slow work outside a process's lock"
date: 2026-12-01
issue: [89, 90, 91, 102, 79]
description: Firefox's file calls, name lookups and even OTW's own profiler held a process's lock while the disk or the network worked, and every other thread of Firefox waited. Doing that work without the lock means taking what it needs first, and looking again at everything afterwards.
tags: [performance, locking, concurrency, firefox, kernel32, filesystem, winsock, profiling]
---

OTW runs a Windows program's threads on all CPUs, but its Win32 subsystem
is single-threaded: every call a program makes runs with its process's lock
held (the "big lock"), taken when a thread leaves program code and given up
when it goes back. [An earlier post](2026-12-01-ctrl-l-and-the-process-lock.md)
made that lock fair. Fairness bounds how long a thread waits *in line*; it
does nothing about a holder that keeps the lock for two seconds. Three such
holders were left over (#89, #90, #91), and Firefox's main thread waited
behind all of them: a URL typed right after Ctrl+L still landed partly in
the page (#79).

## Who held the lock, and for how long

The kernel logs every wait for a process's lock of 250 ms or more
(`OTW_TRACE_LONG_WAITS=250`), with what the holder was doing. During
Firefox's first run on a fresh profile:

```
[lock] ...: a thread waited 2087 ms for it, held by one that took it at ... (in kernel32.dll!MoveFileExW)
[lock] ...: a thread waited 387 ms for it, held by one that took it at ... (in WSOCK32.dll!#52)
[lock] ...: a thread waited 751 ms for it, held by one that took it at src/process.rs:121
```

- **File calls.** On the bare-metal kernel the files of drive C: are read
  and written whole: opening a file reads all of it, closing a handle that
  wrote writes all of it back, renaming a file first writes back what its
  open handles changed. Firefox's first run imports its remote settings
  into IndexedDB (hundreds of files) and writes its SQLite databases, so
  `CreateFileW`, `CloseHandle` and `MoveFileExW` held the lock from
  milliseconds to two seconds each (115 long waits behind `MoveFileExW`,
  110 behind `CreateFileW`).
- **Name lookups.** `gethostbyname` (WSOCK32 ordinal 52) waited for the
  name servers with the lock held: 212 waits of 250 ms or more.
- **The profiler.** Every report copied every module's export names,
  sorted, under each program's lock. xul.dll alone has tens of thousands;
  that held Firefox's lock for about a second per report. With a report a
  second, Firefox was "not responding" most of the time: the measuring
  tool changed what it measured.

## Why not just give the lock up?

OTW already gives the lock up around waits (`lock::unlocked`). The same
call around a file read looks like a one-line fix, and it is not, for three
reasons.

**The caller may be in the middle of something.** A call that holds a
`RefCell` borrow of the process's state across the file read would let
another thread at that state. Rust's `RefCell` is not thread-safe; with
the lock given up, two threads using it is a data race, not a panic.

**Other locks.** The file layer has locks of its own: the list of open
files, each open file's contents, the share-mode table, the kernel object
table. If the process lock were given up *inside* them, the thread would
take the process lock again while holding, say, the open-files list, while
another thread holds the process lock and waits for that list: a deadlock.
`File::drop` writing back the whole file runs wherever the last handle
goes, including inside the kernel object table's lock.

**Per-call state.** The process keeps a few things about "the call being
made": which thread makes it (whose impersonation token access checks
use) and its last error, loaded from the thread's TEB at entry and stored
back at exit. Another thread's call made in between overwrites them.

## Take, work, publish

So the slow part of each call is done in three steps:

```mermaid
sequenceDiagram
    participant T as Thread (CreateFileW)
    participant L as Process lock
    participant S as Process state
    participant D as Drive C:
    participant M as Main thread
    T->>L: holds it (a system call)
    T->>S: take: token, current directory
    T->>L: give up
    M->>L: takes it, handles its keys, gives it up
    T->>D: find the file, check share modes, read it whole
    T->>L: take again
    T->>S: publish: new handle, share mode, path
    T->>S: put back its own last error and thread
```

1. **Take**, with the lock, what the work needs out of the process: who
   the process acts as (its token) and its current directory, copied into
   a `Paths` value.
2. **Work** without the lock. The work is a closure that must be `Send`,
   and the process's state lives in `Rc<RefCell<…>>`, which is not: the
   compiler refuses a closure that touches the process. It may touch only
   its own copies and what is shared between processes anyway (the drive,
   the share-mode table, the name cache), each with its own lock.
3. **Publish**, with the lock again: a handle is allocated and the open
   file put in the process's table; the call's own last error and thread
   are put back.

The lock is given up only when it is safe, and otherwise the work runs as
before, with it held:

- this thread holds it from its own system call, not the desktop looking
  at a program (an "urgent" hold: what the desktop looks at must not change
  under it);
- no borrow of the process's state (or its module list) is held across the
  call;
- the call is one of the file calls (`CreateFileW`, `CloseHandle`,
  `MoveFileExW`, `DeleteFileW`, `GetFileAttributes(Ex)W`,
  `CreateDirectoryW`, `FindFirstFileW` and their `Nt` forms). `LoadLibrary`
  also reads files, but two threads loading one DLL at once would both map
  it: it keeps the lock, as Windows' loader keeps its own;
- the process said how to tell its state is in use (the bare-metal kernel
  does; the hosted test runner, whose threads keep their own copies of the
  memory map, does not, and keeps the lock).

What another thread did meanwhile is looked at again when the lock is
back, as it would be across processes, which already ran concurrently:
the share-mode table is checked without the lock and taken when the handle
is published, and a file another thread opened in between makes that step
fail with a sharing violation, as before.

### The open-files list

One more lock was in the way. All handles of a file share one copy of its
contents, kept in a list of open files; opening a file read it *with that
list locked*, so a thread asking any open file's size (holding its own
process's lock) waited for the whole read. Now the read is done with the
list unlocked, and the result is published only if nothing changed:

```mermaid
flowchart TD
    A[open path] --> B{open already?}
    B -- yes --> R[share its contents]
    B -- no --> C{a write to it under way?}
    C -- yes --> A
    C -- no --> D[note writes begun; read the file, list unlocked]
    D --> E{opened by another thread meanwhile?}
    E -- yes --> R
    E -- no --> F{a write began meanwhile?}
    F -- yes --> A
    F -- no --> G[publish what was read]
```

Writes to the disk (write-back, rename, delete) count themselves, begun
and ended, per group of paths. An open that raced a handle's write-back
reads the file again instead of publishing the old contents; after three
tries it reads with the list locked, as before.

## Name lookups and connects

A name lookup is asked for before the call proper, without the lock, and
the answer goes into the resolver's cache; the call then finds it there.
A blocking socket's `connect` used to wait up to 20 s for the connection
with the lock held; it now starts the connection and waits for it a
millisecond at a time without the lock, as `recv` already did.

## The profiler

The report now copies only each module's name and place under the lock,
finds the modules the samples fell in without it, and takes the lock again
only for the modules that were sampled, to look up the exports nearest the
sampled offsets in one pass: for each export, a binary search among the
sorted sample offsets, keeping only the greatest export below each. Tens
of thousands of exports cost a few milliseconds, and only their winning
names are copied. Writing the unit test for it turned up an old bug: the
export table holds addresses, the samples offsets, and the comparison
mixed the two, so the profile never named an export at all.

## Before and after

The same session on master and with the change, on bare metal (QEMU on
the build machine, 8 CPUs, a kernel built with `OTW_PROFILE=1` and
`OTW_TRACE_LONG_WAITS=250`): a fresh image, a new account, Firefox's
first run, a test page whose `<input>` logs its `keydown` and `blur`
events with `performance.now()`, then Ctrl+L followed at once by nine keys
40 ms apart, a few times.

| | master | with the change |
|---|---|---|
| waits of 250 ms or more for Firefox's lock | 150 (115 behind `CreateFileW`), longest 1.18 s | 1 and 15 in two sessions, none behind a file call, a lookup or the profiler (the rest behind `LoadLibraryExW` and `CreateProcessAsUserW`, ~300 ms) |
| longest wait per 10-second profile, after start-up | 25 ms to 1.18 s | 12 to 100 ms |
| Ctrl+L, first three rounds: keys in the address bar | 0 of 9, 7 of 9 (Ctrl+L took 1.1 s), 9 of 9 | 9 of 9 three times (Ctrl+L took 71 to 94 ms) |

The waits that remain are behind starting a process (its executable is
read with the parent's lock held, #106) and loading a DLL.

In five more rounds with the profiler on, two still sent every key to the
page. The culprit was the measuring tool again, in another way: the
profiler's report runs in the desktop's own loop every ten seconds, and
while it formats tens of thousands of samples the desktop delivers no
keys (its steps took up to 330 ms), so they arrive in a burst (#105). The
same session with a kernel built without the profiler put the whole URL
in the address bar in 8 rounds of 8, with Ctrl+L taking 56 to 83 ms, and
had one wait of 250 ms or more for Firefox's lock in all.

## And the calls that need no lock at all

With no call holding the lock for long, a different cost showed (#102):
Firefox's main process takes the lock some 200,000 times in ten seconds,
and a contended acquisition still cost 150-280 µs on average although
almost no call holds it that long. Two changes:

- **Spin before sleeping.** A thread that found the lock held spun for
  well under a microsecond and went to sleep; being woken again by the
  bare-metal scheduler costs about 200 µs. It now spins up to 40 µs
  first. (150 µs was no better: spinning threads take CPUs the holder
  needs.)
- **No lock for calls that touch nothing of the process.** A quarter of
  the calls were clocks and random numbers: `timeGetTime`,
  `GetSystemTime`, `SystemTimeToFileTime`, `ProcessPrng`. The kernel now
  answers those right where program code stopped, before taking the lock,
  reading and writing only the calling thread's own stack (which no other
  thread can free while this one is in a call), through pages already
  mapped and writable. Anything else, a buffer on the heap or a date out
  of range, goes the usual way, with nothing done yet.

The busy phase's average contended wait went from 80-600 µs to 48-163 µs
with more acquisitions per second. What remains is the scheduler's own
wake-up of a sleeping waiter, still about 190 µs.

## What it teaches

- Making a lock fair bounds the wait in line, not the hold. The next
  thing to measure is what each holder does while holding it.
- "Give the lock up around the slow part" is three rules, not one: no
  borrowed state across it, no other lock held while taking it back, and
  everything decided before it looked at again after it.
- A `Send` bound on the closure that runs without the lock turns the first
  rule into a compile error.
- Measuring tools hold locks too, and run on threads someone else is
  waiting for: the profiler made Firefox look slow twice in this story.
