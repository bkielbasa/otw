---
title: "Double-free? An int3 in mozjemalloc, and a blocking UnregisterWaitEx that stopped blocking the second time it was called"
date: 2026-12-04
issue: [124]
tags: [firefox, kernel32, concurrency, scheduling, debugging]
description: "Firefox under OTW died once in a while at an int3 right after NSS loaded. The address decoded to mozjemalloc's double-free assertion; the cause was a scheduler that replays a call whose thread came off the CPU, and an UnregisterWaitEx whose replay returned before the callback had finished."
---

OTW is an operating system that runs unmodified Windows programs on its own
kernel by reimplementing the Win32 API. In its test runner, a 64-bit
program's threads take turns on one emulated CPU, and a thread that has to
wait inside an API call can *come off the CPU*: its call is abandoned and
made again, from the start, when the thread next runs. That design is what
this post is about, because it quietly changes the meaning of every API call
that does something *before* it waits.

## The symptom

One of OTW's slow tests starts Firefox headless and lets it run for two and
a half minutes. Once, in a full test run, it ended after 46 seconds:

```
[module] softokn3.dll at 0x6b490000
[module] softokn3.dll DllMain -> Some(1)
guest execution failed: guest execution error: unhandled CPU interrupt 3 at 0x1003730a
```

Run alone afterwards, it passed six times out of six. An intermittent guest
breakpoint, right after NSS's soft token loaded.

## Where is 0x1003730a?

OTW lays out 64-bit DLLs linked above 4 GiB one after another from
0x10000000, in load order, and Firefox's first such DLL is `mozglue.dll`.
So the address is mozglue RVA 0x3730a. (The interrupt hook reports the
instruction *after* the `int3`, which is a trap.) Disassembled:

```
180037302:  mov  [rip+0x887ef], rax     ; gMozCrashReason = "..."
180037309:  int3                         ; MOZ_REALLY_CRASH
18003730a:  mov  ecx, 0x31e              ; __LINE__ 798
```

and the string loaded into `rax` just before it, read out of `.rdata`:

```
MOZ_RELEASE_ASSERT((run->mRegionsMask[elm] & (1U << bit)) == 0) (Double-free?)
```

The function, by the PE's `.pdata`, is `realloc`: mozjemalloc's
`arena_run_reg_dalloc` inlined into it. A small region was being freed (the
old block of a `realloc` that moved) and its bit in the run's free mask was
already set: something freed it before.

Inside the allocator everything takes the arena's lock, a one-byte lock
(`lock cmpxchg byte [arena+0x18], 1`, with `WaitOnAddress` behind it), and
OTW runs one thread of the process at a time, switching only at API calls,
so the allocator itself was not racing. The double free had to be in
Firefox's own logic: some object freed twice, or freed while still in use.

## Trying to reproduce it

Brute force came first: Firefox headless, two or three copies at a time on
the build host, 75 to 150 seconds each, with stack traces on faults. 63 runs,
including runs with OTW's 15 ms time slice cut to zero to force more thread
switches: no failure. The crash is real but rare.

So the question changed from "when does it crash" to "where could OTW make a
correct program free something twice". A suspect class stood out: calls made
again after their thread came off the CPU.

```mermaid
sequenceDiagram
    participant W as worker thread
    participant S as OTW subsystem
    participant O as other threads
    W->>S: SomeCall(args)
    S->>S: side effects (A)
    S->>S: wait: not ready yet
    S-->>W: thread comes off the CPU (call abandoned)
    S->>O: run the threads that can go on
    O-->>S: ...
    W->>S: SomeCall(args) again, from the start
    S->>S: side effects (A) again?
```

A call is only safe to replay if everything it did before the wait is
harmless to do twice, or if it remembers that it already did it. To see
which calls are replayed in practice, a temporary trace printed the name of
every call abandoned mid-way. One 90-second Firefox run:

| call | times abandoned mid-call |
|---|---|
| WaitOnAddress | 4580 |
| GetQueuedCompletionStatus | 2363 |
| WaitForMultipleObjects / WaitForSingleObject | 1044 |
| select (ws2_32 #18) | 215 |
| EnterCriticalSection | 8 |
| **UnregisterWaitEx** | **7** |

All but one wait first and do nothing before it. `UnregisterWaitEx` is the
exception.

## UnregisterWaitEx, made again

`RegisterWaitForSingleObject` in OTW gives each wait a thread of its own
that waits for the object (and a stop event) and calls the program's
callback. `UnregisterWaitEx(wait, INVALID_HANDLE_VALUE)` is the *blocking*
form: Windows returns only once any callback under way has returned, so the
caller may free whatever the callback uses. OTW's version:

```rust
if !ctx.shared.borrow_mut().waits.remove(&wait) {
    return false;                  // not a wait (any more)
}
call(ctx, memory, "SetEvent", &[stop]);
if completion == u32::MAX {
    call(ctx, memory, "WaitForSingleObject", &[thread, 5000]);
}
true
```

The trace, with the wait's state at each call:

```
unregister pid 0x1 thread 4104 wait 0x808cd0 completion 0xffffffff known true  callback 0x4050f0
off cpu in UnregisterWaitEx
unregister pid 0x1 thread 4104 wait 0x808cd0 completion 0xffffffff known false callback 0x4050f0
... six more waits, the same pattern
```

The first call removes the wait from the table, signals the stop event and
waits for the thread; the caller is a worker, so it comes off the CPU at
once. When it runs again, the call is made again: the wait is no longer in
the table, so it returns at once, without waiting for anything. The
blocking unregister never blocked.

```mermaid
sequenceDiagram
    participant P as Firefox worker (parent process)
    participant U as UnregisterWaitEx (OTW)
    participant T as wait thread
    P->>U: UnregisterWaitEx(w, INVALID_HANDLE_VALUE)
    U->>U: remove w, SetEvent(stop)
    U->>U: WaitForSingleObject(thread): not ended
    U-->>P: comes off the CPU
    Note over T: object and stop both signalled:<br/>index 0 wins, callback runs
    P->>U: same call, made again
    U-->>P: w unknown: return TRUE at once
    P->>P: free the callback's context
    T->>T: callback still using it
    Note over P,T: use after free, then a second free<br/>"Double-free?" in mozjemalloc
```

The seven unregisters all come from one callback in `firefox.exe`, in the
parent process, in a burst right after a `freebl3`/`softokn3` load, the
same place the crash happened. Seven waits sharing one callback in
`firefox.exe` fits the Chromium sandbox broker in Firefox's parent, which
registers a wait on each IPC channel's "ping" event of a sandboxed child and
unregisters them all, blocking, when it is done with that child, before
deleting the channels' contexts. Whenever a channel's callback was under way
(or its ping arrived together with the stop), the context was deleted under
it.

## The fix

The call has to remember that it already stopped the wait and is now only
waiting for its thread. OTW keeps a second set, `waits_stopping`: the first
call moves the wait there, signals the stop event, and waits; a call made
again finds the wait there and waits again, without signalling anything a
second time; the wait leaves the set when its thread has ended (or the
five-second limit passed).

```mermaid
stateDiagram-v2
    [*] --> registered: RegisterWaitForSingleObject
    registered --> stopping: blocking UnregisterWaitEx sets stop, waits for the thread
    stopping --> stopping: caller came off the CPU, call made again, waits again
    stopping --> [*]: thread ended (or 5 s)
    registered --> [*]: UnregisterWait or a completion event, no waiting
```

A thread off the CPU and a thread whose wait succeeded look alike from the
outside: both get `WAIT_OBJECT_0` back from the inner wait. What tells them
apart is the thread object: still running means the caller is coming off the
CPU and will be back.

The unit test drives `unregister` from a worker that always comes off the
CPU: the first call stops the thread and waits; the second, with the thread
still running, waits again and leaves the stop event alone; the third, after
the thread ended, returns, and a fourth finds no wait. On the old code the
second call returned at once and the test fails there.

## What it teaches

- **Decode the breakpoint before guessing.** A bare `int3` address became a
  file, a function, a source line (798) and an assertion message in a few
  minutes with `objdump` and the PE's `.pdata` and `.rdata`: MOZ_CRASH
  stores its reason in a global right before the `int3`.
- **Replaying a call is a contract.** A scheduler that abandons a call and
  makes it again is cheap and simple, but every call that does anything
  before it waits must be written to be made twice. Counting which calls are
  actually abandoned mid-way, in a real run, turned a needle-in-a-haystack
  crash into a short list to read.
- **Not reproducing is not the end.** 63 runs never hit the crash. The
  evidence that stands instead: the assertion is a double free, the replayed
  `UnregisterWaitEx` demonstrably returned without waiting, in the crashing
  process, right where the crash happened, and the semantics it broke are
  exactly the ones that make a callback's context safe to free.

Two relatives of the bug are left for later: `SignalObjectAndWait` signals
again when it is made again (Firefox did not call it in these runs), and
`UnregisterWaitEx` with a completion event sets the event at once instead of
when the callback under way has returned.
