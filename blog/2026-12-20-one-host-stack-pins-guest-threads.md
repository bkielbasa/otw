---
title: "Guest threads nested on one host stack: the wait that pinned everything under it, and coroutines that fixed it"
date: 2026-12-20
issue: [489, 475, 274]
tags: [emulation, concurrency, scheduling, unicorn, qemu, rust, debugging]
description: "An emulator that runs every guest thread on one host stack, calling into guest callbacks from native code, deadlocks whenever a thread waits inside a callback for a thread underneath it. One host stack per guest thread (stackful coroutines on one host thread) removes the whole class; here is what had to change hands at each switch, including the setjmp buffers the CPU emulator files by nesting level."
---

If your emulator implements the guest's operating system in native code
(a Win32 layer over a CPU emulator, a syscall-level emulator, a game
console HLE) and that native code ever calls back into the guest, you
have a problem the moment the guest has more than one thread and you
run them on one host thread. This is that problem, the three patches
that did not fix it, and the one that did.

## The setting

OTW runs Windows programs: the CPU is emulated (Unicorn, which is QEMU's
TCG), and the Win32 API is native Rust. A guest call to `SendMessageW`
lands in a hook; the Rust code behind it may call the program's window
procedure, which is guest code again, so it starts a nested
`uc_emu_start` from inside the hook and returns when the guest code
reaches a sentinel address.

In the headless runner a process's threads took turns on one host thread
and one engine. The scheduler was a loop in the wait code: a thread that
has to wait runs the threads that can go on, each with one more nested
`uc_emu_start`, right there on the host stack.

That works as long as a waiting thread can get out of the way. At its
top level it can: the hook sets the guest's program counter back to the
call, stops the emulation, and the call is simply made again when the
thread next runs. No host frames survive.

Inside a callback it cannot. The host stack then holds the frames of
`DispatchMessageW`, the nested `uc_emu_start` for the window procedure,
and the hook of whatever the window procedure called. They cannot be
replayed, so they have to stay, and the only way to let another thread
run is to run it *on top*.

## The symptom

```mermaid
sequenceDiagram
    participant H as host stack (one)
    participant T1 as thread 1 (first)
    participant T2 as thread 2
    Note over T1: Sleep(100), then SetEvent(e)
    T1->>H: wait loop: run ready threads
    H->>T2: uc_emu_start (nested in thread 1's Sleep)
    Note over T2: GetMessage -> window procedure (callback)
    T2->>H: WaitForSingleObject(e) inside the callback
    Note over H: thread 2 cannot come off the CPU:<br/>its callback frames are on the stack
    H-->>H: thread 2's wait loop: nobody else is ready
    Note over T1,T2: thread 1's Sleep is over, but its frames are<br/>UNDER thread 2's. It can only go on when thread 2 returns.<br/>Thread 2 returns when thread 1 sets e. Deadlock.
```

A test program makes it concrete: thread 2 owns a window, a third thread
sends it a message, and its window procedure waits (5 seconds at most)
for an event that the first thread sets after `Sleep(100)`. On Windows
that takes 100 ms. Nested on one stack, the window procedure's wait
timed out after its 5 seconds, every time. The same with a DLL's
`DllMain` waiting during `LoadLibrary` (10 s for two waits), and a
process with threads parked inside APCs never managed to exit at all.

In a real program it showed up as a hang that came and went with the
machine's load: ILSpy (.NET, WPF) sometimes never loaded its main
layout, because a thread dispatching an exception, on top, wanted a
critical section held by a thread underneath it.

## Three patches that treated the symptom

Each of these was a real fix for a real hang, and each left the cause
alone:

1. **Leave the callback level when the guest left it.** CoreCLR resumes
   after a catch by jumping out of the handler we called. The nested
   level never returned, so the thread could never again reach its top
   level and get out of the way. Detect the stack pointer above the
   level's boundary and end the level.
2. **Put exceptions off.** A thread about to dispatch an exception
   (handlers are callbacks) was taken off the CPU instead, for up to a
   second, if a thread under it held a critical section: the handler
   would likely want it.
3. **A grace period.** The first thread ran nobody from inside a callback
   until it had kept the CPU there for 100 ms.

Plus two diagnostics that printed "waits for good" when the situation
was detected, which is a good sign that the design is wrong: the code
could name the deadlock precisely and do nothing about it.

## The fix: a host stack per guest thread

The frames that cannot be replayed have to live somewhere other than
on top of somebody else's. So every guest thread but the first gets a
host stack of its own, and the runner switches between them: stackful
coroutines, all on the one host thread, with the one engine.

```mermaid
sequenceDiagram
    participant T1 as thread 1 (host thread's stack)
    participant T2 as thread 2 (own host stack)
    Note over T1: Sleep(100), then SetEvent(e)
    T1->>T2: resume (switch stacks)
    Note over T2: GetMessage -> window procedure (callback)
    Note over T2: WaitForSingleObject(e): file the wait, park
    T2-->>T1: park (switch back); frames stay on thread 2's stack
    Note over T1: Sleep is over: SetEvent(e)
    Note over T1: next wait: thread 2 is ready
    T1->>T2: resume: back in the middle of its wait
    Note over T2: the wait returns, the window procedure returns
```

The switch itself is twenty lines of assembly per architecture (push the
callee-saved registers, swap stack pointers, pop, return), over stacks
that are 64 MiB of reserved address space each with a guard page.
Asymmetric: `resume` runs a thread until it `park`s, and control comes
back to the resumer. The first thread stays on the host thread's own
stack and remains the scheduler, so the order in which threads run did
not change.

Why not a host thread per guest thread with a baton passed between
them? It is the same control flow, but everything that is
`thread_local!` in the native layer (84 of them here, many of them test
seams such as a stopped clock) would silently become per guest thread,
`Rc` state would cross threads, and on Apple Silicon the JIT's
write-protection toggle is per host thread. Coroutines keep one host
thread, so all of that stays as it was.

## What has to change hands at a switch

This is the part worth stealing. A stack switch is easy; the state that
was quietly *shaped like a stack* is where it goes wrong.

**The CPU emulator's nesting.** Unicorn supports nested `uc_emu_start`
and files each level's `sigjmp_buf` and exit address under the level's
number:

```c
if (sigsetjmp(uc->jmp_bufs[uc->nested_level - 1], 0) != 0) { ... }
```

`cpu_loop_exit` does `siglongjmp(uc->jmp_bufs[nested_level - 1])`. That
is correct only while levels end last-in-first-out on one stack. With
two stacks, thread 2 can be parked at level 3 while thread 1 goes back
to level 1 and starts a new level 2: the buffer filed under "2" now
belongs to a frame on another stack, and the next guest exception
`longjmp`s into it. So the level count, the buffers and exit addresses
of the levels in progress, and the "is a run in progress" flags are
saved and loaded per stack (about sixty lines in the vendored `uc.c`).

**Thread-locals that are really per call.** Two in our case: the "which
call is this thread serving" pointer that a panic report reads, and a
list of saved per-call state (current thread id, last error) that the
process lock pushes when a call gives the lock up and pops when it
comes back. The pop takes the *innermost* entry. Interleave two stacks
and the innermost entry is somebody else's: a thread would come back
from a wait as another thread, with its last-error value. Each stack
now carries its own tail of that list.

**Where a switch may happen.** Only where the code already tolerated
another thread: the places where, with one CPU per guest thread, the
big lock is released (the wait's sleep, the time-slice check at call
entry). That one rule is why no native state needed auditing beyond the
thread-locals: the coroutine switch creates no interleaving that the
multi-threaded mode did not already have.

**Teardown.** A parked stack has live frames holding `Rc`s and borrows.
It is never freed with frames on it: at process exit each parked thread
is resumed one last time with "the process is ending" set, its wait
gives up, and it unwinds by returning. A test runs exit-with-parked-
threads 200 times.

## Result

| scenario (guest test program) | nested on one stack | a stack per thread |
|---|---|---|
| window procedure waits for the first thread | fails after 5.1 s (the wait's limit) | 0.13 s |
| `DllMain` and a TLS callback wait | fails after 10.2 s (two limits) | 0.33 s |
| `ExitProcess` with threads parked in callbacks | never exits (killed after 60 s) | 0.11 s |
| exception handler wants a lock held below (32-bit) | hangs ("waits for good") | 0.18 s |

The first three rows are the same for x64, x86 and ARM64 guests.

The put-off, the grace period and the diagnostics are deleted. The
first patch stays, for a different reason: a level the guest abandoned
would otherwise sit on that thread's stack for ever.

## What it teaches

- If native code calls back into the guest, a guest thread's state
  includes host frames. Either every such call is restartable (it is
  not), or each guest thread needs its own host stack. Nesting them
  works until the first wait inside a callback.
- When you add coroutines to a codebase, grep for everything indexed by
  nesting depth and every thread-local with push/pop discipline. Those
  are stacks in disguise, and they are now trees.
- A diagnostic that can describe a deadlock exactly is a design review
  waiting to be read.
