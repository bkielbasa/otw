---
title: "The hand-off was cheap: a process lock that was simply busy, and the APIC id read that kept it so"
date: 2026-12-03
issue: [102, 82, 93]
description: Firefox's threads waited ~150 us for their process's lock, and the blame went to waking a sleeping waiter. Measured, a wake-up took 10 us; the lock was held 70-85% of the time, ~25 us a hold, and most of a hold went into asking the hypervisor which CPU this was.
tags: [performance, locking, concurrency, scheduling, firefox, profiling, kernel, qemu]
---

OTW runs a Windows program's threads on all CPUs, but its Win32 subsystem
is single-threaded: every call a program makes runs under its process's
lock, taken when a thread leaves program code and given up when it goes
back. Earlier rounds made that lock fair
([Ctrl+L and the process lock](2026-12-01-ctrl-l-and-the-process-lock.md)),
moved disk and network work out from under it, answered a few clock calls
without it, and taught a thread that finds it held to spin for 40 us before
sleeping ([slow work without the lock](2026-12-01-slow-work-without-the-lock.md)).

Firefox's first run was still slow. On a fresh profile it imports about
1,800 intermediate certificates into IndexedDB and reads them back, a few
hundred system calls per certificate. Closing the window while that ran
left the process alive for 50-60 s more (#82, #93). The profile, per ten
seconds, said:

```
[profile] process locks: 270699 taken, waited 160 us on average, 639569 us at most; over 1 ms 2657
[profile] 65536 samples: idle 68.8%, programs 2.5%, kernel 28.7%
```

The machine was two-thirds idle, and the explanation in issue #102 (and in
a comment in the lock's code) was the hand-off: a waiter sleeping on its
condition variable, the scheduler waking it, the waiter getting a CPU back,
"~150-280 us a hand-off". The obvious fix was a faster wake-up path in the
bare-metal scheduler. Before writing one, the kernel was taught to time it.

## The wake-up takes 10 us

Three counters went into the scheduler and the lock (QEMU/KVM, 8 vCPUs on a
Ryzen 7 6800H; every figure is per ten-second profile report):

| what | average |
|---|---|
| `wake(word)` to the woken task running, an idle CPU taking it | 9 us |
| the same, a busy CPU taking it | 11-17 us |
| wake-up interrupt to a halted vCPU leaving `hlt` | 5 us |
| a release waking a sleeping waiter, to that waiter holding the lock's state | 10 us |

So the scheduler was not where 150 us went. One more counter said what
happened next: of 175,117 waiters woken by a release, 136,766 (78%) found
the lock taken again by a thread that had been spinning for it, and slept
again. That looked like the culprit, and the first fix followed it: a woken
waiter that loses becomes the lock's *heir*, and the next release hands the
lock straight to it. The unit tests liked it. Firefox did not: the average
wait went *up*, to 400-3,000 us.

A hand-off order cannot cut waits when the lock is never free. The counter
that was still missing was how much of the time the lock was held at all.

## The lock was busy

Per-lock counts, by process (`[profile] lock of ...`), for Firefox's main
process during the import:

```
lock of firefox.exe (space 0x6b5000): taken 354009, held 69% of the time (22 us a hold); 216917 waited, 172 us on average
lock of firefox.exe (space 0x6b5000): taken 352063, held 83% of the time (22 us a hold); 268155 waited, 133 us on average
```

Held 70-85% of the time, 35,000 times a second. A queue in front of a
server that busy waits, whatever the order it serves in; 150 us is a few
holds' worth of queue. The content processes' locks, by contrast, were
busy 0-9% of the time.

```mermaid
flowchart LR
    A["~35,000 acquisitions/s<br/>x ~25 us each"] --> B["lock held 70-85%<br/>of every second"]
    B --> C["each arrival queues<br/>behind several holds"]
    C --> D["average wait ~150 us<br/>(and 4 in 5 woken waiters<br/>beaten to it)"]
```

So the question became: what fills a 22 us hold? Most of these calls are
trivial. The lock now also kept its holds by what the holder was doing
(the call's name, or "page fault", "timer"), which gave, for one report:

```
held for: (not said) 43652x 1588 ms, WakeByAddressSingle 64096x 1255 ms, WaitOnAddress 36792x 1119 ms,
          PeekMessageW 13566x 343 ms, ReadFile 14799x 308 ms, timeGetTime 15385x 294 ms, ...
          SystemTimeToFileTime 6348x 143 ms, GetSystemTime 6348x 131 ms, ...
```

Two things stand out. Every call costs about 20 us under the lock,
`timeGetTime` included, which reads a clock. And `timeGetTime`,
`GetSystemTime` and `SystemTimeToFileTime` are there at all: they were the
calls the previous round had taken *off* the lock.

## Where a 20 us hold went

A kernel built with `OTW_PROFILE_RIPS=1` samples the instruction pointer of
kernel code at every timer tick, and a linker map (`/MAP:`) turns the
offsets into functions. Summed over two minutes of Firefox, the top kernel
functions apart from the lock's own spinning were:

```
 35  Runner::execute
 29  Serial::write_str
 28  win32::sync::refresh_processes
 27  System::thread_id
 11  NativeMemory::current_thread
  9  NativeMemory::current_tib
  9  sched::switch_to
  7  System::wake
  6  System::untag
  5  System::tag
  5  user::set_entry_stack
  4  PerTask::borrow / borrow_mut, Tagged::drop
```

`thread_id`, `current_thread`, `current_tib`, `tag`, `untag`, `PerTask`,
`set_entry_stack`, `switch_to`: none of them does anything but find the
running task, through `sched::current()`, which starts with *which CPU am
I on*. On this kernel that was:

```rust
pub fn cpu_index() -> usize {
    let id = apic_id();      // read the local APIC's ID register
    (0..count).find(|&i| CPU_IDS[i].load(Relaxed) == id).unwrap_or(usize::MAX)
}
```

Reading the APIC ID is an MSR read in x2APIC mode (an MMIO read in xAPIC
mode). On bare metal that costs tens of cycles. Under KVM without APIC
virtualisation for it, every such read is a VM exit to the hypervisor and
back: a microsecond or two. And a system call asks for the current task
many times: the lock (`std::thread::current()` on acquire, release,
`held()`), the profiler's tags, the per-thread state the runner keeps
(`PerTask`), the call's thread id and TEB. A few dozen microsecond-long
VM exits made the 20 us hold.

```mermaid
sequenceDiagram
    participant T as Firefox thread
    participant K as OTW kernel (lock held)
    participant H as KVM
    T->>K: system call (timeGetTime)
    loop ~10-20 times per call
        K->>H: rdmsr APIC ID (VM exit)
        H-->>K: ~1-2 us later
    end
    K-->>T: result, lock released ~20 us after it was taken
```

The fix keeps each CPU's index in `IA32_TSC_AUX` (as Windows keeps the
processor number there) and reads it with `rdtscp`, which runs in the guest
without an exit. The index is stored plus one, so a CPU that has not set it
yet (0, its value at reset) still finds itself the old way.

The other three:

- **Clock calls through `GetProcAddress`.** The lockless path recognised a
  call by the name it was *imported* under. `timeGetTime` is in none of
  Firefox's import tables (`xul.dll` loads `winmm.dll` late and asks for it);
  a function handed out by `GetProcAddress` reaches OTW through a thunk of
  its own, named `OTW_DYNAMIC!slotN` until resolved. Each import thunk now
  has a byte saying whether it is one of the lockless calls, filled in under
  the lock by its first call from the name it *resolves* to, and read
  without the lock afterwards. Lockless answers went from ~0 to 75,000-89,000
  per ten seconds.
- **`refresh_processes`.** Every wait looked for started programs that had
  ended by going through every synchronisation object the process had made.
  Firefox has thousands of events open. The process objects now have a list
  of their own.
- **The status report.** With `OTW_TRACE_STATUS=1` the desktop logs what
  each program does every ten seconds, kilobytes of it, and it wrote those
  lines to the serial port while holding the program's lock (to read its
  state). Each byte out of a serial port under a hypervisor is a VM exit
  too: the main-process lock was held for tens of milliseconds at a time,
  which is where the 640-740 ms longest waits came from. The lines are now
  built under the lock and written after it (the same change landed in
  parallel with the work on the profiler,
  [the profiler in the input path](2026-12-03-the-profiler-in-the-input-path.md)).

Two more cuts came from the hold counts:

- A thread whose program code was interrupted by the timer, or by a
  wake-up interrupt, took the lock only to check that the process was not
  ending. It now checks that without the lock (an atomic flag set when the
  process ends, and the kernel object table's "terminated" bit).
- `WakeByAddressSingle`/`All` with no thread waiting on the address. A
  waiter is counted in one of 256 buckets by its address before it last
  looks at the address's value; a waker, which changed the value before
  calling, looks at the bucket without the lock and, if it is empty, has
  nobody to wake. Either the waiter sees the new value or the waker sees
  the waiter. (On Windows a wake-up with no waiter is lost, too.)

## After

Same machine, same fresh profile, `OTW_PROFILE=1`, Firefox's main-process
lock while it is busy (averages over the busy ten-second reports):

| | before (2 runs) | after (2 runs) |
|---|---|---|
| acquisitions per 10 s | 270,000-283,000 | 666,000-925,000 |
| held | 70-84% of the time | 41-42% |
| average hold | 25-31 us | 4-6 us |
| average contended wait | 143-163 us | 16-63 us |
| longest wait | 640-740 ms | 20-45 ms (with the status report fixed) |
| clock calls answered without the lock | ~0 | 75,000-89,000 |

Two and a half to three times as much work goes through the lock, and the
lock is free more than half the time. The certificate import itself
followed: about 1,000-1,300 `CreateDirectoryW` per ten seconds in its
writing phase before, about 2,900 after; about 700 `CreateFileW` per ten
seconds while reading the certificates back before, 5,400 after, i.e. from
~70 records a second to several hundred.

## Closing Firefox in the middle of it

The case that started all this (#82, #93): close Firefox with Alt+F4
while its first-run certificate import runs, and wait for the process to
end. A script watched the serial log for the import (a ten-second report
with 300 or more `DeleteFileW`), then pressed Alt+F4 at once or 30 seconds
later. Fresh profile, 8 vCPUs, `OTW_PROFILE=1`; master is the commit before
this work:

| run | closed | Alt+F4 to `firefox.exe exited with 0` |
|---|---|---|
| master b1 | as the import starts | 11 s |
| master b2 | as the import starts | 13 s |
| master b3 | 30 s into the import | **81 s** |
| fixed f1 | as the import starts | 2 s |
| fixed f2 | as the import starts | 3 s |
| fixed f4 | 30 s into the import | **2 s** |

(A fourth fixed run, f3, never started the import within five minutes:
Firefox sat on its welcome page, responsive, and closed in 2 s. The import
is not run on every first start.) No watchdog fired and nothing was left
hanging in any run. The later the close, the more of the import is queued
behind the lock, which is why the baseline's exit time grew from ~12 s to
81 s. While the fixed runs imported, the main process lock was held 23-54%
of the time (4-6 us a hold, 14-39 us average contended wait), against
waits of 110-610 us on master in the same phase. Between 58,000 and 187,000
`WakeByAddressSingle`/`All` calls per ten seconds were answered without the
lock (nobody waiting on the address), with 20,000-54,000 more going the
usual way because a thread was waiting.

One more cost turned up while pinning the profiler with a unit test. A
thread that already holds the lock and takes it again (nested holds are
common: a call that makes another call) saw the lock busy, and spun the
full 40 us spin window waiting *for itself*, counted as a contended wait.
The lock now keeps its holder's thread tag in an atomic, so a nested
acquire goes straight through:

```mermaid
sequenceDiagram
    participant T as thread T (holds the lock)
    participant L as process lock
    Note over T,L: before
    T->>L: acquire (nested)
    L-->>T: busy
    T->>T: spin 40 us, waiting for itself
    T->>L: owner == T, depth + 1
    Note over T,L: after
    T->>L: acquire (nested)
    L-->>T: busy, holder == T
    T->>L: depth + 1
```

## What it teaches

- **Time the thing you are about to fix.** The issue, a code comment and a
  previous round of work all said a hand-off cost 150-280 us. It cost 10.
- **Before tuning who gets a lock next, ask how often it is free.** A lock
  held 80% of the time has queueing waits whatever its hand-off policy; a
  smarter policy that leaves it idle for a few microseconds per hand-off
  (the heir) makes it worse. Utilisation is one counter: the sum of hold
  times over wall time.
- **Under a hypervisor, "cheap" CPU-local reads may not be.** An APIC ID read
  per lookup of the current task was invisible on a laptop and a
  microsecond in a VM, many times per system call. `rdtscp` with
  `IA32_TSC_AUX` (or `rdpid`) is the usual way to ask "which CPU" cheaply;
  Linux uses the same register for the same reason.
- **Diagnostics run under the lock they measure.** The status report that
  showed the problem was, by writing to a serial port inside the lock, one
  of its larger causes.
