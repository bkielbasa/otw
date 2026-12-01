---
title: "4.4 seconds per keystroke: a log window that logged itself, and a lock the desktop always lost"
date: 2026-11-29
issue: [1]
tags: [performance, concurrency, debugging, qt, firefox, directwrite]
description: "How a latency profiler found a Qt log window rendering its own DirectWrite warnings and a desktop starved by an unfair lock, taking typing from 4.4 s to 77 ms."
---

The first issue filed against OTW's bare-metal desktop was a list of
everyday sluggishness: typing in NotepadNext (a Qt 6 editor) took about a
second per character to appear, the shell lagged while Firefox loaded so
that clicks were handled late, and the first click on a new window seemed
to be lost. It was marked as the biggest everyday problem, because every
program was affected.

The approach written into the issue was to measure before fixing: build the
kernel with `OTW_PROFILE=1`, find where the CPUs' time goes, and measure the
time from an interrupt to a program's message queue and from a program's
paint to the screen.

## Building the measuring tool first

Commit 7fa0670 extended the profiler with a `[latency]` report: how long a
keyboard or mouse byte waits from its interrupt to the desktop, how long
input waits in a program's queue before the program takes it, the desktop's
steps and frames, the time from a key to the first frame showing the
program's change, and how many keyboard and mouse bytes were lost because
the desktop did not take them in time. With
`OTW_KERNEL_ENV=OTW_PROFILE_SECONDS=1` it reports every second.

Measured, the numbers were worse than the report: typing in NotepadNext
had a **median of 4.4 s per key**, with a maximum of 9.6 s.

## Finding 1: a feedback loop through the log window

NotepadNext was never at rest: about **15,000 DirectWrite
calls a second while idle**.

Qt 6 asks the DirectWrite factory for `IDWriteFactory2` before drawing each
glyph, and draws glyphs it cannot cache as outlines through
`IDWriteFontFace::GetGlyphRunOutline`. Both were missing in OTW, and each
time Qt logged a warning. NotepadNext shows Qt's warnings in its own log
window. Showing a warning meant laying out its text with DirectWrite and
drawing it, which asked for `IDWriteFactory2` again, which logged another
warning.

```mermaid
flowchart TD
    A["Qt draws a glyph"] --> B["asks the factory for IDWriteFactory2<br/>(or calls GetGlyphRunOutline)"]
    B --> C{"implemented in OTW?"}
    C -- no --> D["Qt logs a warning"]
    D --> E["NotepadNext's log window shows the warning"]
    E --> F["lays out the warning's text with DirectWrite"]
    F --> A
    C -- "yes (after 2cbd581)" --> G["glyph drawn, nothing logged"]
```

So the editor was busy rendering complaints about rendering, forever, and a
typed character waited its turn.

The fix (commit 2cbd581) was to implement what Qt asked for:
`IDWriteFactory1` and `IDWriteFactory2` (their glyph-run analysis; no colour
glyphs, answered with `DWRITE_E_NOCOLOR`; no system font fallback), and
glyph outlines delivered to the program's geometry sink as lines and cubic
Béziers. Typing in NotepadNext went from **4.4 s median to 77 ms**
(maximum 9.6 s to 237 ms).

## Finding 2: the desktop lost every race for a lock

While Firefox started, clicking the Menu button took a median of **2.4 s**
(p90 5 s) to show the menu, while the CPUs were about 60% idle.

OTW's desktop looks at each program's windows under that program's lock.
A busy program's threads release the lock and take it again over and over.
The desktop, woken when the lock was released, found it already taken
again by one of the program's threads and went back to waiting, for up to
2.4 s at a time. A classic unfair-lock starvation, with the compositor as
the victim.

The fix (commit bae8e02): the desktop takes a program's lock *urgently*.
While it waits, no other thread may take the lock, and a release wakes it.

```mermaid
sequenceDiagram
    participant D as Desktop
    participant L as Program's lock
    participant T as Program's threads
    rect rgba(200, 0, 0, 0.08)
    Note over D,T: Before: the desktop loses every race
    T->>L: take
    D->>L: wait
    T->>L: release (wakes the desktop)
    T->>L: take again
    D->>L: finds it taken, waits again
    Note over D: repeated for up to 2.4 s
    end
    rect rgba(0, 160, 0, 0.08)
    Note over D,T: After: the desktop waits urgently
    T->>L: take
    D->>L: wait (urgent)
    T->>L: release (wakes the desktop)
    T-xL: take again: must wait, the desktop is waiting
    D->>L: take
    D->>L: release after looking at the windows
    end
```

Measured the same way, Menu click to menu while Firefox starts: **median
2376 ms before, 82 ms after**.

## Finding 3: an O(pages) query under that same lock

A third cost sat under the same lock: `GetProcessMemoryInfo` walked every page of the
working set and put each into a map to count them. That took a tenth of
a second and more for Firefox, which calls it often, and it ran under the
program's lock: up to **45% of the CPUs' time** while Firefox started, with
the desktop waiting on it. It now counts by ranges, with the same result;
`QueryWorkingSet` still lists the pages (commit f314bbd).

## The rest

- Shell windows (Settings, folder windows) are now stacked and focused like
  normal windows when their title bar is clicked, and taskbar buttons bring
  a program's window back on bare metal.
- Caption, caption-button and scroll-bar tracking loops now end when the
  button is up. This one was found by reading code, not reproduced.
- The "lost first click" was **not reproduced** after the lag fixes. The
  conclusion recorded in the issue is that those clicks were most likely
  handled seconds late, not lost.

Two things were left open: stalls of 100 to 700 ms while Firefox loads its
big DLLs (one long system call holding the program's lock), and raw input
going to whichever thread pumps messages rather than the window's owner.

## What it teaches

- **Measure latency where the user feels it.** CPU profiles alone would
  have shown idle CPUs during the 2.4 s menu delay; the per-stage latency
  report is what exposed the waiting.
- **Missing APIs can cost performance, not just correctness.** A warning
  per glyph, rendered by the program that emitted it, turned two missing
  interfaces into a self-sustaining loop.
- **Fairness matters more than throughput for the UI.** A lock that hands
  itself back to the busy owner is efficient and starves everyone else.
  The thread that draws the screen needs to win.
- **Re-test the "other" symptoms after the big fix.** The lost first click
  disappeared with the lag; recording that, instead of inventing a fix,
  kept the code honest.
