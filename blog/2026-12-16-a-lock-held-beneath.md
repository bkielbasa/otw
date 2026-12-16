---
title: "A lock held beneath: how running threads nested on one stack deadlocked ILSpy under load"
date: 2026-12-16
issue: [475]
tags: [concurrency, scheduling, locking, seh, dotnet, emulation, debugging]
description: "A scheduler that runs other threads inside a blocked thread's call, on the same host stack, has the interrupt handler's problem: what runs on top cannot wait for a lock held by what it interrupted. ILSpy hung under load when thread-pool threads, in exception handlers or in yield loops, waited for a CoreCLR lock held by the thread beneath them."
---

There is an old rule for interrupt handlers: never take a spinlock in a
handler that the code it interrupted might hold, unless that code disabled
interrupts first. The handler runs *on top of* the interrupted code. The
interrupted code cannot go on until the handler returns, and the handler
cannot return until the lock is free. Nothing ever breaks the tie.

The same rule applies to any scheduler that runs one thread *inside*
another thread's call, on the same stack. Green-thread runtimes, coroutine
libraries that resume a waiter from inside a blocking call, emulators that
run guest threads on one host thread: all of them can build this deadlock.
Here is how it appeared in OTW, and why load made it show up.

## The symptom

OTW's ILSpy test starts ILSpy, waits, clicks, and checks screenshots. In
full test runs (many test binaries at once on a busy build host) it
sometimes failed early: the window had its menu and toolbar, but the
docking area where the assembly tree should be stayed empty in every
screenshot. Run alone, it passed.

On a 20-thread host, 6 ILSpy instances in parallel plus 14 busy loops hung
2 of 6 instances per round. With moderate load: none.

## A probe inside the program

To see whether the UI thread was slow or stuck, I loaded a .NET startup
hook (`DOTNET_STARTUP_HOOKS`) into ILSpy. A background thread posted a
`Send`-priority operation to WPF's dispatcher every 10 seconds and logged
when it ran:

```
07:55:43.526 [4] tick 5: posting; pool threads 2 pending 0 completed 2
07:55:44.224 [1] tick 5: ran on UI after 698.423 ms
07:55:53.538 [4] tick 6: posting; pool threads 2 pending 0 completed 3
07:56:21.772 [4] tick 7: posting; pool threads 4 pending 5 completed 3
07:56:31.786 [4] tick 8: posting; pool threads 9 pending 0 completed 3
07:56:41.802 [4] tick 9: posting; pool threads 9 pending 0 completed 3
...
07:59:31.965 [4] tick 26: posting; pool threads 8 pending 0 completed 3
```

After tick 5, about a minute after start, the UI thread never ran a posted
operation again. The thread pool grew to 8-9 threads and completed nothing
more: 3 work items in total. In good runs the count reached 31.
So this was a real hang, not a slow machine.

## How OTW runs threads

OTW's headless runner executes a Windows program in Unicorn on one host
thread. A guest thread that waits comes off the CPU when it can: its run
stops, and the scheduler starts another one. But some threads cannot come
off. One is the first thread, which sits at the bottom of the host stack.
Another is a thread inside a *callback*: OTW called guest code from Rust,
for example a window procedure or an exception handler during SEH
dispatch. That Rust frame is still on the host stack, waiting for the
guest code to return.

When such a thread waits, or uses up its 15 ms time slice (preemption),
OTW runs the other ready threads *nested*: from inside the API call the
thread is making, on top of it on the host stack. The thread underneath
goes on only after everything nested above it returns.

That is fine as long as the nested threads never need something the thread
beneath them holds.

## The stall dump

OTW can print, for a stalled process, each thread's last API calls and the
nesting order on the host stack (`OTW_LAST_CALLS`, `OTW_STALL_DUMP`). In a
hung ILSpy the order was:

```
[stall] cpu at KERNEL32.dll!ConnectNamedPipe: running [4100, 4148, 4140, 4132,
        4152, 4156, 4160, 4164, 4168, 4124] ...
[calls] thread 4100 (faulted):
[calls]   #458116 KERNEL32.dll!HeapAlloc([500001, 0, 70]) from 0x401794ce under way
[calls] thread 4160:
[calls]   #459378 KERNEL32.dll!EnterCriticalSection([92c328]) from 0x40178daa under way
[calls] thread 4156:
[calls]   #459156 KERNEL32.dll!EnterCriticalSection([92c328]) from 0x40178daa under way
[calls] thread 4152:
[calls]   #458935 KERNEL32.dll!EnterCriticalSection([92c328]) from 0x40178daa under way
...
```

The UI thread was at the bottom. Its slice had ended during a `HeapAlloc`
(in other dumps a `VirtualAlloc` or `MultiByteToWideChar`), so it was
running the pool threads nested inside that call. Every pool thread was
loading an assembly from ILSpy's folder. Some of those files are native
DLLs, so the load raised a `BadImageFormatException` (a C++ throw, which
is `RaiseException`, caught by CoreCLR). Inside the handler that OTW's
dispatch had called, each thread waited for a CoreCLR lock. Inside a
callback a thread cannot come off the CPU, so it ran the next thread
nested on top of itself, and that thread did the same.

A one-time diagnostic named the problem directly:

```
[thread] 4156 ".NET TP Worker" waits for section 0x83e518 for good: its owner,
thread 4168, is under it on the host stack [4100, 4168, 4164, 4160] and goes
on only once it returns, and it cannot come off the CPU
```

```mermaid
sequenceDiagram
    participant UI as UI thread (bottom)
    participant S as OTW scheduler
    participant A as pool thread A
    participant B as pool thread B
    UI->>UI: takes CoreCLR lock L
    UI->>S: HeapAlloc (slice up)
    S->>A: run nested inside HeapAlloc
    A->>A: RaiseException (BadImageFormatException)
    A->>A: handler, called from OTW (cannot come off the CPU)
    A->>S: EnterCriticalSection(L): busy, wait
    S->>B: run nested inside A's wait
    B->>B: same exception, same handler
    B->>S: EnterCriticalSection(L): wait
    Note over UI,B: L is released only when UI goes on,<br/>and UI goes on only when A and B return
```

The deadlock showed up in four forms:

1. The UI thread was preempted while holding a critical section, and the
   nested threads waited for that section.
2. The UI thread was preempted inside the GC's allocator, holding its
   allocation spin lock (a plain interlocked word, not a critical
   section). The nested threads spun for it with `SwitchToThread` and
   `Sleep(0)`. No exception was involved here at all. OTW implemented a
   yield as "run the other ready threads, nested, right here", so every
   spinner ran the next spinner on top of itself, and the stack never
   unwound back to the UI thread:

   ```
   running [4100, 4164, 4152, 4144, 4128, 4148, 4136, 4160] levels []
   thread 4100:  HeapAlloc([500001, 0, 160f0]) under way      (preempted)
   thread 4164:  SwitchToThread([]) from 0x4035fe4b under way
   thread 4152:  SwitchToThread([]) from 0x4035fe4b under way
   ...
   thread 4160:  SleepEx([1, 0]) off the CPU (made again), SwitchToThread ...
   ```

   The time slice ran out for whichever spinner was on top. That spinner
   came off the CPU, the one below it carried on spinning with a fresh
   slice, and yielded again.
3. A pool thread run from the UI thread's ordinary wait took a section in
   its own handler and then waited there for another one. The threads it
   ran in the meantime waited, in their handlers, for the section it held.
4. On a slower host (an Apple Silicon Mac, emulating x86-64 with Unicorn),
   a pool thread run from the UI thread's wait raised a CLR exception. In
   the handler it waited for a background GC to finish. The GC thread
   finished and set the event, but in the meantime another pool thread had
   run on top of it, raised its own exception, and spun in its handler for
   the GC's allocation lock:

   ```
   running [4100, 4148, 4140] levels [48c7e8f0] callback_depth 1
   thread 4148:  RaiseException([e0434352, ...]) under way
                 WaitForSingleObject([278, ffffffff]) under way
   thread 4152:  SetEvent([278])            (the background GC, done)
   thread 4140:  SwitchToThread / SleepEx(1) from 0x4035fe4b, forever
   ```

   4148's wait had ended, but 4148 could not return while 4140 sat on top
   of it.

Load matters because slices are measured in wall-clock time. On a busy
host each 15 ms slice does less guest work, so it is more likely to end
in the middle of a locked region.

## Bisecting it showed nothing new

The failure had started showing up after a batch of threading changes, so
I bisected. Under the same load, every candidate hung some of the time:
the old master 1 of 12, the commits in between 1 to 4 of 6. It was an old
race that the recent commits had only made more or less likely. Bisecting
an intermittent bug needs counts, not single runs; with these rates, one
passing run per commit would have pointed at the wrong commit.

## The fix

A first attempt, which did not let a thread holding a known critical
section be preempted, fixed form 1 only. Forms 2 and 3 still hung: a
preempted thread can hold locks that the scheduler cannot see, and a
nested thread can hold one too.

The fix that works deals with the point where a nested thread loses the
ability to come off the CPU: the exception dispatch. When a thread raises
an exception (`RaiseException`, `RtlRaiseException` or a CPU fault) while
a thread beneath it might hold a lock it will need, it does not dispatch.
It comes off the CPU first and raises the exception again when it next
runs, at the bottom of a fresh run. "Might hold" means any of these:

- a thread beneath it was preempted (stopped at an arbitrary point, so it
  may hold anything);
- a thread beneath it owns a critical section. OTW records the address of
  every section the program creates or waits for, and reads the owner
  field there;
- a thread other than the first one is beneath it. A thread that can come
  off the CPU never runs others on top of itself, so such a thread is
  inside a callback, for example in the middle of handling its own
  exception (form 4).

A thread run directly from the first thread's ordinary wait still
dispatches at once.

Form 2 needed a separate change, to the yield itself. A thread that calls
`Sleep(0)` or `SwitchToThread` while the first thread is preempted now
comes off the CPU, if it can, instead of running the others on top of
itself. The call is made again when the thread next runs, and then it
returns at once. The spinners leave the host stack one by one, the
preemption ends, and the UI thread goes on and releases its lock. That
preserves the existing behaviour wherever it was not a problem.

Putting an exception off for a held section, or for a thread beneath
that is inside a callback, needs a limit. A thread may
legitimately hold a section while it waits for the very thread that is
raising, and that thread then only ever runs on top of it. Without a limit
it would be put off forever: a livelock instead of a deadlock. After one
second the exception is dispatched anyway. A preempted thread needs no
limit, because it goes on by itself once the preemption ends.

Under the same load as before (6 parallel instances, 14 busy loops,
load average about 21), 18 of 18 instances kept their UI thread running.
Before the fix, 2 to 5 of every 6 hung. Form 4 needed the third rule; the
first version of the fix, which did not have it, still hung on the Mac in
2 of 3 runs.

## What it teaches

- If your scheduler runs a thread on top of another one's stack, you have
  interrupt-handler semantics, whether you meant to or not. Any point
  where the thread on top cannot yield (a callback frame of yours on the
  stack, a non-reentrant section) must not be entered while the thread
  beneath might hold a lock. The thread beneath does not need to be doing
  anything wrong. Being preempted at an arbitrary point is enough.
- You cannot see every lock. A runtime's spin locks are plain memory
  words. Asking "does the thread beneath hold a lock?" only works for
  locks you track. Asking "was the thread beneath stopped somewhere
  arbitrary?" covers the rest.
- A yield has to give the CPU away. If yielding means "run the others on
  top of me", a spin loop never unwinds, and the thread it is waiting for
  stays buried underneath it.
- Move the blocking point, not the lock. Raising the exception again at
  the next run, at the bottom of the stack, made the nested case behave
  like the ordinary one.
- An in-process probe is cheap. A startup hook that only logs "the UI
  thread ran a posted operation" told a hang apart from a slow run in
  minutes, without touching the program.
