---
title: "A minute to close Firefox: a kernel heap that walked its free list on every free"
date: 2026-12-01
issue: [82, 79, 93]
tags: [kernel, memory, performance, profiling, firefox, debugging]
description: "Firefox's process stayed up to a minute after its window closed. Most of that was OTW's kernel freeing its child processes: a first-fit heap with one address-ordered free list made every free walk thousands of blocks."
---

OTW is an operating system written in Rust that boots on bare metal and
runs unmodified Windows programs by reimplementing the Win32 API. Firefox
161 runs on it with its real multi-process architecture: a main process and
six or seven children (web content, a "utility" process for audio decoding,
the RDD media process), all of them OTW processes on OTW's own scheduler.

Closing Firefox's window worked. Firefox's *process* did not end. It stayed
for 30 to 90 seconds, holding its profile lock; starting Firefox again in
that time gave "Firefox is already running, but is not responding". Several
times Firefox's own shutdown watchdog ended it with a breakpoint
(`0x80000003`) and the message "Shutdown hanging at step
AppShutdownConfirmed". This post is about how that minute was taken apart,
and the kernel bug that was most of it.

## Looking for the time

The first guess (from an earlier investigation) was Gecko's main event
loop: after `nsAppStartup::Quit`, `MessageLoop::Quit` only sets a flag, and
the loop actually leaves from `DoIdleWork`, the first time the main thread
finds no event waiting. A main thread kept busy never gets there. That turned
out to be true in some runs, but it was not where most of the time went.

Each experiment was one QEMU session on the build machine: boot the image,
log on, start Firefox from the Start menu, wait 90 s, press Alt+F4, watch
for two minutes. The kernel already had a sampling profiler (`OTW_PROFILE`):
at each timer interrupt a CPU notes whether it is idle, in program code
(where), or in the kernel, and kernel time is attributed to the system call
being served ("`KERNEL32.dll!CreateFileW`") or to a tag like `[lock]`.

The report ten seconds after the window closed looked like this:

```
[profile] 65536 samples: idle 19.5%, programs 0.0%, kernel 80.5%
[profile] kernel: [task 146] 12.6%, [task 161] 12.6%, [task 202] 12.6%,
          [task 1] 12.5%, [task 138] 9.5%, [task 11] 8.0%, ...
```

With 8 CPUs, 12.5% is one whole CPU. Tasks 138, 146, 161 and 202 were the
main threads of Firefox's child processes, which had just been told to
exit; task 1 is the desktop. Five CPUs were busy in the kernel outside any
system call, and the desktop had stopped drawing: one step of its loop took
13.5 s. In that state the main Firefox process, waiting for its children,
made a system call once every twenty seconds.

"Kernel time outside any system call" was all the profiler could say, so it
learned to say more: untagged kernel samples now keep the instruction
pointer as an offset into the kernel image, the kernel is linked with
`/MAP:` so offsets can be looked up, and the report lists task and offset.
The next run said:

```
kernel code: 1@0xbadd0 8.6%, 142@0xa0e60 3.7%, 142@0xa0cb0 3.5%,
             207@0x4e6800 2.9%, 165@0xf710 2.1%, 165@0xf640 2.0%, ...
```

and the map turned the offsets into names: `Heap::alloc` (the desktop),
`drop_glue<Vec<IatEntry>>`, `Arc<SharedPages>::drop_slow`,
`AddressSpace::drop::free_level`. The children were freeing their memory,
and everything else was waiting for the heap.

## The heap

OTW's kernel heap was the simplest correct allocator: one singly linked
list of free blocks in address order, first fit on allocation, and on free
a walk to the block's place in the list so that it can merge with its
neighbours. A few counters in `insert` showed what that cost:

| while Firefox runs | blocks on the free list | blocks passed per free |
|---|---|---|
| normal work | 3,000 | 100 |
| children exiting | 10,000 | 600 - 3,000 |
| main process exiting | 6,600 | 3,236 |

Ending a process frees everything the kernel kept for it at once. For a
Firefox process that is tens of thousands of small blocks (the names of its
18,223 imports, handles, window state) and one 4 KiB page for every 4 KiB of
its memory and page tables, a quarter of a million pages for the main
process. Every one of them walked the list, under the heap's single spin
lock. Freeing the main process took 5.5 s of one CPU; each child took
seconds; and every allocation anywhere in the system queued behind them.

```mermaid
sequenceDiagram
    participant FF as firefox.exe (main)
    participant C as child process
    participant K as OTW kernel (heap lock)
    participant D as desktop
    FF->>C: shut down (IPC)
    C->>K: process ends: free 30,000 blocks and its pages
    loop every free
        K->>K: walk 600-3,000 free blocks to its place
    end
    D->>K: allocate (draw a frame)
    Note over D,K: spins on the heap lock for seconds
    FF->>FF: waits for its children (WaitForSingleObject)
    K-->>FF: child's process handle signalled, seconds later
    FF->>K: main process ends: 250,000 pages, 5.5 s
```

Firefox waits for its children before it ends (the process handles are
signalled only once a process's memory is gone), so the child teardowns were
serial in its shutdown, and the main process's own teardown came after them.

## The fix

The allocator moved into the host-testable library (`otw_vm::kernel::heap`)
and gained lists by size:

- blocks up to 1 KiB (16-byte steps) and pages (4 KiB, aligned to 4 KiB)
  each have a LIFO free list: freeing pushes, allocating pops, no search;
- an empty list is refilled a few KiB at a time from the address-ordered
  list, taking as many blocks as the first free block that fits one holds;
- if the ordered list cannot serve a request, every listed block goes back
  to it: gathered into one list, merge-sorted by address (no allocation
  needed for that), and merged into the ordered list in one pass.

Unit tests pin each behaviour down on host memory: freeing 40,000 small
blocks in the worst order for an address-ordered list leaves that list as
it was; freeing 8,000 pages puts none of them on it; a page freed is the
next one handed out; big requests still get the memory the small lists
hold.

```mermaid
gantt
    title Freeing the main Firefox process's memory after it ends (ms)
    dateFormat x
    axisFormat %S.%L s
    section before
    5,482 ms   :a1, 0, 5482
    section after
    7 to 36 ms :b1, 0, 36
```

After the change a child's memory is freed 3 to 40 ms after it ends, the
main process's 7 to 36 ms after (it was 5.5 s), the desktop no longer
freezes, and in a run where Firefox had nothing left to do it was gone four
seconds after its window closed (before, the same kind of run took 30 to 60
seconds).

## What was left

Not every run ended that quickly. On a fresh profile, Firefox spends its
first minutes caching about 1,800 intermediate certificates from Remote
Settings into IndexedDB, and each record makes and removes a journal file.
OTW's per-call timing (another addition to the status report) showed each
`CreateFileW` on drive C: taking 7-9 ms, most of it the disk being flushed
after every file change. While that import runs the main event loop never
finds itself idle, so it never quits, and Firefox's watchdog ends it after
a minute.

Flushing lazily and keeping decoded directories landed the same day for a
keyboard-latency issue (#79). On top of it `CreateFileW` takes about 2 ms
and the import runs three times faster (57 records a second instead of 20),
but the whole pipeline (store every certificate, then read each back) still
takes longer than Firefox's one-minute watchdog when the window is closed
early in a first run. That is now its own issue (#93).

```mermaid
sequenceDiagram
    participant U as user
    participant M as Firefox main thread
    participant I as IndexedDB / file threads
    participant W as shutdown watchdog
    Note over M,I: first run: 1,800 certificates cached, then read back
    U->>M: Alt+F4
    M->>M: quit requested: leave the loop when idle
    loop about 60 records a second
        I-->>M: request done (an event)
        M->>I: next put / get
    end
    W->>M: 60 s at AppShutdownConfirmed: crash (0x80000003)
```

## What it teaches

- A kernel's teardown path is a workload of its own. "Free everything this
  process had" turns an allocator's O(n) free into O(n^2), and an allocator
  with one lock turns that into a system-wide stall.
- When a profiler says "kernel, somewhere", make it say where. Recording the
  instruction pointer as an image offset and linking with a map file was a
  ten-line change that named the culprit in the next run.
- Firefox's shutdown waits on its children; any slowness in ending a process
  is multiplied by the number of processes and added to the user's wait.
