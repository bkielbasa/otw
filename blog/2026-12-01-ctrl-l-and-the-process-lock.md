---
title: "Ctrl+L, then a URL in the page: a lock that a hundred threads took turns not giving up"
date: 2026-12-01
issue: [79]
description: Firefox acted on Ctrl+L seconds late on OTW, so a URL typed after it went to the page. The pipes were fine; a process lock that waiting threads never won, slow file calls holding it, and a clock counted per process were not.
tags: [performance, locking, concurrency, scheduling, firefox, kernel32, filesystem, profiling]
---

Firefox moves the keyboard focus to its address bar on Ctrl+L. On OTW's
bare-metal desktop, a URL typed right after Ctrl+L went into the web page
instead: the page's `<input>` logged every key of
`file:///C:/TEST.HTM#zz`, and the address bar only got the focus seconds
later. With an eight-second pause after Ctrl+L, the URL landed in the
address bar whole.

The issue was filed as an IPC problem, and it looked like one. In
multi-process Firefox, the parent process does not act on Ctrl+L at once:
a shortcut that a page may want goes to the content process first, and
only when the content process sends it back unconsumed
(`ReplyKeyEvent`) does the parent run the shortcut. Keys typed before that
reply arrives still go to the page.

```mermaid
sequenceDiagram
    participant U as Keyboard
    participant P as Parent (main thread)
    participant C as Content process
    U->>P: Ctrl+L (WM_KEYDOWN)
    P->>C: RealKeyEvent(Ctrl+L) over the pipe
    U->>P: e, x, a, m, ... (40 ms apart)
    P->>C: RealKeyEvent(e), (x), ... focus is still in the page
    C-->>P: ReplyKeyEvent(Ctrl+L): not consumed
    Note over P: runs the shortcut: focus to the address bar
    Note over P,C: before: reply handled 2.3 s after Ctrl+L, every key already in the page<br/>after: 50-260 ms, the rest of the URL lands in the address bar
```

On Windows the round trip takes
milliseconds. On OTW it took seconds, and the suspects were the obvious
ones: the named pipe between the processes, the completion port its
reader waits on, the scheduler.

## Measuring the round trip from inside the page

The test page did the measuring. Its `keydown` handler logged each key
with `performance.now()`, and its `blur` handler logged when the input
lost the focus, which is the moment the parent's Ctrl+L handler moved the
focus to the address bar. The time from `Control` to `BLUR`, read in the
content process's own clock, is the round trip seen from the page:

```
D:Control^@13031 D:l^@13032 D:q@13040 D:w@13050 ... D:p@13144 IBLUR@13187
```

Two things stood out in the first runs. The keys reached the page in a
burst: ten keys typed over 466 ms arrived within 113 ms, so they had been
held somewhere and let go together. And Firefox's window sometimes turned
grey, the desktop's "not responding" look, which OTW shows when a window's
thread has not looked for messages for seconds.

The first run also showed something odd about the clock itself:
`performance.now()` read **-52988** for a key typed into a freshly loaded
page.

## Not the pipes

OTW already had a profiler (`OTW_PROFILE=1`) that measures how long pipe
data and completion packets wait before the reading process takes them.
During the bursts:

```
pipe data: 428 taken, waited 1489 us on average, 425769 us at most
completion packets: 1312 taken, waited 1865 us on average, 362127 us at most
```

Milliseconds on average, with rare outliers: not seconds. And the CPUs
were 87% idle. Something was waiting, not working.

## The lock

OTW runs a program's threads on all CPUs, but its Win32 subsystem is
single-threaded: every system call runs with the process's lock
(`BigLock`), taken when a thread leaves program code and given up when it
goes back. `OTW_TRACE_LONG_WAITS=250` logs every wait of 250 ms or more
for that lock. For Firefox's parent there were 442 of them in one session,
the longest **3.7 s**.

The lock let a thread take it whenever it was free. A thread giving it up
woke one waiter, but the waiter still had to be scheduled onto a CPU,
while the thread that had just given the lock up was already back with its
next system call and took it again. One thread doing this is a nuisance;
Firefox has a hundred threads making system calls one after another
(`WakeByAddressSingle`, `timeGetTime`, `PeekMessageW`, `powf`, file calls),
so a waiting thread could lose the race for seconds. The main thread,
which takes keys from the window and runs the Ctrl+L handler, was one of
the losers: keys piled up, then went to the page in a burst, and the reply
to Ctrl+L was handled after them.

```mermaid
sequenceDiagram
    participant T as Busy thread
    participant L as Process lock
    participant M as Main thread
    M->>L: acquire: held, wait
    T->>L: release (wakes M)
    T->>L: next system call: acquire, free, taken
    Note over M: wakes on a CPU, finds it held, waits again
    T->>L: release, acquire, release, acquire ... (seconds)
    Note over L: after the fix: M has waited 2 ms, so the release hands it the lock
    T->>L: release: handed to M
    L->>M: M runs, T waits its turn
```

OTW had met this before (issue #1): the desktop always lost the same race
for a program's lock, and got an "urgent" path that goes first. The fix
now generalises it. Each waiter waits on its own condition variable, in
arrival order, and a release wakes the one that has waited longest. Once
that thread has waited 2 ms, the release *hands* it the lock: nobody else
may take it until the woken thread arrives. This is the starvation mode of
Go's `sync.Mutex`: barging keeps throughput up while waits are short, and
hand-off bounds them when they are not.

A unit test pins it down: one thread takes the lock, spins 200 µs, gives
it up and takes it again, for up to 3 s; another tries to take it 20
times. With the old lock the second thread waited the full 3 s; now each
wait is well under 100 ms.

## What was holding the lock

With hand-off, no thread starved, but the waits were still long whenever
one call held the lock for long. The profile's kernel time, grouped by
system call, named them: `CreateFileW`, `GetFileAttributesW`,
`DeleteFileW`, `CreateDirectoryW`, most of one CPU's time. Tracing the
file calls (`OTW_TRACE_FILES`) showed why: on its first run Firefox imports
its remote settings into IndexedDB and stores hundreds of small files
(`storage/permanent/chrome/idb/3870112724rsegmnoittet-es.files/1` to
`521`; the directory name is the origin `settings-remote` reversed). Each
file call cost far more than it should, for two reasons:

- **Every lookup decoded every directory on the path, many times.**
  FAT32 lookups walk from the root, and OTW's path translation lists each
  directory on a path to match names whatever their case: for a path a
  dozen folders down, one call decoded dozens of directories. The FAT32
  reader now keeps the directories it has decoded until something is
  written; what is read while a write goes on, or across one, is not kept
  (a generation count, bumped when a write begins and ends).
- **Every write flushed the disk.** Each file made, written, removed or
  renamed asked the NVMe disk to write out its cache, which QEMU turns
  into a write-out of the host's image file, while the program held its
  lock. Windows does not do that either: its lazy writer writes behind.
  The kernel now marks the disk and a task of its own flushes it a second
  after the first unflushed write; turning off or restarting flushes
  everything, as before.

## The clock

The negative `performance.now()` was a separate bug, found on the way.
OTW counted `GetTickCount`, `timeGetTime` and `QueryPerformanceCounter`
from each *process's* start. Windows counts them from the machine's start,
and Firefox relies on that: it stamps input events and vertical blanks
with `TimeStamp::Now()` in one process and reads the stamps in another. A
content process started 53 s after the parent saw the parent's stamps 53 s
in its future. All of these clocks now count from one origin, the
kernel's start, in every process.

Fixing the clock did not change the Ctrl+L round trip by itself: an image
with only the clock fix still sent the whole URL to the page.

## Before and after

The same test on bare metal (QEMU on the build machine, a fresh Firefox
profile, Ctrl+L followed at once by ten keys typed 40 ms apart):

| | waits ≥ 250 ms for the lock | longest | average contended wait | Ctrl+L to the page's blur |
|---|---|---|---|---|
| before | 442 | 3.7 s | not measured | 2.3 s (whole URL in the page) |
| lock hand-off | 294 | 1.0 s | 1.2 ms | ~1.1 s |
| + directory cache, lazy flush | 67 | 0.4 s | 0.3 ms | 50-260 ms (first 0-6 keys in the page) |

Without keys typed after it, Ctrl+L comes back in about 60 ms. What
remains is file calls that still read or write whole files with the lock
held (opening a big file, `MoveFileExW`, up to two seconds each during
Firefox's first run), filed as #89, a name lookup that blocks with the
lock held (#90), and the profiler itself holding each program's lock for
a second while it copies export tables (#91).

## What it teaches

- A per-process "big lock" is only as fair as its hand-off. Without one,
  the thread that just released a lock is always the best placed to take
  it again, and the cost lands on whichever thread the user is waiting
  for.
- The bug report named IPC because that is where the delay showed. The
  pipes were fine; measuring each hop (the page's own timestamps, the
  profiler's pipe and lock waits) moved the search from the pipe to the
  lock to the file system.
- Clocks that programs read are shared state between processes, even when
  they look like per-process counters.
