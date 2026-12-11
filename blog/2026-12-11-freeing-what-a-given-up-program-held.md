---
title: "Freeing what a given-up program held, and giving up a host thread from inside malloc"
date: 2026-12-11
issue: [364, 366, 349]
tags: [kernel, memory, scheduling, processes, locking, testing]
description: "A program the kernel gave up in the middle of a call kept its whole address space and a 512 KiB stack per thread for good. A count of the process's threads that have not stopped decides when both can go. On the headless runner the same failure ended every program at once; std cannot unwind out of an allocation there, so the runner's allocator gives the host thread up instead, with every library lock counted per thread."
---

The [previous post](2026-12-11-ending-one-program-without-unwinding.md)
ended a program, not the OS, when a block its call needed could not be
had: the task serving the call is switched away from and never run again,
with every frame on its stack left as it was. It left two things open.

1. On bare metal, everything the program held stayed taken: its address
   space (all its pages) and each given-up thread's 512 KiB kernel stack.
   For a failure that *is* about memory running short, that is the wrong
   way round (#364).
2. Under the headless runner (`otw-vm --run`), where a program and the
   programs it starts share one Linux process, the same failure still
   ended everything (#366).

## When may a given-up program's memory go?

Not when the failing thread is given up. The program's other threads may
be running its code on other CPUs at that moment, in its page tables.
They stop where they next come for the process's lock (the timer brings
each back from program code within a millisecond), but that is *later*.

So each process now counts its threads that have not stopped: one for the
first thread, one more for each thread made (counted before the new task
can run), one less as each stops, whether it ends as threads do or is
given up. One bit of the same word says the process was given up, so a
single atomic operation decides who is last:

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Running: count 1 (first thread)
    Running --> Running: CreateThread: +1
    Running --> Running: a thread ends: -1
    Running --> GivenUp: a call's block cannot be had: set the bit
    GivenUp --> GivenUp: a thread stops at the lock: -1
    GivenUp --> Freed: the -1 that leaves only the bit
    Freed --> [*]
```

`fetch_sub` returning exactly "bit + 1" means *this* thread took the
count to zero after the process was given up; `fetch_or` returning 0 means
no thread was left when it was given up. Exactly one caller ever sees
either. Before it counts itself out, each thread switches its CPU back to
the kernel's own tables, so when the count reaches zero no CPU has the
program's tables loaded, and (x86 without PCIDs, ARM64's `tlbi vmalle1is`
on every switch) none has their entries in its TLB.

The last one then frees the space with a new `AddressSpace::release`:
what `Drop` did, without dropping. The space lives inside the process's
runner, on the first thread's stack, which is never unwound, so `Drop`
never runs; `release` frees every page and table of the lower half and
leaves an empty root behind.

## Freeing a stack you are standing on

The given-up tasks' stacks go too, but a task cannot free the stack it
runs on, and the last thread to stop is often given up itself. So the
scheduler keeps the given-up tasks in a list as each is switched away from
(the same place it frees a task that ended), and the last thread hands it
their ids. Whichever CPU next switches tasks, on another task's stack,
frees those that are switched away from.

```mermaid
sequenceDiagram
    participant W as worker (failed)
    participant M as first thread
    participant S as scheduler (next switch)
    W->>W: contain: lock abandoned, process ended, bit set
    W->>W: off the program's tables, count 2 -> 1
    W->>S: switched away (given up)
    S->>S: listed
    M->>M: comes for the lock: abandoned
    M->>M: off the program's tables, count 1 -> 0: last
    M->>M: release the address space
    M->>S: free tasks {W, M} once switched away
    M->>S: switched away (given up)
    S->>S: both switched away: no wait points into them: freed
```

"Nothing points into them" is checked, not assumed: a stack is kept if
any task still waits on a word inside it, or the task itself is still
listed as waiting (`kernel::contain::stacks_to_free`). Everything else
that knew the threads (the process table, the desktop's list, the runner
list) let go of the process by its id when it was given up.

One more thing the given-up process held: threads asleep in a wait only
the failed thread would have ended. They are now woken when the process
is given up; a wait may always end early, and each comes back to take the
process's lock again, where it stops.

## Trying it

The same test kernel as last time (`OTW_TEST_NO_MEMORY` makes calls of
`MessageBoxW`, `WaitOnAddress` and `GetMessageA` ask for a terabyte), on an
x86_64 test VM with 4 CPUs, three programs given up one after another
from the Run dialog, then one that runs normally:

```
HELLO64.EXE (process 0x1004) is ended: out of memory in USER32.dll!MessageBoxW: a block of 1024 GiB could not be had
process 0x1004's memory is freed: 1196 KiB of pages and tables, 0 sections; 1 given-up threads (heap: 3051746 KiB free)
freed 1 given-up tasks and their stacks (512 KiB; heap: 3050521 KiB free)
THREADS64.EXE (process 0x1014) is ended: out of memory in KERNEL32.dll!WaitOnAddress: a block of 1024 GiB could not be had
a thread of process 0x1014 (task 17) stops: the process was ended
a thread of process 0x1014 (task 14) stops: the process was ended
a thread of process 0x1014 (task 16) stops: the process was ended
a thread of process 0x1014 (task 12) stops: the process was ended
process 0x1014's memory is freed: 1244 KiB of pages and tables, 0 sections; 5 given-up threads (heap: 3025003 KiB free)
freed 5 given-up tasks and their stacks (2560 KiB; heap: 3027564 KiB free)
DISPLAY.EXE (process 0x1034) is ended: out of memory in USER32.dll!GetMessageA: a block of 1024 GiB could not be had
process 0x1034's memory is freed: 1212 KiB of pages and tables, 0 sections; 1 given-up threads (heap: 3020611 KiB free)
freed 1 given-up tasks and their stacks (512 KiB; heap: 3021144 KiB free)
HELLO.EXE exited with 0
```

`THREADS64.EXE` shows the ordering: the memory went only after the fifth
thread (task 12, its first thread, back from `WaitForMultipleObjects`)
had stopped, and the five stacks went at the next switch, 2.5 MiB that
the heap's free count shows coming back. The desktop went on, and the
last program ran as usual. An ARM64 VM (4 CPUs, `THREADS64.EXE` failing
in `AcquireSRWLockExclusive` there) gave the same picture: 1228 KiB of
pages and tables, then five stacks, freed after its fourth "stops" line.

## The headless runner: std will not unwind out of malloc

On Linux the natural tool exists: `std` with `panic = "unwind"` and
`catch_unwind`. But a failed infallible allocation does not panic. It
calls `handle_alloc_error`, whose hook (unstable to replace) prints
"memory allocation of N bytes failed" and aborts the process. The
alternatives close one by one:

- Panic in the global allocator instead of returning null: the
  allocator's entry points are `nounwind`, and `GlobalAlloc`'s contract
  says unwinding out of it is undefined behaviour. In practice the panic
  aborts at that boundary.
- Catch it further out: every call is served inside a Unicorn hook, a C
  frame that no Rust panic may cross either.

So the runner does what the kernel does. Its global allocator, when the
system refuses a block, asks the same `verdict` the kernel's panic
handler asks, with what the host knows:

| Question | How the host knows |
| --- | --- |
| Is a call being served, and of which process? | a thread-local set around each call in the Unicorn hook |
| Is that process a nested one? | `NestedLauncher` lists each process it starts (the first one's end is the run's end) |
| Does the thread hold a lock other programs need? | every `Mutex` and `RwLock` of the library now counts its holds per thread |
| Is the caller ready for a refusal? | `kernel::sized` (#348) marks its fallible requests: those are left to fail the call |

The last row matters: the ninety places that size a block from a
program's numbers ask fallibly, and must keep getting `None` (and failing
the call with `ERROR_NOT_ENOUGH_MEMORY`) rather than ending the program.
The allocator cannot see the difference between `try_reserve` and
`Vec::with_capacity`; a per-thread "may be refused" mark can.

The lock count needed no change to the library's code: every module
already names `std` through `crate::platform`, which on a host was the
standard library itself. `platform::sync` is now the standard `sync` with
`Mutex`, `Condvar` and `RwLock` replaced by thin wrappers that count each
hold in a thread-local (a `Condvar` wait counts the lock as given back
while it waits).

When the verdict is "end the program", the allocator never returns: it
abandons the process's lock, tells the rest of the run the process ended
with `STATUS_NO_MEMORY`, and sleeps for good. Its other threads stop where
they next come for the lock.

`SPAWN.EXE`, a hand-assembled test program, starts a copy of itself
whose standard output is a pipe; the child writes "hello from the
child" to it and exits with 7, and the parent exits with the child's
exit code * 1000 + the bytes it read. With
`OTW_TEST_NO_MEMORY=WriteFile` the child's `WriteFile` asks, with its
process's state borrowed, for a block no host will give. The first try
found nothing to contain: the call succeeded. These hosts run Linux with
`vm.overcommit_memory=1`, which grants a terabyte (the bare-metal test's
size) without a second thought, and `Vec::with_capacity` never touches
it. The runner's test setting now asks for 2^60 bytes, past any address
space. Then:

```
[process] process 0x1008 is ended: out of memory in KERNEL32.dll!WriteFile: a block of 1073741824 GiB could not be had
guest exited with status 0x000059d8 after 9 API calls
```

`0x59d8` is `0xC0000017 * 1000` cut to 32 bits: the parent saw its child
end with `STATUS_NO_MEMORY`, read nothing from the broken pipe, and ended
as usual; so did the run. Before, std's handler would have printed
"memory allocation of 1152921504606846976 bytes failed" and aborted the
whole run, parent included.

```mermaid
sequenceDiagram
    participant C as child's host thread (in a Unicorn hook)
    participant A as HostHeap (global allocator)
    participant K as process table
    participant P as parent's host thread
    C->>A: Vec::with_capacity(2^60)
    A->>A: System: null; not fallible; nested call; 0 locks held
    A->>K: lock abandoned; ended_pid(child, STATUS_NO_MEMORY)
    A->>A: sleep for good (never returns)
    K-->>P: pipe broken, child's handle signalled
    P->>P: ReadFile: 0 bytes; GetExitCodeProcess: 0xC0000017
```

## What it teaches

- "Free it when nobody uses it" needs a precise "nobody": here a count of
  threads, one bit for "given up", and each thread leaving the address
  space *before* counting itself out.
- A task cannot free its own stack; the scheduler's switch, which already
  frees ended tasks from the next task's stack, is the natural place.
- Where std cannot unwind, the same trick as a kernel without unwinding
  works in user space: decide inside the allocator, then never return.
  It needs the same knowledge the kernel needed: whose call, and which
  shared locks the thread holds.
