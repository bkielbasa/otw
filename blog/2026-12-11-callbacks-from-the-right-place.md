---
title: "Callbacks from the right place: thread-pool timers that fire, a wait thread with no machine code, and APCs on the way out of a wait"
date: 2026-12-11
issue: [312, 313, 314]
tags: [kernel32, concurrency, emulation, testing]
description: "Three follow-ups to OTW's callbacks that come later. Thread-pool timers and waits never fired and submitted work ran nested on the submitter; RegisterWaitForSingleObject's thread ran x64 or i386 code OTW wrote into the process, which an ARM64 program cannot run; and APCs ran as nested calls inside the alertable wait. One built-in thread now serves timers and waits on all three architectures, and an alertable wait returns by way of its routines, as Windows delivers them on the way out of the kernel."
---

The [previous post](2026-12-10-callbacks-that-come-later.md) gave OTW
`QueueUserAPC`, `QueueUserWorkItem` and the timer queues. Building them
turned up three places where a callback still came from the wrong place:

| Issue | What the program did | What OTW did |
|---|---|---|
| #312 | `CreateThreadpoolTimer` + `SetThreadpoolTimer`, `CreateThreadpoolWait` + `SetThreadpoolWait` | accepted them; the callback never ran |
| #312 | `SubmitThreadpoolWork`, `TrySubmitThreadpoolCallback` | called the callback at once, nested, on the submitting thread |
| #313 | `RegisterWaitForSingleObject` in an ARM64 program | started a thread on x64 machine code OTW had written into the process |
| #314 | `QueueUserAPC`, then `SleepEx(INFINITE, TRUE)` | called the routine from inside `SleepEx`, a nested call into the program |

They have one thing in common: in each, *where* the callback runs is
something a program can tell.

## A callback that runs on the caller's thread is a deadlock waiting to happen

`SubmitThreadpoolWork(work)` promises that the work's callback runs on a
worker thread, soon. A common pattern relies on "on a worker":

```c
SubmitThreadpoolWork(work);          // callback waits for `ready`
SetEvent(ready);                     // ...which the submitter sets after
WaitForThreadpoolWorkCallbacks(work, FALSE);
```

Called nested inside `SubmitThreadpoolWork`, the callback waits for an event
that only the code *after* the call sets: it waits for good. Windows' thread
pool never does this, so programs never guard against it.

The thread-pool timer and wait functions were worse in the other direction:
they handed back an object and did nothing with it. A program waiting for
its timer's first tick waited forever.

## One built-in thread for every kind of "wait, then call back"

#309 had made a timer-queue timer a thread whose entry is an OTW function,
`OTW_TimerQueueTimer(block)`. It waits in OTW (`WaitForMultipleObjects` on
the timer's stop and change events, timing out at the due time), and when
the timer is due, sets the thread's registers so that it *goes on* in the
callback, with the entry as its return address (`own_code`, #245). Nothing
of OTW's is on the stack under the callback.

A thread-pool timer, a thread-pool wait and `RegisterWaitForSingleObject`
are the same machine with different arguments, so the block that drives the
thread now says which of four kinds it is:

| Kind | Waits on | Fires when | Calls | After the call |
|---|---|---|---|---|
| timer-queue timer | stop, change | due time | `cb(parameter, TRUE)` | next period, or the thread ends (one-shot) |
| thread-pool timer | stop, change | due time | `cb(instance, context, timer)` | next period, or waits to be set again |
| thread-pool wait | stop, change, object | object signalled or timeout | `cb(instance, context, wait, WAIT_OBJECT_0 / WAIT_TIMEOUT)` | waits to be set again (one call per `SetThreadpoolWait`) |
| registered wait | stop, object | object signalled or timeout | `cb(context, timedOut)` | waits again for the whole timeout, or ends (`WT_EXECUTEONLYONCE`) |

```mermaid
stateDiagram-v2
    [*] --> Waiting: entry(block)
    Waiting --> Waiting: change event:<br/>new due time / new object
    Waiting --> Callback: due, object signalled<br/>or timed out
    Callback --> Waiting: callback returns<br/>into the entry
    Waiting --> Idle: thread-pool timer or wait<br/>with nothing set
    Idle --> Waiting: SetThreadpoolTimer /<br/>SetThreadpoolWait
    Waiting --> [*]: stop event (Close*, Unregister*,<br/>DeleteTimerQueueTimer), or one-shot done
```

The handles waited on are an array of *pointer-sized* `HANDLE`s, which #309
learned the hard way: a 64-bit program's array has 8-byte entries, a 32-bit
one's 4-byte entries. The block now keeps them in their own area, written at
the process's pointer size.

Each thread-pool object also gets an event that is set while none of its
callbacks is queued or under way. `WaitForThreadpoolWorkCallbacks`,
`...TimerCallbacks` and `...WaitCallbacks` wait for it; with
`fCancelPendingCallbacks`, work submitted and not yet started is dropped
first. `CloseThreadpool*` stops the thread but lets a callback under way
finish, and forgets the object only when it has.

Submitted work is a thread per submission at another built-in entry,
`OTW_ThreadpoolCallback(key)`, which goes on in
`PTP_WORK_CALLBACK(instance, context, work)` and ends when it returns.

## #313: the wait thread that had machine code for two of three CPUs

`RegisterWaitForSingleObject` predates all of this. Its thread was a little
assembly loop OTW wrote into a page of the process: wait for the object,
call the callback, go round again, set the completion event on the way out.
There were two copies of it, 82 bytes of x64 and 70 bytes of i386, chosen by
the process's pointer size:

```rust
let code: &[u8] = if memory.ptr_size() == 8 { &STUB } else { &STUB32 };
```

An ARM64 process also has 8-byte pointers, so its wait thread would have
started executing x64 bytes as AArch64 instructions. The built-in entry has
no such problem: the waiting happens in Rust, and going on in the callback is
`own_code::enter`, which already knows the three calling conventions (RCX
and RDX with a return address on the stack; stdcall arguments on the stack;
X0, X1 and the return address in LR). Both stubs, the page they lived in,
the two thunk addresses the block carried for them and the Unicorn tests
that single-stepped them are gone; `UnregisterWait(Ex)` keeps its semantics
(#124, #128) because the block keeps its layout.

## #314: APCs belong on the way *out* of the wait

An alertable wait that ends for APCs returns `WAIT_IO_COMPLETION` after the
routines ran. OTW made them from inside the wait, with a nested call:

```mermaid
sequenceDiagram
    participant P as program
    participant W as SleepEx (OTW, on the host stack)
    participant R as APC routine
    P->>W: SleepEx(INFINITE, TRUE)
    W->>R: call_guest(routine, data)  [nested]
    Note over R: waits for a lock held by a thread<br/>lower on the same host stack:<br/>cannot come off the CPU (#231, #245)
    R-->>W: return
    W-->>P: WAIT_IO_COMPLETION
```

On Windows the kernel delivers user APCs when the wait's system call
returns to user mode: `KiUserApcDispatcher` runs on the thread's own stack,
calls the routines, and then continues the thread where the system call
would have returned. Nothing of the kernel is underneath. OTW now does the
same:

```mermaid
sequenceDiagram
    participant P as program
    participant E as subsystem entry (OTW)
    participant R1 as routine 1
    participant R2 as routine 2
    P->>E: SleepEx(INFINITE, TRUE)
    E->>E: wait ends: Alerted (routines due)
    E->>E: on the way out: note the caller's registers,<br/>return address and stack
    E-->>R1: thread goes on in routine 1,<br/>return address OTW_ApcReturn
    R1->>E: returns into OTW_ApcReturn
    E-->>R2: goes on in routine 2
    R2->>E: returns into OTW_ApcReturn
    E-->>P: none left: caller's registers back,<br/>RAX = WAIT_IO_COMPLETION
```

Three details make this exact:

- **Where to hook it.** An alertable wait can be reached through other
  functions (`MsgWaitForMultipleObjectsEx` through USER32, a 64-bit call
  through the narrow path). The wait itself only marks the thread
  "alerted"; the delivery happens at the subsystem's single entry point,
  after the outermost call returns, where the call's result and the number
  of stack slots it removes are known.
- **What the caller gets back.** The registers at the call are saved and
  restored when the last routine returns: the return address and stack
  pointer past it (and, in a 32-bit process, past the wait's stdcall
  arguments: `ret 12` for `WaitForSingleObjectEx`), the result in RAX, EAX
  or X0, and every callee-saved register as it was, RBP and XMM6 included
  (entering a routine clears RBP, so that matters).
- **Waits inside routines.** A routine may itself wait alertably. Each
  delivery is pushed on a per-thread stack; the inner wait makes the calls
  that are due (a thread's APC queue is the thread's, so it makes the ones
  queued before the outer wait too), returns to the routine, and the outer
  delivery then finds nothing left and returns to its own caller.

Where the runner cannot say where the thread is (some unit-test memories),
the routines are still called from inside the wait, as before.

## Tests

Every behaviour is pinned by unit tests of OTW's code alone, with no
program and no VM. A test "thread" is a memory whose registers OTW can read
and whose requested resume is recorded, so each test checks exactly where
the thread was sent and with what:

- work goes on in `(instance, context, work)` on a thread of its own, with
  nothing called on the submitter; the submitter's
  `WaitForThreadpoolWorkCallbacks` comes off the CPU until the callback has
  returned; cancelling drops a submission whose thread had not started;
  closed work is forgotten only after its callback returns; a 32-bit simple
  callback finds `(instance, context)` on the stack;
- a thread-pool timer waits while unset, fires at an absolute FILETIME in
  the past, waits to be set again after a one-shot, fires each period, and
  stops (though due) once closed under a callback; a thread-pool wait calls
  back once with `WAIT_OBJECT_0` (taking the auto-reset event), not again
  until set, then with `WAIT_TIMEOUT` for a 1 ms relative timeout;
- a registered wait calls back `(context, FALSE)` each time its object is
  signalled, `(context, TRUE)` on a timeout, once with
  `WT_EXECUTEONLYONCE`, sets `UnregisterWaitEx`'s event on its way out, and
  on ARM64 goes on in the callback with X0, X1 and LR = `OTW_WaitThread`;
- an alertable `SleepEx` with two APCs queued makes no nested call, goes on
  in each routine below the caller's stack with `OTW_ApcReturn` as its
  return address, and returns to the caller with RBX, RBP and XMM6 as at
  the call; a 32-bit `WaitForSingleObjectEx` returns with 12 bytes of
  arguments removed; an ARM64 wait returns to its LR with X19 kept; a
  routine's own alertable wait makes the remaining calls and returns to the
  routine.

## What it teaches

- **"Where does the callback run?" is part of the contract.** On the
  submitting thread, nested, or never: each breaks a program that relied on
  the documented answer, and each fails differently (deadlock, hang, wrong
  ordering).
- **Code written into the guest is code for one architecture.** A stub
  chosen by pointer size silently covered x86 and x64 and not ARM64. Doing
  the work in the host and only *steering* the guest's registers is
  architecture-neutral by construction.
- **Deliver asynchronous calls where the OS does.** Windows runs user APCs
  on the way out of the kernel, on the thread's own stack. Doing it at the
  same place, the single exit of OTW's subsystem, gave the right stack, the
  right registers and the right result without special cases per wait
  function.
