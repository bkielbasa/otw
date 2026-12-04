---
title: "Made again from the start: SignalObjectAndWait, UnregisterWaitEx's event and a condition variable that slept through its wake-up"
date: 2026-12-04
issue: [127, 128, 130]
tags: [kernel32, concurrency, scheduling]
description: "OTW abandons a call whose thread comes off the CPU in a wait and makes it again later. Every call that does something before it waits has to survive that: SignalObjectAndWait signalled twice, a condition variable gave its lock up twice and lost the wake-up that woke it, and UnregisterWaitEx set its event before the callback had returned."
---

OTW is an operating system that runs unmodified Windows programs on its own
kernel by reimplementing the Win32 API. In a 64-bit program, threads take
turns on the CPU, and a thread that has to wait inside an API call *comes
off the CPU*: the call is abandoned, the other threads run, and when the
thread's wait is over the call is made again from the start.

[The previous post](2026-12-04-unregister-wait-made-again.md) found one call
that did not survive this: a blocking `UnregisterWaitEx` that, made again,
returned without waiting, and let Firefox free a callback's context under
the callback. It ended with two relatives of that bug left for later. This
post is about those two, and a third one found while looking for more.

## The rule

A call that is made again must not do a second time what it did before
its wait, and must not lose what happened while it was off the CPU:

```mermaid
sequenceDiagram
    participant T as thread
    participant C as the call (OTW)
    participant O as other threads
    T->>C: Call(args)
    C->>C: step A (signal, give a lock up)
    C->>C: wait: not yet
    C-->>T: off the CPU (call abandoned)
    O->>O: run; the wait's condition comes true
    T->>C: Call(args), made again
    Note over C: must skip step A,<br/>and must see what ended the wait
```

The trace in the previous post counted which calls are abandoned mid-way in
a Firefox run. Most only wait (`WaitForSingleObject`, `WaitOnAddress`,
`select`), and `EnterCriticalSection` counts itself as a waiter before it
waits but uncounts itself again on the way out, so it is balanced. Reading
every other call that waits through OTW's wait code turned up three that
are not.

## 1. SignalObjectAndWait signals twice (#127)

`SignalObjectAndWait(signal, wait, ms)` (and its native form,
`NtSignalAndWaitForSingleObject`) sets an event, releases a mutex or a
semaphore, and then waits for another object. OTW's version tried
`SetEvent`, then `ReleaseMutex`, then `ReleaseSemaphore`, and waited, every
time it was called. Made again, it signalled again: an auto-reset event
another thread had already taken was set a second time.

The unit test written for this found a second bug under the first. It
used a semaphore, and the semaphore's count stayed at 0 after the *first*
call: OTW's `SetEvent` answers TRUE for any handle that is not an event
(it was written to be lenient with handles it does not know), so the chain
stopped at its first link and a mutex or semaphore was never released at
all. The signal is now chosen by the object's kind:

| `signal` is | before | now |
|---|---|---|
| an event | set, and set again when made again | set once |
| a semaphore | left alone (`SetEvent` said TRUE) | released once |
| a mutex | left alone, still owned | released once; not owned: `WAIT_FAILED`, `ERROR_NOT_OWNER` |

Chromium's sandbox IPC client is the classic caller:
`SignalObjectAndWait(ping, pong, ...)`, where the broker's thread waits on
`ping`, takes it (auto-reset), answers and sets `pong`. A second ping is a
second request the broker reads from a buffer the client is not filling.
Firefox did not call it in the traced runs, so this one was found by
reading, not by a crash.

The fix is the one #124 used, made general. `sync::made_again(thread,
call, args)` and `sync::came_off_in(thread, call, args, step)` keep, per
thread, the call it came off the CPU in, its arguments and the step it was
at. After the wait, a thread that is listed as waiting off the CPU (the
subsystem's own record, `waits_for_thread`) is remembered; the call made
again with the same arguments skips the signal and only waits. Anything
else (the wait succeeded, or another call) forgets it.

## 2. A condition variable that gave its lock up twice and slept through its wake-up (#130)

`SleepConditionVariableSRW(cv, lock, ms, flags)` is three steps: give the
lock up, sleep until woken, take the lock back. OTW's version:

```rust
srw_release(lock);
let woken = sleep_on(cv, timeout);   // the thread comes off the CPU here...
srw_acquire(lock);                   // ...and this still runs
```

Coming off the CPU does not stop the Rust code: the wait returns
"suspended", and the call carries on to its end before the thread's
registers are rewound. So the thread *took the lock back* on its way off
the CPU and held it while it slept. Then, made again:

```mermaid
sequenceDiagram
    participant A as thread A (sleeper)
    participant L as SRW lock
    participant B as thread B (waker)
    A->>L: release
    A->>A: sleep: off the CPU
    A->>L: acquire (on the way off the CPU!)
    Note over A,L: A holds the lock while it sleeps
    B->>L: acquire: waits for A
    Note over A,B: B can't wake A without the lock: deadlock<br/>(or, if B got in first:)
    B->>L: acquire, WakeAllConditionVariable
    A->>L: made again: release (B's lock!)
    A->>A: sleep, counting wake-ups from now
    Note over A: the wake-all that put A back is not counted: A sleeps on
```

Three bugs in one call:

- **The lock held off the CPU.** A waker that takes the lock before it
  signals (the usual way) waits for the sleeper, which waits for the
  waker.
- **Released twice.** If the re-acquire had to wait (another thread had
  the lock) the thread came off the CPU without it, and the call made
  again released a lock it did not hold. For an exclusive SRW lock that
  clears the owner's bit: two threads inside the lock at once.
- **The wake-up lost.** A condition variable wait counts wake-alls: it
  ends when the count differs from the one it started with. The call made
  again started counting afresh, after the wake-all that had put the
  thread back on the CPU. It slept again, until the next wake-up, if one
  ever came.

The last one is not specific to condition variables: every wait on a
wake-up key (`WaitOnAddress`, keyed events, a `SendMessage` waiting for its
answer) took a fresh count when made again. OTW already kept a wait's
*deadline* across the call made again; now it keeps the wake-up count it
started from too.

The fix gives `SleepConditionVariable{SRW,CS}` and
`RtlSleepConditionVariableSRW` one shared body, `sync::sleep_condition`,
with explicit steps:

```mermaid
stateDiagram-v2
    [*] --> sleeping: give the lock up
    sleeping --> sleeping: off the CPU, made again (lock not given up again)
    sleeping --> reacquiring: woken / timed out
    reacquiring --> reacquiring: lock busy: off the CPU, made again<br/>(remembers woken or timed out)
    reacquiring --> [*]: lock taken: return
```

A thread that comes off the CPU while sleeping returns at once, without
taking the lock back; made again, it neither gives the lock up again nor
sleeps again once it has been woken.

## 3. UnregisterWaitEx's completion event, set too early (#128)

`UnregisterWaitEx(wait, event)` is the non-blocking way to stop a
`RegisterWaitForSingleObject` wait: it returns at once and sets `event`
once every callback under way for the wait has returned. A program frees
the callback's context when the event is set. OTW set it at once, before
the callback under way (if any) had returned: the same use-after-free #124
fixed for the blocking form.

OTW runs each registered wait on a thread of its own, executing a small
x64 stub over a block of data. The event now goes to that thread: the
unregister puts the event's handle into the block and sets the stop event;
the stub, on its way out, swaps the field with "exited" and sets whatever
event it found:

```text
done:  mov  ecx, EXITED
       xchg [rbx + 0x38], ecx     ; take the completion event, leave EXITED
       test ecx, ecx
       jz   out
       call [rbx + 0x40]          ; SetEvent(event)
out:   ...
```

The unregister hands the event over with a compare-exchange from 0. If it
finds EXITED instead (a `WT_EXECUTEONLYONCE` wait whose thread already
left), it sets the event itself. Exactly one side sets it, whichever order
they run in.

Two more things changed with it. The blocking form waited at most five
seconds for the wait's thread; Windows waits until the callback returns,
however long, and so does OTW now. That was only safe after a second fix:
the stub waited on `{object, stop}` with `WaitForMultipleObjects`, which
reports the lowest signalled index. A manual-reset event that stays set
kept the thread calling the callback forever, never seeing the stop. The
stop event now comes first. And a blocking unregister made from the wait's
own callback no longer waits for its own thread.

## Tests

Each of these is pinned by unit tests that drive the OTW code from a
"worker" that comes off the CPU at every wait, with no VM and no program:

- `signal_object_and_wait_made_again_only_waits`: a semaphore released once
  across three calls; `..._sets_an_auto_reset_event_once`: a "ping" taken
  by the broker is not set again; `..._releases_a_mutex`.
- `sleep_condition_variable_srw_made_again_gives_the_lock_up_once` and the
  CS form: the lock is free while the thread sleeps off the CPU, the call
  made again does not release another thread's lock, and it returns once
  the lock is free.
- `the_wake_up_that_put_a_thread_back_ends_the_wait_made_again`.
- `unregister_wait_ex_with_an_event_leaves_it_to_the_thread`, `..._after_the_thread_left_sets_the_event_itself`,
  `a_blocking_unregister_waits_as_long_as_the_callback_runs`, and the stub's
  byte-level test.

All of them fail on the old code.

## What it teaches

- **"Made again" is a contract for every call that waits.** A call that
  does work before its wait has to be written as a small state machine
  (what it already did, where it waits now) or it is wrong under this
  scheduler, whatever it does on a single thread.
- **Off the CPU is not a return.** The thread's registers are rewound only
  after the Rust call ends; code after the wait still runs, and anything
  it does (here: taking a lock) happens on behalf of a thread that is not
  running.
- **Keep what ended the wait.** A wait made again must start from the
  state of the first one (its deadline, its wake-up count), or the event
  that put the thread back is lost.
- **Hand-offs need one owner.** "Who sets the completion event" had two
  candidates; a single exchange on a shared field decides it.
