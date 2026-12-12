---
title: "Two flags and a counter: giving a 32-bit program's threads CPUs of their own"
date: 2026-12-12
issue: [373]
tags: [kernel, concurrency, scheduling, kernel32, testing, firefox]
description: "On OTW's bare-metal kernel a 64-bit program's threads were kernel tasks, but a 32-bit program's took turns on one. The restriction came from the first, Unicorn-based runner; on bare metal nothing needed it but four kernel32 calls that read a value and wrote it back."
---

OTW runs Windows programs on its own kernel. Each thread of a 64-bit
program is a kernel task: the scheduler puts it on whichever CPU is free,
and it waits without holding up the others. A 32-bit program got none of
that. All its threads ran on its first thread's task, taking turns: a
thread ran the others from inside its own waits (`WaitForSingleObject`,
`Sleep`, a critical section), so two of them never ran at the same time,
and one that did not wait held up the rest.

That matters for 32-bit Firefox. Its GPU process has a compositor thread
that waits for the render thread (#255), and the render thread's drawing
shared one CPU with every other thread of the process, under the browser's
10-second limit for an IPC reply.

## Where the line was drawn

The runner decided it in one line:

```rust
parallel: x64 && apic::cpu_count() > 1 && env::var("OTW_PARALLEL_THREADS").map_or(true, |v| v != "0"),
```

The `x64 &&` dates from before the bare-metal kernel. OTW's first runner
executed programs in Unicorn on Linux, one emulated CPU per thread, and
Unicorn had to be taught to translate locked instructions as host atomics
(its `xchg` was a plain load and store, see
[the post on that](2026-11-26-unicorn-xchg-not-atomic.md)). That work was
done for 64-bit code, and parallel threads were switched on for 64-bit
programs only. When the bare-metal kernel took over the runner, the line
came along.

On bare metal the CPU runs the program's code itself, so `lock cmpxchg` is
as atomic as on Windows. What else does a thread need of its own? Going
through the runner:

| per thread | how a task has it |
|---|---|
| thread block (`fs:` for 32-bit code, `gs:` for 64-bit) | `task.fs_base`, written to the FS base MSR on every entry to the program, with `fs` reloaded for compatibility mode |
| page tables | `task.cr3` (one per process) |
| callback nesting, exception resume, suspend/exit signals | `PerTask` fields of the runner |
| which thread the subsystem is serving | the worker table, task id to (thread id, thread block) |

All of it was per task already, for both bitnesses: `set_thread_block`
had a 32-bit branch that no worker ever reached. The subsystem's waits,
critical sections, slim reader/writer locks and condition variables already
handle threads on other CPUs, because 64-bit programs use them. The
fast path that answers some calls without the process's lock is 64-bit
only, but it declines a 32-bit call, which then takes the lock as usual.

## What did need changing

32-bit programs call some functions that 64-bit code gets as compiler
intrinsics: `InterlockedIncrement`, `InterlockedDecrement`,
`InterlockedExchange`, `InterlockedExchangeAdd` are KERNEL32 exports on
x86. OTW implemented them as a read and a write:

```rust
"InterlockedIncrement" | "InterlockedDecrement" => {
    let value = memory.read_u32(args[0]).unwrap_or(0) as i32;
    let next = /* value ± 1 */;
    let _ = memory.write_u32(args[0], next as u32);
```

With the process's threads taking turns, that was enough: nothing else ran
between the read and the write. With threads on other CPUs it is a classic
lost update, against the program's own inline `lock xadd` on the same
counter as much as against another thread's call:

```mermaid
sequenceDiagram
    participant A as thread A (CPU 0)<br/>kernel32!InterlockedIncrement
    participant M as counter
    participant B as thread B (CPU 1)<br/>lock inc [counter]
    A->>M: read: 5
    B->>M: lock inc: 6
    A->>M: write 5 + 1 = 6
    Note over M: B's increment is lost (7 expected)
```

They now go through `update_u32`, a compare-exchange loop on the program's
page (the kernel's `AtomicU32` on the physical address, as
`compare_exchange_u32` already did for critical sections), and
`InterlockedCompareExchange`, which OTW did not have for 32-bit programs,
is a single compare-exchange.

## A test program that needs two CPUs

`THREADS32.EXE` is built by a Python script that writes the machine code
and PE headers itself (no cross-compiler). It checks two things:

```mermaid
sequenceDiagram
    participant T1 as first thread
    participant T2 as second thread
    participant W as 4 workers
    T1->>T2: CreateThread
    T1->>T1: flag = 1
    loop up to 2^24 pauses, no system call
        T2-->>T2: spins until flag
        T1-->>T1: spins until answer
    end
    T2->>T1: answer = 1
    T1->>W: CreateThread × 4
    loop 20000 times each
        W->>W: lock inc [counter]
        W->>W: call InterlockedIncrement(&counter)
    end
    T1->>T1: WaitForMultipleObjects, check counter = 160000
```

If the threads take turns, the second thread only starts once the first
one waits, so the first one spins in vain and sets bit 1 of its exit code
(2). A lost increment sets bit 0 (1). Exit code 0 means both held.

## On bare metal

A QEMU/KVM machine with 4 CPUs, the program started from the desktop's Run
dialog. With the change:

```
OTW kernel: running C:\THREADS32.EXE (32-bit, 1 modules, 18503 imports) after 17 ms of loading
OTW kernel: C:\THREADS32.EXE ran 204 ms, 80018 system calls, 6 threads (at 65944 ms)
OTW kernel: THREADS32.EXE exited with 0
```

The same image built with `OTW_PARALLEL_THREADS=0`, which keeps a
process's threads on one task as every 32-bit process was kept before:

```
OTW kernel: C:\THREADS32.EXE ran 467 ms, 80018 system calls, 6 threads (at 66956 ms)
OTW kernel: THREADS32.EXE exited with 2
```

Exit code 2: the first thread spun through all 2^24 rounds (most of the
467 ms) without an answer, because the second thread could only start once
the first one waited. With tasks of their own the answer came at once and
the whole program took 204 ms. (The lost update above was not caught in
the act on the VM: the unit test below forces it, by changing the value
between the call's read and its compare-exchange.)

The first build of the test program had a bug of its own: `CreateThread`'s
arguments pushed in the wrong order, so the new thread's start address
was 0. On bare metal it faulted 24 ms in, while the first thread was
still spinning: by then the second thread already ran on a CPU of its own.
On the headless runner the same bug showed up only once the first thread
had finished spinning and waited.

32-bit Firefox (its program folder copied to `C:\FF`) then started its
main process, GPU process, content and utility processes, all 32-bit with
threads on tasks of their own, and drew its welcome page and the
"Welcome to Firefox" dialog within 100 seconds of the click, with no
fault and no IPC timeout in the log.

## Tests

- `thread_tasks::tests` (run on the host by `tests/baremetal_thread_tasks.rs`):
  a 32-bit process's threads get tasks of their own as a 64-bit one's do;
  on one CPU or with `OTW_PARALLEL_THREADS=0` they take turns.
- `kernel32::tests::interlocked_calls_keep_what_another_cpu_changed_meanwhile`:
  a test memory adds 1 to the value between the call's read and its
  compare-exchange, as another CPU's `lock inc` would; `InterlockedIncrement`
  returns 7 from 5, not 6, and so on for the other three.
- `kernel32::tests::interlocked_compare_exchange_replaces_only_the_value_it_expects`.
- `tests/threads32_vm.rs` runs `THREADS32.EXE` on the headless runner,
  which still keeps a 32-bit process's threads on one emulated CPU: exit
  code 2, the counter right.

## What it teaches

A restriction outlives its reason. `x64 &&` was right for an emulator that
could only make 64-bit locked instructions atomic, and became a guess about
the program on a kernel where the CPU makes every locked instruction
atomic. What actually depended on threads taking turns was not in the
kernel at all, but in four API functions whose implementations had been
correct only because nothing could run between two lines of Rust.
