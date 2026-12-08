---
title: "The rest of the lock: a blit decoded off the lock, a GL frame as a layer, and a C runtime that keeps its state with the heap"
date: 2026-12-08
issue: [212, 213, 214, 232]
tags: [performance, locking, profiling, gdi, opengl, msvcrt, concurrency]
description: "After #202-#204, VLC's process lock on bare-metal OTW was still held about a fifth of the time, mostly by BitBlt decoding Qt's backing store, SwapBuffers copying the GL frame, shader compiles each time the clip looped, and tens of thousands of small C runtime calls. Each now runs without the process's lock, or not at all, and the lock is held 13.9% of the time instead of 18.8%. On the way, a DIB section leak that made Qt give up after a few loops of the clip."
---

The [previous post](2026-12-08-half-the-lock-back.md) brought the process
lock of VLC 3.0.24, playing a 1080p clip on OTW's bare-metal kernel, from
about half the time held to about a fifth. Each OTW process has one big lock
(`BigLock`). A thread holds it while it runs one of OTW's Win32 functions,
and every other thread of the program that makes an API call meanwhile
waits for it. That post ended with a list of what still held the lock. This
one works through that list: Qt's `BitBlt` (#212), the C runtime calls that
keep per-thread or per-process state (#213), and `SwapBuffers` and
`glCompileShader` (#214).

## The setup

The VLC run is the one from the earlier posts: a 1920x1080, 30 frames a
second H.264 clip, played in a loop (`--no-qt-privacy-ask --loop`). The
kernel is built with the lock profiler (`OTW_PROFILE=1`) and the GL frame
trace (`OTW_TRACE_GL_FRAMES=1`). Every 5 seconds the profiler prints, for
each process lock, how much of the time it was held and which calls held
it. Each figure below is the mean over ten steady periods.

Both runs (before and after) are on the same VM as the previous post: QEMU/KVM
on the build machine, 8 virtual CPUs, 3 GB. The before figures are the code
of #202-#204:

| call (before) | calls / 5 s | lock time / 5 s | per call |
|---|---:|---:|---:|
| `BitBlt` | 267 | 341 ms | 1.28 ms |
| `glCompileShader` | 23 | 225 ms | 9.7 ms |
| `SwapBuffers` | 470 | 126 ms | 0.27 ms |

The lock was held 16-23% of the time (mean 18.8%). The C runtime calls of
#213 are no longer among the 16 top holders on this machine, but they were
on a slower one (a 2-3x slower QEMU host, where `realloc`, `getenv`,
`_errno` and `_aligned_malloc`/`_aligned_free` held the lock 74, 54, 48 and
35 ms in each 5 seconds, 20,000 `realloc`s and 23,000 `_errno`s among them).

## BitBlt: decode the rows, then take the lock

Qt draws its window into a backing store, a DIB section as large as the
window, in the program's own memory. To show it, it calls `BitBlt` from a
DC with that section selected to the window's DC. OTW keeps its own copy of
a DIB section's pixels (a `Surface`). So before the blit, it reads the rows
the blit copies out of the program's memory and decodes them into that
copy. #176 cut that down to the rows the blit reads. It still ran with the
lock held, a pixel at a time through `Surface::put`, with a bounds check
and a `match` on the bit depth for each pixel.

That work needs only the program's memory, the same as the texture uploads
in #202. So `BitBlt` now does it in two steps:

```mermaid
sequenceDiagram
    participant Q as Qt GUI thread
    participant L as vlc.exe's lock
    participant D as decoder thread

    Q->>L: BitBlt takes the lock
    Q->>Q: which section, which rows (lock held, a few us)
    Q-->>L: gives it up (slow::rendering)
    par without the lock
        Q->>Q: read_bytes_unlocked: the rows, from the page tables
        Q->>Q: decode them into a buffer of their own
    and
        D->>L: SleepConditionVariableCS, WakeAllConditionVariable: run
    end
    Q->>L: takes it back
    Q->>Q: same section, same bits, same size? copy the rows in
    Q->>Q: the blit itself
```

On the way back the section may have changed: another thread may have
deleted it, or selected a different one. `put_decoded_rows` checks that the
handle still names a section with the same bits address and the same size.
If not, the rows are read again the old way, with the lock. A page that is
not mapped in yet, or a runner that cannot read without the lock (the
headless one), also takes the old way. The decode got faster as well: 24-
and 32-bit rows (the backing store's format) are converted a row at a time,
straight into the surface's row.

`BitBlt` went from 1.28 ms of lock per call to 65 us, and from 341 ms of
the lock in each 5 seconds to 41 ms (while Qt flushed more than twice as
often: 623 calls instead of 267).

## SwapBuffers: a layer instead of a copy

`SwapBuffers` copied the 8 MB GL frame into the top-level window's surface
(in bands on the CPUs since #202), with the lock held. Doing that copy
without the lock is harder than the `BitBlt` decode. The window's surface
is part of the process's state, and three other parties use it at any time:
Qt's GUI thread blits into it, a resize replaces it, and the desktop reads
it on its own CPU to compose the screen. Lending it out while the lock is
free would make each of them wait for it, or skip it.

So the frame no longer goes into the surface. Each top-level window can
have a GL layer (`GlLayer`), with two buffers. `SwapBuffers` takes the
spare buffer out of the layer (with the lock), copies the frame into it
(without the lock), and then, with the lock again, makes it the front
buffer. Nothing else ever touches the spare buffer, so nobody waits for
it. The desktop draws the front buffer over the window's surface when it
composes the screen, and so do screenshots.

```mermaid
flowchart LR
    subgraph before
        F1[GL frame] -->|8 MB copy, lock held| S1[window surface]
        S1 --> C1[desktop composes]
    end
    subgraph after
        F2[GL frame] -->|8 MB copy, lock free| B2[layer: spare buffer]
        B2 -->|swap, lock held| T2[layer: front buffer]
        S2[window surface] --> C2[desktop composes]
        T2 -->|drawn over the surface| C2
    end
```

The layer keeps the old copy semantics. The context's framebuffer is not
exchanged, so a program that draws on top of last frame's picture still
finds it there. Whatever reads the window's pixels (a `GetPixel` or a
`BitBlt` from the window) puts the layer into the surface first, and so
does drawing with GDI on the GL window itself. That way GDI's picture shows
above the GL frame, as on Windows. Only frames of 1024x768 or more take this
path. Small GL windows (the test programs, most games' setup dialogs) are
copied into the surface as before. `SwapBuffers` dropped out of the
profile's top holders.

## glCompileShader: the cost was the trace again

`glCompileShader` held the lock 14 ms a call, 16-30 times in 5 seconds:
VLC builds a new GL context, and compiles the same shaders again, each time
the clip loops. The first fix was the obvious one. Compiled shaders are now
cached by stage and source text, and a source not seen before is compiled
with the lock given up. The next run said 12.4 ms a call, almost no
change.

The cause was the same as in the last post. With `OTW_TRACE_GL_FRAMES` on,
each compile printed its whole shader source, some twenty lines, to the
serial port, at about 3 ms a line, with the lock held. The source is now
printed only the first time it is compiled, and after
`kernel::lock::released`. A compile from the cache prints a one-line
`(compiled before)` note. With the trace off, the cache is what saves the
time: 10 ms of parsing and translating per shader, each time the clip
loops.

## The C runtime keeps its state with the heap

#203 answered `malloc` and `free` without the process's lock. The kernel
handles them on the CPU that trapped, holding only the heap's own lock
(`GuestHeap` is an `Arc<Mutex<…>>` that both the subsystem and the kernel
hold). The calls left over were all of the same kind: they need a little
state of the C runtime's own, and that state lived in the subsystem's
per-process structures:

- `_aligned_malloc` and `_aligned_free` keep a map from the aligned
  address back to the block.
- `_errno` keeps each thread's errno block.
- `getenv` returns a string that stays valid, interned per value.

All three now live next to the heap's blocks, under the heap's lock. The
subsystem uses them there too, so both paths see one map. The kernel's
lock-free path then answers:

| call | without the lock when | otherwise |
|---|---|---|
| `realloc` | shrinking or in place; growing, if both blocks' pages are mapped in (the copy goes through the page tables) | the usual way, nothing done |
| `_aligned_malloc` / `_aligned_free` | the heap has room / the block is one it gave | the usual way |
| `_errno` | the thread (its id read from the TEB's ClientId) has its block | the usual way makes the block |
| `getenv` | the name was asked for before, and the environment has not changed since (`env::set` forgets the answers) | the usual way, which notes its answer |

The rule from #102 still holds: a call that cannot be finished without the
lock does nothing, and goes the usual way. A `realloc` whose new block is
not mapped in yet gives the new block back before it returns `None`. The
unit tests check that the heap's blocks are then exactly as they were.

None of these calls shows up among the lock's top holders any more, on
either machine.

## A leak the speed-up found

The first run of the new code ended early: after eight or nine loops of
the clip, VLC stopped with `[ucrt] abort()` in the log, in every run. The
stack at the `abort` call (the return addresses on it, as module+offset)
went through Qt, statically linked into `libqt_plugin.dll`. The caller of
`abort` was Qt's `qFatal`, called with the message format at
`libqt_plugin.dll+0xd44be8`: `"%s: CreateDIBSection failed."`, from
`createDIB`. Qt has no way on without its backing store.

OTW's `CreateDIBSection` takes the section's bits from the process heap.
`DeleteObject` removed the section from the GDI handle table, and that was
all: the bits stayed allocated. Qt makes a new window-sized section (8 MB
at 1080p) whenever the window it backs changes, and VLC's video window
changes each time the clip loops. Each loop leaked one more. And unlike
`HeapAlloc` or `malloc`, `CreateDIBSection` did not grow a full 64-bit
heap (#157), so once the fixed heap ranges were full it failed (#232).

```mermaid
sequenceDiagram
    participant Qt as Qt (VLC's GUI)
    participant G as OTW GDI
    participant H as process heap
    loop each loop of the clip
        Qt->>G: CreateDIBSection (1920x1080, 32 bpp)
        G->>H: alloc 8 MB
        Qt->>G: DeleteObject (old section)
        Note over G,H: before: handle gone, 8 MB still allocated
        G->>H: after: free 8 MB (unless a DC still has it selected)
    end
    Qt->>G: CreateDIBSection
    G-->>Qt: before: NULL once the heap is full
    Qt->>Qt: qFatal: CreateDIBSection failed, abort()
```

The code before this work leaked in the same way. It did not run out in
150 seconds (28 loops). Turning off either the unlocked `BitBlt` decode or
the shader cache also let the new code run 18 loops without failing, so
the timing decides how the heap fills. The fix does not depend on it:
`DeleteObject` gives a DIB section's bits back to the heap (unless a DC
still has the section selected), and `CreateDIBSection` grows the heap as
`HeapAlloc` does. With the fix the new code ran 29 loops in 150 seconds
without failing.

## The numbers

Mean over ten steady 5-second periods (after the first three), the same VM
for both:

| | before | after |
|---|---:|---:|
| lock held | 18.8% (16-23%) | 13.9% (13-16%) |
| `BitBlt` lock time / 5 s | 341 ms (1.28 ms a call) | 41 ms (65 us a call) |
| `SwapBuffers` lock time / 5 s | 126 ms | not in the top 16 |
| `glCompileShader` lock time / 5 s | 225 ms | not in the top 16 |
| the desktop composing (holding vlc.exe's lock) / 5 s | 115 ms | 214 ms |
| frames a second (mean) | 28.3 | 30.1 |

The desktop now draws the GL layer over the window when it composes the
screen, with the program's lock held, so its share went up by about
100 ms in each 5 seconds. That is the next thing on the list (#219):
the desktop should take what it needs under the lock and draw without it.

## What it teaches

- **Check the cause twice.** The shader cache was right and still did not
  help. The profile kept naming `glCompileShader` after the compile itself
  was gone, because the time was in the trace's output. This is the second
  time a trace line under the lock turned out to be the cost (the first was
  `SwapBuffers` in #202). Any output under the process's lock is now
  suspect.
- **Sometimes the fix is to stop sharing.** Lending the window surface out
  would have meant teaching four parties to wait for it. Giving the GL frame
  a buffer of its own that nobody else touches needs no waiting at all, and
  the desktop draws one more rectangle.
- **A faster program finds older bugs.** The DIB section leak had been
  there all along. The program only ran into it once it went fast enough
  to make and drop sections in a different rhythm. The abort's stack and
  Qt's own fatal message pointed at the call that failed.
- **State moves to the lock that already guards it.** `errno` blocks,
  aligned blocks and `getenv` answers are about the heap, so they now sit
  with the heap and its lock, not with the whole process.
