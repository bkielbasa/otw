---
title: "A thread spinning inside a window procedure, on a scheduler that cannot take it off the CPU"
date: 2026-12-01
issue: [59, 84]
tags: [scheduling, emulation, dotnet, user32, unicorn]
description: "How a .NET thread spinning inside a window procedure livelocked a cooperative scheduler built on nested emulation, and the grace period that fixed it."
---

# A thread spinning inside a window procedure, on a scheduler that cannot take it off the CPU

OTW runs unmodified Windows programs. On bare metal a 64-bit program's
threads get real CPUs. For tests there is also a headless runner
(`otw-vm --run`), which runs the same Win32 code under the Unicorn CPU
emulator on one host thread. Its threads take turns cooperatively, and
this post is about a .NET 8 WinForms program (GHelper 0.239) that never
finished starting there, while the same program on bare metal got well
past that point.

## The symptom

With `OTW_TRACE_THREADS=1` the run ended in thousands of identical lines:

```
[thread] cannot suspend: running [1, 7], levels [1413544408]
```

In the runner's terms this means thread 7 is on the CPU *nested inside*
thread 1. It is also inside one *callback level*: the subsystem (OTW's
Rust code) called into guest code, and that guest code had not returned
yet. Thread 7 kept making API calls. At each one the runner's
time-slicing tried to take it off the CPU and refused.

## How the runner schedules threads

There is one emulated CPU and one host stack. When thread 1 waits (or
yields with `SwitchToThread`), the wait code does not block. It calls
`run_thread(7)`, which saves thread 1's registers, loads thread 7's, and
starts a nested `emu_start`. Thread 7 runs until it waits in turn. Its
wait then *stops* the nested emulation (`ThreadSignal::Suspend`), saves
its context, and returns to thread 1's wait, which looks again.

That unwinding only works when thread 7 stopped in its own code. A
callback is different. When `CreateWindowExW` sends `WM_NCCREATE`/`WM_CREATE`
to the window procedure, the Rust implementation of `CreateWindowExW`
calls `call_guest_full` → `emulate()`. That leaves a Rust frame on the
host stack under the guest code. Stopping the emulation would return
into the middle of `CreateWindowExW`, not to thread 1. So `suspend_thread`
refuses while `levels` (the stack pointers where callbacks began) is not
empty, and the thread keeps the CPU until the callback returns.

```mermaid
flowchart BT
    subgraph HOST["one host stack, growing up the page"]
        direction BT
        E1["emu_start: thread 1's guest code"]
        S1["Rust: thread 1's wait (SwitchToThread)"]
        R7["run_thread(7): nested emu_start"]
        C7["Rust: CreateWindowExW, for thread 7"]
        G7["call_guest_full → emulate():<br/>thread 7's window procedure<br/>(callback level 0x5440f9d8)"]
        E1 --> S1 --> R7 --> C7 --> G7
    end
    G7 -. "stop here and the host returns into<br/>CreateWindowExW, not to thread 1" .-> C7
```

## What thread 7 was doing

A deduplicated API trace (`OTW_TRACE_API=1 | uniq -c`) showed it:

```
api KERNEL32.dll!CreateThread ... start=501419e0 ... t=1
[thread] 7 created
api KERNEL32.dll!ResumeThread ... t=1
api KERNEL32.dll!SwitchToThread ... t=1                 <- thread 7 runs nested here
api KERNEL32.dll!OTW_ThreadStart ... t=7
...
api USER32.dll!RegisterClassW ... t=7
api USER32.dll!CreateWindowExW esp=0x5440f9d8 ... t=7   <- the callback level (0x5440f9d8 = 1413544408)
api KERNEL32.dll!QueryPerformanceCounter ... t=7
    650 api KERNEL32.dll!FlushInstructionCache esp=0x5440f7e8 args=[ffffffff, 50733060, 00000020] t=7
      1 [thread] cannot suspend: running [1, 7], levels [1413544408]
    651 api KERNEL32.dll!FlushInstructionCache ...
      1 [thread] cannot suspend: running [1, 7], levels [1413544408]
    ... (for the rest of the run)
```

Thread 7 is a runtime thread that creates a hidden window (most likely
the one .NET uses for system broadcasts; the trace does not name it). It
created that window and, inside the window
procedure (managed code reached through a reverse P/Invoke), went into a
loop that does nothing but wait for another thread. The only API call
in the loop is `FlushInstructionCache`, about 650 calls per 15 ms time
slice. On Windows this is harmless, because the scheduler preempts the
spinning thread and the one it waits for gets a CPU. On the runner,
nothing else could ever run.

## Why the time-slicer stood aside

64-bit programs are time-sliced at API calls. Every 15 ms the next call
goes through `preempt()`. That function takes the thread off the CPU if
it can. If it cannot, it lets the threads that are ready run *nested in
it* (`run_ready_threads`), the same way a wait does. There was one
exception, added earlier for Firefox: inside a callback it did neither,
on the grounds that a window procedure should not have other threads run
under it. For a short callback that rule is reasonable. For one that
never returns until another thread runs, it is a livelock.

```mermaid
sequenceDiagram
    participant T1 as Thread 1
    participant T7 as Thread 7 (in its window procedure)
    participant P as preempt()
    T1->>T7: SwitchToThread: thread 7 runs nested
    T7->>T7: CreateWindowExW, callback into WndProc
    loop about 650 calls per 15 ms slice
        T7->>T7: FlushInstructionCache, waiting for another thread
    end
    T7->>P: next API call after 15 ms
    P-->>T7: cannot suspend: inside a callback
    Note over P: before: in a callback, no nested run either
    Note over T7: spins for the rest of the run, nothing else runs
```

Note that the explicit yields were never the problem. `Sleep(0)`,
`SwitchToThread` (implemented as `Sleep(0)`) and waits with a timeout
already ran the other threads nested when the caller could not come
off the CPU. A spin that only calls an unrelated API had no way out.

## The fix

The rule is now: a callback that has kept the CPU for 100 ms counts as
starving the others. `preempt()` remembers which thread is inside which
callback (the thread and the stack pointer where its outermost callback
began) and since when:

```rust
fn kept_cpu_in_callback(ctx, thread, outermost: Option<u32>, now) -> bool {
    let Some(outermost) = outermost else { in_callback = None; return true };
    match in_callback {
        Some((t, level, since)) if t == thread && level == outermost => now - since >= CALLBACK_GRACE,
        _ => { in_callback = Some((thread, outermost, now)); false }
    }
}
```

Short window procedures behave exactly as before. A thread that is still
in the same callback 100 ms later lets the ready threads run nested in
it once per slice, which is the closest the single-stack design gets to
real preemption.

```mermaid
flowchart TD
    A["API call after a 15 ms slice: preempt()"] --> B{"can the thread<br/>come off the CPU?"}
    B -- yes --> S["suspend it, run the next thread"]
    B -- "no" --> C{"inside a callback?"}
    C -- no --> N["run the ready threads nested in it"]
    C -- yes --> D{"same thread, same outermost<br/>callback, for 100 ms or more?"}
    D -- "no: start or keep the clock" --> K["keep the CPU (short callbacks: as before)"]
    D -- yes --> N
```

After the change, the same GHelper run goes on:

```
[thread] 7 created: start 0x501419e0(0xa83240)
[thread] 7 ran: Some(Waiting), now waits for None
[thread] 8 created ...
[thread] 9 created ...
[thread] 7 ran: Some(Waiting), now waits for Some(Wait { messages: true, ... })
...
[thread] 11 created
```

Thread 7 now gets out of its window procedure and settles into its
message loop. Threads 8 to 11 (thread pool, timers) start, and the
program reaches its next missing piece: `GetThreadIOPendingFlag` is not
implemented, which .NET's thread pool workers call (#84).

Two unit tests pin the behaviour with no emulator and no .NET. In one, a
mock thread inside a callback spins making API calls until a second
thread, off the CPU, has written a flag. It ends, and not before the
grace period. The other checks the grace period itself: it starts again
for another callback or thread, and the thread's own code may yield at
once.

## What it teaches

- A cooperative scheduler built on nested emulation has one blind spot.
  A thread that cannot be unwound (because host frames sit under its
  guest frames) must be able to *host* the others instead. Otherwise
  any spin-wait inside a callback is a livelock.
- Spin loops in real runtimes do not always call a yielding API.
  CoreCLR's loop here called only `FlushInstructionCache`. If you
  emulate an OS, you cannot rely on the program to yield. Time-slicing
  has to hold even where it is inconvenient.
- `uniq -c` on an API trace is a cheap way to find a livelock: 180,000
  lines become a dozen, and the last distinct calls before the repeat
  show where the thread is stuck.
