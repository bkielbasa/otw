---
title: "Off the program's lock: the desktop draws the video frame on its own, and a free-range search that got slower with every thread"
date: 2026-12-09
issue: [219, 220]
tags: [performance, locking, profiling, kernel, memory, msvcrt, opengl, concurrency]
description: "OTW's desktop held VLC's process lock for 218 ms of every 5 seconds to draw an 8 MB video frame, and each _beginthreadex took longer than the one before, because the kernel looked for a free stack range by rescanning every range it had ever reserved. The desktop now draws the frame after it lets go of the lock, the search is one pass, and an ended thread's stack goes back: the lock is held 11.6% of the time, down from 14.3%."
---

This post continues the [previous one](2026-12-08-the-rest-of-the-lock.md).
That post took the biggest holders off the process lock of VLC 3.0.24,
which was playing a 1080p clip on OTW's bare-metal kernel. Each OTW
process has one big lock. A thread holds it while it runs one of OTW's
Win32 functions, and any other thread of the program that makes an API
call meanwhile has to wait for it. The previous post ended with two
leftovers:

- The desktop, which composes the screen on its own CPU, holds each
  program's lock while it copies that program's windows into its frame.
  Since #214 it also drew VLC's OpenGL frame (a "GL layer") there, so its
  share of vlc.exe's lock went up from 115 to 214 ms in each 5 seconds
  (#219).
- Some C runtime calls still took the lock: `fputc` thousands of times,
  `_stricmp` thousands of times, and `_beginthreadex` only 13-23 times but
  5-8 ms a call (#220).

## The setup

The setup is the one from the earlier posts: QEMU/KVM on the build
machine, 8 virtual CPUs, 3 GB, the kernel built with the lock profiler
(`OTW_PROFILE=1`) and the GL frame trace, and VLC playing a 6-second
1920x1080, 30 frames a second H.264 clip with `--loop`. Every 5 seconds
the profiler prints how much of the time each process lock was held, and
the 16 calls that held it longest. Each figure below is the mean of ten
steady periods (periods 4 to 13 of the run). The "before" run is the code
of #212-#214 and #232.

| holder (before) | holds / 5 s | lock time / 5 s |
|---|---:|---:|
| `(the desktop)` | 3,062 | 218 ms |
| `msvcrt!_beginthreadex` | 19 | 52 ms (23 to 89 ms) |
| `msvcrt!fputc` | 28,241 | 31 ms |
| `KERNEL32!MultiByteToWideChar` | 4,286 | 26 ms |

The lock was held 14.3% of the time (12-16%).

## The desktop: take the frame, let go, then draw it

The desktop composes the screen about 30 times a second. For each program,
back to front, it takes the program's lock, because the windows' list and
their surfaces belong to the process's state, which the program's threads
change. Then it copies each top-level window's surface into its frame. A
window with a GL layer (VLC's video, #214) then had the layer's front buffer
drawn over it: another 1920x1080 copy, 8 MB, with the lock still held.

Most of that time is spent under the lock but needs nothing the lock
protects. The layer's front buffer is changed only by `SwapBuffers`, and
only by swapping it for the spare buffer. So the front buffer is now an
`Arc<Vec<u32>>`. With the lock held, the desktop takes a `LayerShot` (a
clone of the `Arc`, plus where the layer is and its clip region). It copies
the window's surface except where the layer covers it, since the layer
would paint over those pixels anyway. Once all the programs' locks are
released, it draws each shot.

```mermaid
sequenceDiagram
    participant D as desktop (its CPU)
    participant L as vlc.exe's lock
    participant V as VLC's GL thread

    D->>L: take (urgent)
    D->>D: copy the window's surface around the layer (menu, controls)
    D->>D: shot = layer's front buffer (Arc clone, no copy)
    D->>L: give back
    par
        D->>D: draw the shot (8 MB), under windows in front of it
    and
        V->>L: SwapBuffers takes the lock
        V->>V: spare buffer in, front buffer out
        Note over V: the old front is still the desktop's:<br/>Arc::try_unwrap fails, the next frame makes a new spare
    end
```

There are two details to get right:

- **Z-order.** The layers are drawn after every program has been
  composed, so a layer must not paint over a window that was composed
  after it. The desktop keeps a list of the rectangles it composed, in
  order. Each layer is drawn with the rectangles that came after it
  subtracted from its clip region.
- **The buffer the desktop still holds.** `SwapBuffers` reuses the old
  front buffer as its next spare buffer. If the desktop is drawing it at
  that moment, `Arc::try_unwrap` fails and the next frame gets a new
  buffer. No thread waits for another.

A window shown as not responding is drawn washed out. Its layer is still
drawn under the lock, as before, so that the washing out covers the
layer too.

## `_beginthreadex`: a search that got slower with every thread

`_beginthreadex` is `CreateThread` underneath. VLC calls it about four
times a second while it plays (each loop of the clip starts new decoder
and output threads). It held the lock 2.7 ms a call on average, and the
cost grew during the run: 23 ms in one period, 89 ms a few periods later,
for the same number of calls.

On the bare-metal kernel, `CreateThread` reserves three ranges of the
program's address space: a stack (1 MB by default), a TEB, and a block for
the thread's copies of the modules' TLS data. It finds each range with
`find_free`. This is how `find_free` searched:

```text
start = 0x1000_0000
loop:
    overlapping = every reserved range that intersects [start, start+size)   <- O(n)
    if none: return start
    start = round_up(max end of overlapping, 64 KiB)
```

Each step looked through all `n` reserved ranges again. When the stacks
sit one after another from `0x1000_0000` upward, the search steps over
each of them in turn, so a search costs O(n²). Also, `n` never went down.
When a thread ended, its stack, TEB and TLS block stayed reserved, with
the pages it had touched still mapped. Every thread VLC had ever made
added three ranges, and each `CreateThread` was slower than the one
before.

```mermaid
flowchart LR
    subgraph before["before: n grows, each search is O(n²)"]
        A1[thread ends] --> A2[stack, TEB, TLS stay reserved]
        A2 --> A3[next CreateThread scans all n ranges, again per range stepped over]
    end
    subgraph after["after: n stays small, each search is O(n log n)"]
        B1[thread ends] --> B2[its 3 ranges unreserved and unmapped]
        B2 --> B3[next CreateThread: sort once, step over each range once]
    end
```

There are two fixes:

- `memory::first_free` sorts the ranges once and keeps the highest end
  of each prefix. At each step it finds the ranges that start before the
  candidate's end with a binary search. If the highest end among them is
  past the candidate's start, something is in the way, and the search
  jumps past it. Each range is stepped over at most once. A unit test
  compares it with the old search on random sets of overlapping, nested
  and unaligned ranges, and another runs it over 3,000 back-to-back
  stacks.
- `CreateThread` records the thread's three ranges. When the thread ends,
  the worker that ran it removes them from the reserved list and unmaps
  them, which frees the pages. Windows also frees a thread's stack when
  the thread exits.

The first version of the second fix stopped the kernel as soon as VLC
started its first thread to end: `RefCell already borrowed`. The code was
`if let Some(at) = self.reserved.borrow().iter().position(..) {
self.reserved.borrow_mut().swap_remove(at) }`. The shared borrow in the
`if let` scrutinee is a temporary, and it lives until the end of the
whole `if let` statement, so it was still alive at the `borrow_mut`.
Bare metal has no unwinding, so a single borrow error stops the whole
machine. The fixed code takes one `borrow_mut` and uses it for both the
lookup and the removal.

## `_stricmp` and `fputc`

`_stricmp` now runs as machine code in the program, like `strcmp` since
#203: 53 bytes that fold `A`-`Z` to lower case (the "C" locale, and only
ASCII) and return the difference of the first bytes that differ. A unit
test runs the bytes on the build machine's CPU against strings that probe
the edges: `@` and `` ` `` and `[` and `{` sit next to the letters and are
not folded, `_` sorts below a folded `Z`, and `É` is not `é`.

VLC writes its log to stderr one character per `fputc` call. With no
console, stderr goes to the kernel's log, and the log keeps each
unfinished line in a buffer with its own lock. The C runtime's state for
that is now kept with the heap, like the state for `_errno` and `getenv`
in #213. That state is a note of the one `FILE` whose characters go to the
log unchanged. The subsystem sets the note when, with the lock held, it
writes a character to a stream whose descriptor is 2, where descriptor 2
is still the process's own stderr and is not a console. From then on, the
kernel answers that stream's `fputc` without the lock. A few things clear
the note: closing or reopening a stream or descriptor, `SetStdHandle`, and
`AllocConsole`/`AttachConsole`. After that, the next `fputc` takes the
lock and checks again.

## The numbers

Mean over ten steady 5-second periods, same VM, same clip:

| | before | after |
|---|---:|---:|
| lock held | 14.3% (12-16%) | 11.6% (10-13%) |
| the desktop composing (holding vlc.exe's lock) / 5 s | 218 ms (3,062 holds) | 43 ms (3,072 holds) |
| `_beginthreadex` / 5 s | 52 ms (19 calls, 23-89 ms) | below the top 16 (< 13 ms) |
| `fputc` / 5 s | 31 ms | below the top 16 |
| frames a second | 30.1 | 29.9 |
| loops of the clip, aborts | 29, none | 29, none |

The desktop holds the lock about as often as before, but each hold is
about 14 us instead of 71 us. The time left is the copy of the window's
own surface around the video (Qt's menus and controls) and the checks of
which windows are on the screen. VLC still plays at 30 frames a second,
and it looped the clip 29 times in each run without an abort. The next
holders are `MultiByteToWideChar` (25 ms), `strchr` and `bsearch` (about
18 ms each), and `OutputDebugStringW` (24 ms) (#256).

## What it teaches

- **Look at how the cost changes over time, not only at the mean.** The
  mean of `_beginthreadex` (2.7 ms a call) looked like a slow function.
  The same call costing 23 ms in one period and 89 ms a few periods later
  pointed to state that keeps growing, and from there to a search that
  rescans its whole list.
- **A quadratic loop can hide behind a small n.** `find_free` was fine
  for a program with a few dozen reservations. It became a problem only
  because a long-running program made threads all the time, and because
  a leak made sure the list never shrank.
- **To stop holding a lock, find what the lock actually protects.** The
  desktop needed the lock to learn which frame to show, not to copy it.
  The program only ever swaps that frame for another, so a reference
  count is enough to hand the frame over.
- **Temporaries in `if let` live for the whole statement.** A
  `RefCell::borrow()` in the scrutinee is still alive inside the body.
  The compiler cannot catch this, and on bare metal a run that hits it
  ends there.
