---
title: "End task on a thread stuck in kernel code: rewriting the timer interrupt's return address"
date: 2026-12-17
issue: [572, 563, 349]
tags: [kernel, scheduling, locking, processes, concurrency, arm64]
description: "A thread looping inside a kernel call never comes back to where the kernel could stop it. Without unwinding, the timer interrupt can still end it: return into a stop routine instead of the interrupted code, but only at a tick where the thread holds nothing anyone else needs. What to check, what goes wrong on x86-64 and AArch64, and the re-entry bug the first try had."
---

On Windows, `TerminateProcess` ends a thread wherever it is in user mode.
The kernel never has to ask the thread to cooperate: the thread is either
in user code, where it can be dropped at any instruction, or in the
kernel, where it is short-lived and comes back out.

OTW runs Windows programs on its own bare-metal kernel, and there the
picture is different in one way that matters. A program's Win32 calls
(`ReadFile`, `CreateWindowEx`, `GetTickCount`) are served by OTW's own
Rust code, in kernel mode, holding the program's process lock. OTW's
built-in programs (its CMD.EXE, its console host) even run entirely
inside one such call. So "user mode" for a Windows program includes a
lot of kernel-mode code, and a loop in it is a loop the kernel itself is
running.

This post is about stopping such a loop from outside: what it takes to
kill a thread in the middle of kernel code, in a kernel that cannot
unwind, and the safety conditions that make it sound. Nothing here is
specific to Windows programs; any kernel or RTOS with a timer interrupt
and its own locks faces the same question.

## The symptom

Since [#563](https://github.com/bkielbasa/otw/issues/563) the desktop
no longer freezes when a program keeps its process lock: it draws the
program as it last was, marks it "(Not responding)", and Task Manager
lists it. End task then marks the process terminated. A thread that
waits, reads the console or loops in CMD's `for /l` notices: waits
return, `sync::ending` says so, and the call unwinds the ordinary way.

But a call that loops without ever waiting or asking never notices. Its
thread keeps a CPU at 100 % and keeps the lock; the process never goes
away, its memory stays, and Task Manager keeps listing it. To have such a
loop on demand, the kernel takes a test setting,
`OTW_TEST_SPIN=SPAWN.EXE:GetTickCount`: that program's first
`GetTickCount` borrows the process's state, then allocates and frees a
small block in a loop for good.

## Why the usual answers don't apply

- **Cooperative checks.** Put a "terminate requested" check in every
  long loop. OTW does that already (waits, console reads, CMD's loops,
  `sync::ending`), and it is the clean path: the call returns, every
  `Drop` runs. But it cannot cover a loop nobody thought of, which is the
  case that matters.
- **Unwinding.** The kernel targets (`x86_64-unknown-uefi`,
  `aarch64-unknown-uefi`) are `panic = "abort"`, MSVC-like, on stable
  Rust: no `catch_unwind`, no unwinder to inject a panic with.
  ([An earlier post](2026-12-11-ending-one-program-without-unwinding.md)
  has the details.)
- **Preemption.** The scheduler only switches tasks in ordinary kernel
  code; the timer makes *program* code give way, not kernel code.

What the earlier post did establish is that a task can be *given up*
without unwinding: switch away from it and never come back, with every
frame below left as it is. That is safe exactly when nothing on that
stack is anyone else's: the process's own lock and state are abandoned
with the process, and the task must hold no lock other programs need.
The kernel already counts those per task (every `SpinLock` and library
`Mutex` hold is +1/-1 on the running task).

So the missing piece is only *getting control* of a thread that never
calls into anything that could give it up.

## Getting control: return somewhere else

The timer interrupts the looping thread 1000 times a second. The
interrupt handler runs on the thread's own kernel stack and ends with
`iretq` (x86-64) or `eret` (AArch64), which resumes at the saved return
address. If the handler changes that saved address, the CPU "returns"
into a function of the kernel's choosing, on the same stack, with
interrupts on, exactly as if the interrupted code had called it. That
function, `stop_interrupted`, logs and calls the same "this thread stops
for good" path a thread takes when it finds its process's lock abandoned.
The frames of the loop are below it and never run again.

```mermaid
sequenceDiagram
    participant TM as Task Manager
    participant W as watch task (kernel)
    participant L as process lock
    participant T as looping thread (CPU 2)
    participant I as timer interrupt (CPU 2)
    TM->>W: TerminateProcess: process marked terminated
    Note over W: every 50 ms: terminated processes,<br/>lock still busy after 300 ms?
    W->>L: look for 50 ms: busy
    W->>L: abandon(); process listed as stopping
    W->>W: handles closed, window gone, waiters told
    loop every 1 ms
        I->>T: interrupt in kernel code
        Note over I: stopping? own stack? no locks held?<br/>heap free? interrupts were on?
    end
    I->>T: saved return address := stop_interrupted
    T->>T: stop_interrupted(): thread counted stopped
    T->>W: last thread: address space, state, stack freed
```

The decision is split in two. A *watch* task in the kernel, every 50 ms,
looks at processes that were ended from outside: if one has been ending
for 300 ms (time for the cooperative paths to work) and its lock is still
busy after a 50 ms try, the process is given up: its lock is abandoned,
its handles closed, its windows removed, and it is put on a small
lock-free list of processes whose threads stop where they stand. The
interrupt handler only reads that list. (A process that exits of itself
gets 5 seconds rather than 300 ms: its files may still be being
written.)

## When the handler may redirect

This is the heart of it. Redirecting is "give the task up right here",
so the same rules apply as for giving a task up anywhere, plus a few
that come from being inside an interrupt:

| Check, at the tick | Why |
| --- | --- |
| the task's process is on the stopping list | only threads of a process given up |
| the task holds no counted lock | the process table, file system, scheduler queues: others would wait forever |
| the heap's lock is free | it is the one lock not counted per task (too hot); held by anyone, try the next tick |
| the code interrupted had interrupts on | off means an interrupt handler or a section that must finish |
| the interrupted stack pointer lies in the task's own stack, with room left | see below |
| the task is not already on its way to the stop | see below |

None of these needs a lock, which matters: the handler must not take a
lock the interrupted code might hold. When any check fails, the handler
returns normally and looks again at the next tick. A loop that holds a
shared lock *for good* would hang everyone anyway; a loop that holds one
now and then is caught between two holds within a few ticks. In the test
loop, which takes the heap's lock on every round, the stop followed the
give-up at once in every run.

Two of the checks came from things that went wrong or nearly did:

**The switch window.** The scheduler sets "current task = next" a few
instructions before it disables interrupts and switches stacks. A tick
in that window sees the *next* task as current while the CPU runs the
*previous* task's code. If the next task were a stopping thread, the
handler would send the wrong stack into the stop. Checking that the
interrupted stack pointer lies inside the current task's own stack
rules the window out without touching the scheduler.

**Re-entry.** The first VM run logged this:

```
OTW kernel: a thread of process 0x1004 (task 11) stopOTW kernel: a thread of process 0x1004 (task 11) stops in KERNEL32.dll!GetTickCount: the process was ended
```

The stop routine itself is kernel code of a stopping thread, holding no
lock between two writes to the serial port, so the next tick redirected
it *again*, into a fresh `stop_interrupted` a bit further down the same
stack. Harmless here, but wrong: the handler now marks the task as
"giving its process up" when it redirects, and that flag is one of the
checks.

## The two architectures

**x86-64.** In 64-bit mode the CPU pushes `SS:RSP` on every interrupt,
even without a privilege change, so the handler can set both `RIP` and
`RSP` in the frame `iretq` pops. The new `RSP` is put 512 bytes below
the interrupted one and made to look like a function entry
(`RSP % 16 == 8`). Nothing may be *written* there by the handler: the
handler's own saved registers and XSAVE area sit just below the
interrupted stack pointer and are restored from after the frame is
edited. Once `iretq` has run they are dead, and the stop routine can use
the space. The kernel has no red zone (`"disable-redzone": true`), and
the stop routine's caller-owned home space (Windows x64 ABI, which the
UEFI target uses for `extern "C"`) lands in that dead area too. The
handler also clears `TF`, `DF` and `AC` in the saved `RFLAGS`: `AC` set
between a `stac` and a `clac` would leave the stop routine able to touch
user pages unchecked with SMAP on.

**AArch64.** An IRQ taken at EL1 with `SP_EL1` saves the registers on
that stack and returns with `eret` to `ELR_EL1`; the stack pointer after
the return is simply where it was, so only `ELR` is rewritten (and
`x29`/`x30` zeroed: there is no caller). The interrupted `SP` is the
frame's address plus its size, always 16-byte aligned on AArch64. IRQs
taken with `SP_EL0` at EL1 (`el1t_irq`) are left alone: the kernel never
runs that way, and the stack would not be the task's.

## Result

On both architectures (x86-64 on QEMU/KVM, AArch64 on QEMU/HVF), with
the spinning `SPAWN.EXE` at 25 % CPU (one of four) and "(Not responding)"
in Task Manager, End task:

```
SPAWN.EXE (process 0x1014) is given up 350 ms after it began to end: it was ended, but kept its lock in KERNEL32.dll!GetTickCount for good
a thread of process 0x1014 (task 13) stops in KERNEL32.dll!GetTickCount: the process was ended
process 0x1014's memory is freed: 1208 KiB of pages and tables, 0 sections; 1 given-up threads
process 0x1014's runner and Win32 state are freed (Freed): 5947 KiB
freed 1 given-up tasks and their stacks (512 KiB)
```

Task Manager's next refresh shows it gone and the CPU idle; the desktop
and the other programs carry on. A program that calls
`TerminateProcess(child, 42)` on a child looping the same way gets its
wait back at once and exit code 42, and the child's memory goes 350 ms
later. CMD.EXE in a nested `for /l` loop is ended the cooperative way,
before the watch ever looks.

## What it teaches

- **A kernel without unwinding can still kill a thread in kernel code**,
  if "giving a task up" is already safe: the timer interrupt is the
  universal entry point, and the saved return address is the lever.
- **The safety question is the same as for any abandonment**: does the
  stack hold anything shared? Counting shared lock holds per task (cheap:
  one increment per lock taken) is what makes it answerable at an
  arbitrary instruction. Locks too hot to count can be checked globally:
  if anyone holds them, wait a tick.
- **An interrupt-time decision must not take locks**, so the data it
  reads (which processes are stopping) has to be lock-free; a fixed array
  of atomics is enough.
- **Mark what you redirect.** Code you redirect into is itself
  interruptible and, by construction, satisfies the conditions that sent
  it there.
- **Keep the cooperative path first.** Most loops can and should end
  cleanly; the forced stop is a backstop after a grace period, not the
  mechanism.
