---
title: "One last error for every thread: per-thread state that only worked while threads took turns"
date: 2026-12-14
issue: [395, 373, 414, 415]
tags: [concurrency, emulation, unicorn, kernel32, firefox, debugging]
description: "Moving an emulated program's threads from taking turns to real host threads broke GetLastError (one value for the whole process) and the FS segment (one GDT for every CPU). Both looked per-thread only because nothing ran in between."
---

Any system that runs guest threads cooperatively and then moves them onto
real host threads meets the same trap: state that *looks* per-thread
because only one thread ever ran at a time. A green-thread runtime moving
to an M:N scheduler, an interpreter dropping its global lock, an emulator
giving each guest thread its own CPU: the per-thread state that was really
"per whoever is running now" stops being correct the moment two threads
run at once. Nothing about it fails loudly. The values are just,
occasionally, someone else's.

OTW runs Windows programs. Besides its bare-metal kernel it has a headless
runner on Linux that executes programs on [Unicorn](https://www.unicorn-engine.org/)
(QEMU's CPU emulator as a library), used by the test suite. With
`OTW_PARALLEL_THREADS=1` that runner gives each thread of a 64-bit program
an emulated CPU and a host thread of its own. 32-bit programs' threads still
took turns on one CPU, switching inside their waits (#395). Turning them
loose found two such pieces of state, one in the CPU setup and one in the
Win32 layer.

## The FS segment: Unicorn ignores FS_BASE in 32-bit mode

A 32-bit Windows thread finds its thread block (TIB/TEB) through the FS
segment: `mov eax, fs:[0x18]` gives the TIB's own address, `fs:[0]` the
exception handler chain, `fs:[0x2C]` thread-local storage. In 64-bit mode
Unicorn lets you write the GS base register directly. In 32-bit mode a
write to `FS_BASE` is ignored; the base comes from a segment descriptor in
the global descriptor table, loaded when the FS selector is loaded. So the
runner kept a small GDT in guest memory and, when it switched threads on
its one CPU, rewrote the FS descriptor and reloaded FS.

With several CPUs that GDT is shared memory. If every CPU's GDTR points at
the same table, there is one FS descriptor for all of them, and whichever
thread last rewrote it decides what the next CPU to reload FS sees:

```mermaid
sequenceDiagram
    participant A as CPU A (thread 2)
    participant G as GDT entry 0x18 (shared)
    participant B as CPU B (thread 3)
    A->>G: write descriptor: base = TIB of thread 2
    B->>G: write descriptor: base = TIB of thread 3
    A->>A: load FS (0x18): base = TIB of thread 3
    Note over A: fs:[0x18] is another thread's TIB:<br/>its SEH chain, its TLS, its thread id
```

Real Windows has the same layout and the same answer: each processor has
its own GDT. The fix is the same here: each thread on a CPU of its own gets
a GDT page of its own (`gdt32(tib)`: flat code and data, FS based at its
TIB), and its CPU's GDTR points at that page before the selectors are
loaded. The selector value stays `0x18` everywhere, as programs that
compare it expect; only the table behind it differs per CPU.

```mermaid
flowchart LR
    subgraph shared["guest memory (every CPU maps it)"]
        G1["GDT page 1<br/>FS → TIB 1"]
        G2["GDT page 2<br/>FS → TIB 2"]
        G3["GDT page 3<br/>FS → TIB 3"]
    end
    C1["CPU 1: GDTR → page 1"] --> G1
    C2["CPU 2: GDTR → page 2"] --> G2
    C3["CPU 3: GDTR → page 3"] --> G3
```

A unit test runs two 32-bit Unicorn engines on two host threads over the
same memory, each with its own GDT: each reads its own TIB through
`fs:[0x18]`, one waits for a flag only the other can set (impossible if they
take turns), and their `lock inc`s on one counter add up.

## GetLastError: one value for the whole process

With the CPUs right, `THREADS32.EXE` (a test program whose threads must run
at once) passed. 32-bit Firefox did not. Its log, every run:

```
[Parent 4104, IPC I/O Parent] WARNING: pipe error in connection to 4228: 0: file ...\ipc_channel_win.cc:297
[Parent 4104, IPC I/O Parent] WARNING: Failed to launch gpu subprocess @InitializeChannel (Error:0)
```

and a few seconds later a null-pointer crash in the browser process.
"Pipe error ... : 0" is the telling part. Chromium's Windows IPC channel
does an overlapped `ReadFile` on its named pipe; when that returns `FALSE`
it calls `GetLastError()` and treats anything but `ERROR_IO_PENDING` (997)
as a broken pipe. Here it got **0**: a failed call that set no error.

The call did set one. In OTW's Win32 layer a 64-bit thread's last error
lives in its TEB (offset 0x68), where the program's own inline
`GetLastError` reads it. A 32-bit process had a single `last_error` field
for the process, and when the cooperative scheduler switched threads it
saved the outgoing thread's value and restored the incoming one's. That is
per-thread only as long as switches happen at those points. With threads
on CPUs of their own, any thread's call writes the same field:

```mermaid
sequenceDiagram
    participant I as IPC thread (CPU 1)
    participant L as process last_error
    participant O as another thread (CPU 2)
    I->>L: ReadFile → FALSE, last error = 997 (IO_PENDING)
    O->>L: any call that succeeds: last error = 0
    I->>L: GetLastError()
    L-->>I: 0
    Note over I: "pipe error: 0": the channel is closed,<br/>the GPU process is given up
```

The fix keeps the process-wide field as the working copy during a call (the
whole Win32 layer reads and writes it) but, while other threads of the
process run on CPUs of their own, a 32-bit call starts by loading its
thread's own value and ends by storing what it left back to that thread:
the same entry/exit discipline the 64-bit path already had with its TEB.
With it the pipe errors were gone and 32-bit Firefox opened its window with
threads on CPUs of their own. A unit test has two "threads" on CPUs of their
own set 997 and 0 in turn and each read back its own.

## Locked instructions against host code

One more piece of the same family, found by reading rather than by a
crash: the Win32 layer's own compare-exchange on guest memory (critical
sections, KERNEL32's `Interlocked*` exports, which 32-bit programs call
where 64-bit code has an instruction) went through Unicorn's
`uc_mem_read`/`uc_mem_write`. Against a guest `lock cmpxchg` on another
CPU that is not atomic: it is a read, a gap, and a write. It now does one
host `AtomicU32::compare_exchange` on the host memory behind the guest page
(every CPU maps the same host memory with `uc_mem_map_ptr`), which the
emulated `lock` instructions, translated to host atomics, see as one
operation.

## Numbers

On mini2 (16 cores), the headless runner, a debug build:

| | threads take turns | threads on CPUs of their own |
|---|---|---|
| `THREADS32.EXE` exit code | 2 (no answer while spinning) | 0 |
| `THREADS32.EXE` time (5 runs) | 1.41 s | 0.82 s |
| 32-bit Firefox, window titled | 20 to 24 s | 32 to 34 s |

Firefox is *slower* to its window this way, most likely because its
threads now contend for the runner's one process lock (every Win32 call
takes it) from many host threads instead of handing it over at their
waits; that was not measured further. It also hit an `int3` (a Firefox assertion, after
"failed to read handle payload from message") in one run of three
(#414), and two 32-bit installers still stall this way (#415): more
state of the same family is still to be found. The parallel mode stays opt-in on the runner; on bare metal, where the CPU runs
the code itself, it is the default (#373), and the last-error fix applies
there too, since both share the Win32 layer.

## What it teaches

- **"Per-thread" that is maintained by the scheduler is per-running-thread.**
  Save-on-switch is correct only if every point where another thread can
  run is a switch point. Moving to real parallelism removes that guarantee
  everywhere at once; `errno`, `GetLastError`, "current thread" fields and
  the like each need a home that belongs to the thread.
- **Descriptor tables are per CPU for a reason.** If an emulator gives you
  only selector-based segment bases (32-bit Unicorn), give every emulated
  CPU its own GDT rather than rewriting a shared one.
- **An error code of 0 after a failed call** is a strong hint that someone
  else wrote the error variable in between.
