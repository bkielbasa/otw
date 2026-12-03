---
title: "Whose last error is it? Per-thread state in a process-wide struct, across a wait"
date: 2026-12-03
issue: [103, 89, 90]
tags: [kernel, concurrency, locking, kernel32, debugging]
description: "OTW keeps a call's last error and thread id in the process's state, guarded by one lock per process. A wait gives the lock up in the middle of the call, so the waiting thread came back with whatever another thread's call had left there. The lock now saves that state when a thread lets go of it and puts it back when the thread has it again."
---

On Windows, `GetLastError` is per thread: the value lives in the thread's
TEB (`LastErrorValue`, at `+0x68` in a 64-bit TEB and `+0x34` in a 32-bit
one), so one thread's failing `CreateFileW` can never show up in another
thread's `GetLastError`. OTW's Win32 layer is built differently, and this
post is about a gap that design left open.

## How OTW runs a program's calls

Every Win32 call a program makes is carried out by OTW's subsystem, which
is single-threaded by construction: each process has one **subsystem
lock** (`kernel::lock::BigLock`), and a thread takes it on entering the
system and gives it up on returning to program code. Program code runs in
parallel on all CPUs; the subsystem's state for the process
(`SharedState`) is only touched with the lock held.

Some of that state really belongs to the *call*, and so to the thread
making it:

| field | what it is |
|---|---|
| `current_thread` | which thread is in the call (its token is what access checks use) |
| `last_error` | the call's last error; for a 64-bit program it is loaded from the TEB when the call starts and written back to the TEB when it ends |
| `nt.in_service` | whether the call is a system service (an `NtXxx` stub's `syscall`), so a sandbox doesn't intercept it twice |

That is fine as long as a call keeps the lock from start to end. But a
lot of calls don't. `WaitForSingleObject`, `Sleep`, `GetMessage`, a
blocking `recv`, a console read, a callback into the program's window
procedure, and (since #89/#90) a file read or name lookup done without
the lock: they all give it up in the middle of the call, so the program's
other threads can get on with their own calls.

## The bug

```mermaid
sequenceDiagram
    participant A as Thread 7
    participant S as SharedState (one per process)
    participant B as Thread 9
    A->>S: CreateFileW fails: last_error = 32
    Note over A: ... then, in a later call,<br/>WaitForSingleObject gives the lock up
    B->>S: current_thread = 9
    B->>S: ReadFile succeeds: last_error = 0
    Note over B: B returns to program code,<br/>gives the lock up
    A->>S: wait over, lock taken again
    S-->>A: current_thread = 9, last_error = 0
    A->>A: call ends: TEB.LastErrorValue = 0 (thread 9's)
```

When the wait ended, thread 7 went on with thread 9's values. For a
64-bit program the damage is concrete: at the end of the call OTW writes
`last_error` into the *calling* thread's TEB, so thread 7's own
`LastErrorValue` was overwritten with thread 9's. An access check made
after the wait would have used thread 9's token.

#89 had already met this for its own case (file work done without the
lock) and fixed it locally: `slow::blocking` saved the three fields
before letting go and put them back after. The other fifteen places that
call `lock::unlocked`, plus `GuestMemory::pump`, plus program code run as
a callback in the middle of a call, did not.

## Where to put the fix

The obvious fix is a wrapper: replace `lock::unlocked(f)` with something
like `slow::unlocked(ctx, f)` that saves and restores around `f`. Going
through the call sites showed why that is not enough:

- several waits have no `ctx` at hand (`remote::ask`, the audio drain
  loop) and would need it passed down;
- `memory.pump(true)` gives the lock up inside the bare-metal kernel's
  `GuestMemory` implementation, from nine call sites in `user.rs` and
  `sync.rs`;
- a callback (a window procedure run during `SendMessage` or
  `DispatchMessage`) runs program code without the lock, from 68
  `call_guest` sites.

Every one of these ends up in the same two functions of the lock:
`release_all` (give up every hold this thread has, return the depth) and
`reacquire(depth)`. So that's where the state is kept now:

```mermaid
stateDiagram-v2
    [*] --> Held: Hold::new
    Held --> Released: release_all<br/>save(state) pushed on this thread's stack
    Released --> Held: reacquire<br/>pop, restore(state)
    Held --> [*]: Hold dropped
```

`BigLock::set_call_state(save, restore, argument)` names two functions;
the bare-metal kernel wires them to the process's `SharedState` through
`win32::slow::keep_call_state`, next to the "state is in use" check the
lock already had. The saved values sit on a per-host-thread stack keyed
by the lock, so nesting works: a program started inside another's call
runs on its parent's host thread with a lock of its own. If the state is
borrowed when the thread lets go (which already logs a warning), nothing
is saved and nothing is put back.

The hook also behaves correctly for callbacks. The callback's own calls
set the state while they hold the lock, and the last of them is what gets
saved when the callback's code runs again. So when the callback returns,
the outer call sees the callback's last error, as on Windows, and not
some other thread's.

A side effect: 32-bit programs, whose `GetLastError` reads `last_error`
from `SharedState` rather than the TEB, now get a per-thread last error
on bare metal too. Each thread puts its own value back whenever it takes
the lock again after running program code.

## The tests

- `kernel::lock`: thread A holds the lock with state `[7, 32, 0]`,
  calls `unlocked`, `released` or `release_all`/`reacquire`; inside, a
  real second thread takes the lock and writes `[9, 0, 1]`; A gets
  `[7, 32, 0]` back. Also: what A changes while holding the lock is what
  it gets back, nested locks each get their own, and a state that was in
  use when it was given up is left alone.
- `win32::slow`: a real `Sleep` call through the Win32 dispatcher with a
  second thread that takes the process lock during the sleep and sets
  `last_error = 0`; after the sleep the sleeping thread still has 32. The
  test checks that the other thread really ran during the sleep (the lock
  is held at every other moment) and tries again if it didn't.

## What it teaches

A per-process lock protecting per-thread data is a lock that protects
the data from *concurrent* access, not from *interleaved* access. When a
lock can be dropped in the middle of an operation, any state that belongs
to that operation needs to be saved when the lock is dropped and restored
when it is taken again, and the place to do that is the one choke point
every drop goes through, not each of the places that drop it.
