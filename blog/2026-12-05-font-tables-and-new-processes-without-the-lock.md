---
title: "One font, forty threads waiting: DirectWrite and CreateProcess without the process lock"
date: 2026-12-05
issue: [110, 106]
tags: [performance, locking, concurrency, firefox, directwrite, kernel32, profiling]
description: "After file calls stopped holding Firefox's process lock, the longest waits left were behind DirectWrite's TryGetFontTable, which read and parsed a font file with the lock held and copied a table into the heap on every call, and behind CreateProcess reading the new program's file. Both now take what they need, do the disk work without the lock, and publish the result."
---

OTW's Win32 subsystem is single-threaded per process: every call a program
makes runs with its process's lock held. [An earlier
post](2026-12-01-slow-work-without-the-lock.md) took the disk and the
network out from under that lock for file calls and name lookups, with a
rule: *take* what the work needs, *work* without the lock, *publish* the
result with the lock again. Two holders were left on the list, both found
by the same measurement (Firefox's first run on a fresh profile, a kernel
logging every wait for a process's lock above a threshold):

```
[lock] ...: a thread waited 306 ms for it, held by one that took it at ... (in DWrite.dll!DW_Face_TryGetFontTable)
[lock] ...: a thread waited 341 ms for it, held by one that took it at ... (in ADVAPI32.dll!CreateProcessAsUserW)
```

## TryGetFontTable

`IDWriteFontFace::TryGetFontTable(tag, &data, &size, &context, &exists)`
is how a text shaper gets at a font's raw tables: Firefox's HarfBuzz asks
for `cmap`, `GSUB`, `GPOS`, `hmtx`, `OS/2` and the rest whenever it shapes
text in a face. On Windows the pointer it gets is into the font file,
mapped once; it stays valid until `ReleaseFontTable(context)`, and the
call costs next to nothing.

OTW's version did two expensive things, both with Firefox's lock held:

1. **On a face's first use, it read the whole font file and parsed it**
   (table directory, `cmap` into a hash map, `loca`, `hmtx`): on the
   bare-metal kernel, a read of drive C: plus a parse of a few hundred
   kilobytes to megabytes, ~300 ms.
2. **On every call, it copied the table into a fresh block of the guest
   heap**, and freed it on `ReleaseFontTable`. A `glyf` or `CFF ` table can
   be megabytes, and HarfBuzz asks for the same table again and again.

The font cache itself was already shared by every process (one `FontDb`,
built once) with a mutex of its own; but `file_data` read the file *with
that mutex held*, so a thread of another process asking for any other font
waited for the read as well.

What the waits looked like on master (`OTW_TRACE_LONG_WAITS=50`, Firefox's
first run): 41 waits behind `TryGetFontTable`, 163 to 390 ms, median 324 ms,
all for the lock of Firefox's main process and all within 340 ms of each
other:

```
[lock] Instant(37954368) 0x…9db0: a thread waited 362 ms for it, ... (in DWrite.dll!DW_Face_TryGetFontTable)
[lock] Instant(37964787) 0x…9db0: a thread waited 376 ms for it, ... (in DWrite.dll!DW_Face_TryGetFontTable)
[lock] Instant(37969893) 0x…9db0: a thread waited 380 ms for it, ... (in DWrite.dll!DW_Face_TryGetFontTable)
... 38 more, 3.5 ms apart ...
[lock] Instant(38143577) 0x…9db0: a thread waited 158 ms for it, ... (in ?)
... 30 more ...
```

That is one hold, not 41. The profiler's report for the same ten seconds
says the lock was held in `TryGetFontTable` 154 times for 380 ms in all:
one call read and parsed a face (the first use of a font on Firefox's
welcome page), and every other thread of the process, its main thread,
compositor and font threads among them, queued behind it. The waiters then
come out one at a time, each logging its line over the serial port (with
the lock held: the trace itself makes the 3.5 ms steps), and the 30 waits
"in ?" after them are the tail of the same convoy.

```mermaid
gantt
    title Firefox main process lock, master (one face's first use)
    dateFormat x
    axisFormat %L ms
    section holder
    TryGetFontTable read + parse (lock held) :crit, 0, 380
    section waiters
    main thread waits                         :active, 20, 380
    compositor waits                          :active, 40, 384
    40 more threads wait                      :active, 60, 390
    convoy drains, one log line each          :380, 720
```

### The fix

```mermaid
sequenceDiagram
    participant T as Thread (TryGetFontTable)
    participant L as Process lock
    participant C as Font cache (all processes)
    participant D as Drive C:
    participant H as Process heap
    T->>L: holds it (a system call)
    T->>C: face parsed already?
    alt first use, by any process
        T->>L: give up
        T->>D: read the font file (cache unlocked)
        T->>T: parse tables, cmap, metrics
        T->>C: publish (first parse wins)
        T->>L: take again
    end
    T->>H: table copied already for this file and place?
    alt not yet
        T->>H: copy it once, remember (address, length)
    end
    T-->>T: hand out the same address every time
```

- **Take:** the face's index, under the lock.
- **Work:** `FontDb::face_data` reads and parses the file through
  `slow::blocking`, the same helper the file calls use: a `Send` closure
  that cannot touch the process's `Rc<RefCell<…>>` state, run without the
  lock unless some borrow of that state is held across the call. The
  shared cache's mutex is held only to look up and to insert; two threads
  parsing the same face at once both finish, and the first insertion is
  kept.
- **Publish:** the parsed face goes into the shared cache, so the next
  process that uses the face (every Firefox content process uses the same
  fonts) does no work at all.

The table copy is now made once per process, per font file and place in
it (faces of a TrueType collection share tables), and the same address is
handed out on every later call. `ReleaseFontTable` leaves the copy there:
the guest sees exactly what Windows gives it, a pointer that stays valid,
into bytes that never change.

## CreateProcess

`CreateProcessW` (and `CreateProcessAsUserW`, which Firefox's sandbox uses
to start its content, GPU and utility processes with a restricted token)
did its disk work in the parent's call:

- look for the program in up to five places (`host_path(...).is_file()`
  for each, which on bare metal walks directories on drive C:);
- read the whole executable to see whether it needs elevation (its
  manifest's execution level and version strings: `PeImage::parse` of the
  full file);
- read the whole executable *again* in the launcher, to see whether it is a
  64-bit program (`image_is64`).

firefox.exe is read twice per process start, with Firefox's main process
lock held throughout.

It now runs in three steps like the file calls:

```mermaid
flowchart LR
    A["take (lock)<br/>candidate paths<br/>ask about elevation?<br/>pending token set aside"] --> B["work (no lock)<br/>first candidate that is a file<br/>read it once:<br/>bitness + manifest"]
    B --> C["publish (lock)<br/>token back<br/>elevation decision<br/>sandbox staging<br/>new process, its handles"]
```

The candidates are computed under the lock (they depend on the current
directory and the program's own directory). One read of the file gives both
answers, and the bitness is handed to the launcher in `LaunchOptions`, so
it no longer reads the file a second time. Everything that touches the
process's tables happens after the lock is back, in the same order as
before: the elevation check, the sandbox's staging of jobs and desktop
(keyed by the parent's pid, so it must not be split by a release), the new
process's id, its inherited handles and the process and thread handles
returned in `PROCESS_INFORMATION`.

One piece of state needed care. `CreateProcessAsUserW` passes its token to
the `CreateProcessW` it calls through the process's state
(`pending_token`). With the lock given up in the middle, another thread's
`CreateProcessAsUserW` could set its own token there, and this thread's
child would run as the other thread's token. The token is now taken out of
the shared state before the lock is given up and put back once it is
held again, so each call publishes with its own.

How long this held the lock depends on whether drive C:'s file layer has
firefox.exe at hand: in the session the issue was filed from, 13 of the 15
waits of 250 ms or more were behind `CreateProcessAsUserW` (250 to 341 ms);
in the session measured here on master, the profiler put `CreateProcessW`
at 3 to 5 ms per call and no wait of 50 ms or more was behind it. The
change makes the cost independent of that: the read is not under the lock
in either case.

## Before and after

The same session on master and with the change: QEMU on the build machine
(8 CPUs, 3 GB), a fresh image with Firefox on drive C:, a new account,
Firefox started from the Run dialog (its first run: the welcome pages), then
two new tabs; a kernel built with `OTW_PROFILE=1` and
`OTW_TRACE_LONG_WAITS=50`, so every wait for a process's lock of 50 ms or
more is logged with what the holder was doing.

| | master | with the change |
|---|---|---|
| waits of 50 ms or more, all processes | 122 | 14 |
| ... behind `TryGetFontTable` | 41 (163-390 ms, median 324), plus ~30 "in ?" in the same convoy | 0 |
| ... behind `CreateProcess(AsUser)W` | 0 | 0 |
| `TryGetFontTable`'s hold in the profiler's top holders | 154 calls, 380 ms in one 10 s report | not among them |
| processes started | 11 | 11 |
| longest wait | 390 ms | 215 ms (`LoadLibraryExW`, at start-up) |

What is left: `MapViewOfFileEx` (8 waits, ~120 ms), `K32QueryWorkingSet`
(3, ~100 ms) and one `LoadLibraryExW` at start-up (215 ms), each reading
or walking something big with the lock held. Which fonts Firefox's first
pages use changes from run to run, and so does whether the font burst
happens at all; the issue's own sessions of one build ranged from 49 waits
behind `TryGetFontTable` to none. What the change guarantees does not
depend on the run: no DirectWrite call reads or parses a font file with a
process's lock held (unless the caller is in the middle of using the
process's state, when it keeps the lock as before), and no table is copied
more than once per process.

## What it teaches

- A per-call copy that "only" costs a memcpy is still a cost multiplied by
  how often a library calls it; when the API promises a stable pointer,
  give the same one.
- A cache shared between processes is only as good as what it holds its
  lock across: reading a file with the cache's mutex held turned a
  per-process wait into a system-wide one.
- Moving work out from under a lock moves any state it passes along
  implicitly too: a value parked in shared state for the next call to find
  (`pending_token`) has to travel with the call instead.
- The trace of long waits logs every waiter, so one 300 ms hold shows up
  as dozens of lines; the first line of each burst is the one to read.
