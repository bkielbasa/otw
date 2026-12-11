---
title: "Ending one program without unwinding: giving up a task in the middle of a call"
date: 2026-12-11
issue: [349, 348, 361]
tags: [kernel, memory, locking, scheduling, processes, unicorn]
description: "On bare metal a block a program's call needed that the heap could not give stopped the whole OS. The kernel cannot unwind (UEFI targets, stable Rust, panic=abort), so it now gives the task up for good instead: nothing below it is dropped, which is safe exactly when it holds nothing another program needs. A per-task count of kernel-wide locks decides."
---

The [post on allocations sized by a program](2026-12-11-a-kernel-cannot-say-no-to-one-program.md)
ended with a wish: when OTW's bare-metal kernel cannot give a block that
a *program's* call asked for, end that program, not the whole OS. On
Windows a program that asks for too much gets `STATUS_NO_MEMORY`, or at
worst dies alone. On OTW the panic handler drew a blue screen.

That post fixed the known causes (about ninety places that sized a block
from a program's numbers now ask fallibly). This one is about the safety
net for the ones still unknown.

## Why not just unwind

The textbook answer is to catch the panic at the system-call boundary:
build with `panic = "unwind"`, wrap the call in `catch_unwind`, and let
every frame between the boundary and the failed allocation run its
`Drop`. The lock guards release, the `RefCell` borrows end, the half-made
`Vec`s are freed. The issue proposed exactly that, with the `unwinding`
crate as the `no_std` unwinder.

Asking the compiler what the kernel's targets are settles it:

```
$ rustc -Z unstable-options --print target-spec-json --target x86_64-unknown-uefi
  "is-like-msvc": true,
  "is-like-windows": true,
  "linker-flavor": "msvc-lld",
  "panic-strategy": "abort",
```

(and the same for `aarch64-unknown-uefi`). Three things follow:

- The UEFI targets are MSVC-like. Their unwind information is Windows'
  (`.pdata`/`.xdata`, SEH personality routines), not the DWARF
  `.eh_frame` that the Itanium-style `unwinding` crate walks. There is no
  `no_std` SEH unwinder to drop in.
- Their prebuilt `core` and `alloc` are compiled with `panic = "abort"`.
  Unwinding through them needs `-Z build-std`: a nightly toolchain, where
  OTW builds on stable.
- `catch_unwind` itself is in `std`. In `no_std` it is the unstable
  `core::intrinsics::catch_unwind`.

So unwinding means a nightly compiler, a self-built `core`, and an SEH
unwinder written for a UEFI kernel, before the hard part (making every
subsystem call unwind-safe) even starts.

## What "end the program" needs, without unwinding

The panic handler runs on the stack of the task serving the call. It
cannot return. But it does not have to die *with the OS*: the kernel's
scheduler can switch away from that task and never come back. Every
frame below stays exactly as it is, forever. The question is what that
leaves held.

```mermaid
flowchart TB
    subgraph task["the task serving GDI32!CreateDIBSection (given up)"]
      A[Runner::system_call: the process's lock held]
      B[subsystem: the process's SharedState borrowed mutably]
      C["Vec::with_capacity(8 GiB)"]
      A --> B --> C
    end
    C -->|heap: null| P[panic handler]
    P --> Q{holds a lock<br/>another program needs?}
    Q -->|no| G[give the task up:<br/>end the process by its pid]
    Q -->|yes| BS[blue screen, as before]
```

Everything on that stack falls into two groups:

1. **The program's own.** Its subsystem lock (`BigLock`), its
   `SharedState` (each process has its own), its runner's `RefCell`s, its
   address space. Left held, they hurt only those who would look at the
   process again: its other threads, the desktop drawing its windows, the
   status report.
2. **Everyone's.** The process table (`kobj`), the file system, the
   desktop's list of programs, the scheduler's queues: kernel-wide locks.
   Left held, the next program that needs one waits forever.

Group 2 cannot be let go of without its `Drop`, so the kernel must know
whether the task holds any. Group 1 can be let go of wholesale, if
nobody ever looks at it again.

## Counting the locks a task holds

The kernel has two lock types other programs share: its own `SpinLock`
and the library's `sync::Mutex` (used by `kobj` and the subsystem's
other global tables). Each now counts, in the running task, the holds it
gives out: `+1` when taken, `-1` when the guard drops. The heap's own
lock is the one exception: it is taken for every block, and it is never
held where a block is refused (the heap returns null after letting go).

The panic handler asks a pure function, `kernel::contain::verdict`, with
what it knows:

| Question | Why it matters |
| --- | --- |
| Is the message alloc's "memory allocation of N bytes failed"? | Any other panic is a bug whose half-done state may be anyone's. |
| Is the task serving a program's import, of a real process (pid not 0)? | The desktop's own work has no program to end. |
| Are interrupts on? | Off means an interrupt handler or a spell that must finish. |
| Does the task hold no kernel-wide lock? | The heart of it. |
| Is it not already giving a program up? | A second failure while ending one stops the kernel. |

All yes: the program ends. Any no: the blue screen, as before, with a
log line saying which answer was no.

## Giving the process up

The process is then let go of from the outside, by its id, touching
nothing of its own state:

```mermaid
sequenceDiagram
    participant T as failing task (thread 2 of the program)
    participant L as the process's BigLock
    participant W as its other threads
    participant D as the desktop
    participant K as kobj / console / services
    T->>T: verdict: end the program
    T->>L: abandon(): flag set, every waiter woken
    T->>W: wake their CPUs (back from program code)
    T->>D: program_gone(lock): leaves the list, notice shown
    T->>K: ended_pid(pid, STATUS_NO_MEMORY): handles closed, waiters told
    T->>T: sched::abandon(): switched away for good
    W->>L: acquire: abandoned, the thread is given up too
    D->>L: Hold::look: abandoned, None: the program is skipped
```

`BigLock::abandon` is the new piece in the lock. An abandoned lock is
never taken again: a thread of the process that comes for it (from
program code, from a wait) is given up where it stands, and the desktop,
which used to take a program's lock with `Hold::urgent`, now takes it
with `Hold::look`, which returns `None` for an abandoned process. The
desktop was the one caller that could otherwise have waited forever: it
holds its list of programs while it looks at each.

The given-up tasks are never freed. A task's stack is normally freed
when it ends; this one's frames may still be pointed at (a wait queue, a
borrowed `RefCell`'s owner), so it stays. That is 512 KiB per thread,
plus the program's address space, which its other threads may still be
running in until they come back. Freeing the address space once the last
of them has stopped is a follow-up.

## Trying it

None of the known causes are left to try it with, so the kernel takes a
test setting: `OTW_TEST_NO_MEMORY=MessageBoxW;WaitOnAddress;GetMessageA`
makes a call of those imports ask for a terabyte, with the process's
state borrowed mutably, as Paint's `CreateDIBSection` once did.

On an ARM64 test VM (4 CPUs), started one after another from the Run
dialog, the serial log reads:

```
asked to run C:\OTW\HELLO64.EXE
HELLO64.EXE (process 0x1004) is ended: out of memory in USER32.dll!MessageBoxW: a block of 1024 GiB could not be had
asked to run C:\OTW\THREADS64.EXE
THREADS64.EXE (process 0x1014) is ended: out of memory in KERNEL32.dll!AcquireSRWLockExclusive: a block of 1024 GiB could not be had
a thread of process 0x1014 (task 15) stops: the process was ended
a thread of process 0x1014 (task 16) stops: the process was ended
a thread of process 0x1014 (task 17) stops: the process was ended
a thread of process 0x1014 (task 13) stops: the process was ended
asked to run C:\OTW\DISPLAY.EXE
DISPLAY.EXE (process 0x1034) is ended: out of memory in USER32.dll!GetMessageA: a block of 1024 GiB could not be had
asked to run C:\OTW\HELLO.EXE
HELLO.EXE exited with 0
```

An x86_64 VM gave the same lines, with `THREADS64.EXE` there (a
hand-assembled program whose four workers build a lock from
`WaitOnAddress` and `WakeByAddressSingle`) failing in
`KERNEL32.dll!WaitOnAddress`, and its other four threads stopping.

Each ended program left a "Program Error" notice on the desktop
("HELLO64.EXE was ended: out of memory in USER32.dll!MessageBoxW: a block
of 1024 GiB could not be had."), its console host exited normally, and
the next program ran. `THREADS64.EXE` is the interesting one: four
worker threads on four CPUs contend for an SRW lock; one of them failed,
the other three and the main thread (waiting in
`WaitForMultipleObjects`) each stopped at their next try for the
process's lock.

The first run of that test found a hole: instead of the fourth line from
the bottom of that group, it said

```
stopped: task 18 (process 0x0) waited for the lock of a process that was ended
```

A worker thread's task took its process's id only *after* taking the
process's lock (it read the id from the process's state, which needs
the lock). A worker that was just starting when the process was given up
looked like a stranger waiting for someone else's lock, and the kernel
stopped rather than guess. The id is now given to the task when it is
made.

## What it teaches

- "Catch the panic" is not one decision but three: the target's unwind
  format, how `core` was built, and whether `catch_unwind` exists in
  `no_std`. For OTW's UEFI targets all three say no on stable Rust.
- Without unwinding, a kernel can still contain a failure if it can tell
  *whose* state the failing stack holds. Here that is one counter per
  task, updated where locks are taken and released, and one flag per
  process lock.
- The process's own state needs no cleanup if nobody looks at it again:
  making every look go through one fallible call (`Hold::look`) turned
  "the desktop might hang" into a `None` it already knew how to skip.

## The other finding: a million warnings (#361)

While 32-bit Firefox ran under the headless runner, Unicorn printed
`WARNING: Your register accessing on id 41 is deprecated...` 1.13
million times in 240 seconds, often in the middle of OTW's own lines.
Ids 41 and 44 are `UC_X86_REG_RIP` and `UC_X86_REG_RSP`. In 32-bit mode
Unicorn's `reg_read` handles `EIP` and `ESP` but not the 64-bit names: it
leaves the value 0 and prints the warning, every call. Two places did it
on hot paths: the fault delivery (`deliver_fault` read RSP for its log
line, which is why 32-bit faults said `rsp 0x0`) and the DEP fetch check
in `space.rs`, which read RIP first and fell back to EIP only when it
read 0. Both now read the mode's own register (`stack_pointer`, Unicorn's
`pc_read`), as do the trace-only paths, and the 32-bit stack walk in the
fault trace reads 4-byte return addresses instead of 8-byte ones (two of
them side by side made one value above 4 GiB, so none were shown).
