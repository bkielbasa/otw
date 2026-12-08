---
title: "Asleep with the lock held: VLC's 1080p from 11 to 30 frames a second"
date: 2026-12-08
issue: [176]
tags: [performance, locking, profiling, scheduling, gdi, qt, debugging]
description: "VLC played a 1080p clip at 11 frames a second on bare-metal OTW while its decoder threads queued for the process's lock. The lock's profiler pointed at holds it could not name: Qt's GUI thread idling in GetMessageW was sleeping with the lock held, and each BitBlt of Qt's window read and copied an 8 MB backing store. Fixing both, and how a trace slowed the run it was tracing, brought playback up to the clip's own 30 fps."
---

VLC 3.0.24 plays an H.264 clip (1920x1080, 30 frames a second) on
OTW's bare-metal kernel. It drew with OpenGL, and the picture was right,
but it drew **11 frames a second**. The machine was not busy: the kernel's
sampling profiler said the CPUs were idle 84 to 91% of the time.

Some background on OTW. Each Windows process runs its threads on real
CPUs, and each process has one big lock (`BigLock`) that a thread holds
while it is inside an OTW implementation of a Win32 call. The program's
own code (VLC's decoders) runs without it. Inside the lock, OTW's state
for the process (windows, GDI objects, heaps, the GL context) is just
plain data. That is simple and safe, but it works only while the holds
are short. When one thread sits on the lock, every other thread that
makes any API call, even `malloc`, has to wait.

## What the lock's profiler said

With `OTW_PROFILE=1`, the kernel reports each lock every few seconds:
how often it was taken, what fraction of the time it was held, and which
call held it for how long. On master (no trace switches, VLC started with
`--no-qt-privacy-ask --loop`), a typical report was:

```
lock of vlc.exe: held for: (not said) 11500x 5555 ms, GDI32.dll!BitBlt 199x 1124 ms,
  OPENGL32.dll!glTexSubImage2D 261x 381 ms, msvcrt.dll!_flsbuf 202x 304 ms,
  GDI32.dll!SwapBuffers 87x 280 ms, msvcrt.dll!free 103445x 179 ms, ...
lock of vlc.exe: taken 495834, held 92% of the time (18 us a hold);
  279320 waited, 228 us on average
```

The lock was held 92 to 95% of the time, and most of it was charged to
**"(not said)"**: holds that no API call had named. Each OTW call names
itself (`doing("GDI32.dll!BitBlt")`) when it takes the lock. Two kinds of
hold did not:

- The desktop. It runs on a CPU of its own and takes each program's lock
  as an *urgent* hold (ahead of the program's own threads) to ask
  whether the program drew anything. It did this at every step, and
  when the lock was busy it waited for it.
- The rest of a call after a wait. A call that blocks gives the lock up
  and takes it back when it wakes. The re-taken hold lost the call's
  name.

Naming both (the desktop's holds became `(the desktop)`, and a call
keeps its name across its waits) turned the 5.5 seconds of "(not said)"
into this:

```
held for: USER32.dll!GetMessageW 4495x 3460 ms, GDI32.dll!BitBlt 318x 2257 ms,
  OPENGL32.dll!glTexSubImage2D 309x 553 ms, GDI32.dll!SwapBuffers 104x 388 ms, ...
lock of vlc.exe: taken 471486, held 87% of the time (18 us a hold)
```

Qt's GUI thread, idling in `GetMessageW`, was the lock's biggest
holder: more than the drawing, the texture uploads and the swaps
together.

## GetMessageW slept with the lock held

`GetMessageW` with nothing to fetch loops: it looks at the queues, runs
the timers, and when nothing is there it calls the runner's `pump` to get
host input. On the old Linux desktop, `pump` blocked on X11 events. On
bare metal, the desktop delivers input by itself, so `pump(true)` is just
"sleep a millisecond with the lock released". After it came the idle
sleep:

```rust
memory.pump(true);                      // 1 ms, lock released
if idle && started.elapsed() < 5 ms {
    std::thread::sleep(next_timer.clamp(1, 10) ms);   // lock HELD
}
```

That `sleep` was written for the X11 pump, which could return at once,
so that an idle loop would not spin. On bare metal it meant that Qt's
GUI thread slept up to 10 ms of every 11 **holding the process's lock**.
Every decoder thread that called `malloc`, `free` or
`SleepConditionVariableCS` in that time queued behind a sleeping
thread.

```mermaid
sequenceDiagram
    participant Qt as Qt GUI thread
    participant L as vlc.exe's lock
    participant Dec as decoder thread
    participant D as desktop

    rect rgb(255, 235, 235)
    note over Qt,D: before
    Qt->>L: GetMessageW takes the lock
    Qt->>Qt: queues empty: pump(true), sleeps 1 ms (lock released)
    Qt->>L: takes it back
    Qt->>Qt: sleeps up to 10 ms, lock held
    Dec-->>L: malloc: waits
    D-->>L: urgent "did you draw?": waits too
    Qt->>L: looks again
    Dec->>L: gets the lock at last
    end

    rect rgb(230, 245, 230)
    note over Qt,D: after
    Qt->>L: GetMessageW takes the lock
    Qt->>L: queues empty: parks on KEY_MESSAGES, lock released
    Dec->>L: malloc, free, glTexSubImage2D: run
    D->>L: try_urgent: busy? ask again at the next step
    D-->>Qt: input for vlc.exe: wake(pid, KEY_MESSAGES)
    Qt->>L: takes the lock, fetches the message
    end
```

The fix is a new `GuestMemory::parks_for_messages()`, true for the
bare-metal runner. On it, a `GetMessage` or `MsgWaitForMultipleObjects`
with nothing to do does not pump. It *parks*: it registers interest in
the process's `KEY_MESSAGES` key, releases the lock, and sleeps until it
is woken or the next window timer is due, 10 ms at most. Whatever brings
a message wakes the key: `PostMessage` and `SendMessage` from another
thread, other processes' messages, and now the desktop when it hands a
program keyboard or mouse input. Two smaller changes go with it. The
desktop's "did you draw?" poll uses a new `Hold::try_urgent` that
skips a busy lock instead of queueing ahead of the program's threads.
And the scheduler now wakes a halted CPU when a task that was woken just
before it went to sleep is put back on the ready queue. Before, a lock
handed over in that window waited for the next 1 ms timer tick.

With the GUI thread out of the way, `GetMessageW` dropped out of the
profile, and a new top entry took its place.

## BitBlt: 8 MB a call

```
held for: GDI32.dll!BitBlt 438x 5353 ms, msvcrt.dll!_flsbuf 232x 432 ms, ...
```

That is 12 ms per `BitBlt`. Qt draws its widgets (menus, the controls)
into a backing store, a DIB section as large as the window, and flushes
the parts that changed into the window with `BitBlt`, often only a few
rows. OTW's `blit_dcs` did three things for each call, each one sized
to the whole window rather than the rows copied:

1. It read the entire DIB section out of guest memory (1920 x 1080 x 4
   bytes) and decoded it into the host surface, because the program may
   have written any of its pixels since.
2. It **cloned** the source surface, another 8 MB, since the source
   might be the destination.
3. It copied pixel by pixel through the generic ternary raster-operation
   function, even for `SRCCOPY`.

The fix changes each step. When the source is a different surface from
the destination, only the rows the blit reads are read and decoded
(`sync_in_rows`). The source surface is taken out of its slot and put
back after the blit instead of being cloned. And an unstretched,
unmirrored `SRCCOPY` between colour surfaces copies whole rows with
slice copies. `BitBlt` fell from 12 ms to 1.3 ms a call.

## The numbers

All runs are in the same mini2 VM (QEMU/KVM, 3 GB), VLC playing the
same 1920x1080 30 fps clip in a loop. Times come from
`OTW_TRACE_GL_FRAMES`, which logs the time between `SwapBuffers` calls,
skipping the first 30. The lock profiler was on in every run.

| Build | median frame gap | fps (median) | fps (mean) | lock held |
|---|---|---|---|---|
| master (96cc08b) | 88.5 ms | 11.3 | 9.3 | 92-95% |
| + holds named, `MsgWaitForMultipleObjects` parks, desktop does not queue, scheduler wake | 41.2 ms | 24.3 | 19.1 | 75-87% |
| + `GetMessage` parks | 53.1 ms | 18.8 | 16.8 | 60-79% |
| + BitBlt reads and copies only what it needs | 33.3 ms | **30.0** | **29.2** | 48-57% |

The two middle rows are not a step backwards: they show how much the
intermediate builds varied from run to run. Both were bound by `BitBlt`,
whose cost depended on how much of its window Qt repainted (the time
display, the controls, the mouse). With `GetMessage` parked, the
lock was free more often (60-79% held instead of 75-87%), but `BitBlt`
went from 2.3 s to 5.4 s of the lock's time in a profile period. Only
when `BitBlt` was fixed too did the frame rate reach the clip's.

30 frames a second is the clip's own frame rate, so VLC now keeps up in
real time. The median time to draw a frame (upload, draw, swap) fell
from 20 ms to 11 ms: the GL calls in it each take the lock, and now
wait less for it.

## A trace that slowed the run it traced

One detour is worth telling. The first runs had VLC's first-start
privacy dialog open and `OTW_TRACE_LONG_WAITS` on, and both master and
the fix played at **0.3 frames a second**. The profiler showed a strange
picture: the lock was held almost 0% of the time, yet about 1,200
handoffs a second were followed by 18 ms sleeps.

The long-wait trace was the cause. It printed its line (*"waited N ms for
the lock of vlc.exe"*) inside the lock's internal owner spinlock, while
handing the lock over. A serial-port line takes about 3 ms to print, so
every handoff that printed held up the next handoff long enough to cause
another long wait. That printed another line, and so on: 17,403 lines in
one run. The trace now builds its line under the spinlock and prints it
after the lock is released.

## What it teaches

- **A sleep that was right for one runner is wrong for another.**
  "Don't spin while idle" was correct beside a pump that could return at
  once. Under a pump that already sleeps, it became a sleep with the
  process lock held. The test now pins the behaviour down directly: on
  a memory where `pump` panics, `GetMessage` must still return the
  timer's `WM_TIMER` when it is due.
- **Give every hold a name.** The answer was hidden in "(not said)" for
  as long as the profiler could not say who held the lock.
- **Size work to what the call touches.** A `BitBlt` of four rows
  should cost four rows, not a full-screen copy.
- **Don't print where you hand over a lock.** A diagnostic that slows
  the thing it measures can create the very problem it reports.

Left for later: `BitBlt`, `glTexSubImage2D` and `SwapBuffers` still do
their pixel work under the process's lock (#202), and so do msvcrt's heap,
string and `stdio` calls (#203). Runners other than bare metal still
sleep in `GetMessage` with the lock held (#204).
