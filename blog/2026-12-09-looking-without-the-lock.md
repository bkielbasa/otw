---
title: "Looking without the lock: what the desktop asked VLC 550 times a second, and how little of it needed the lock"
date: 2026-12-09
issue: [270]
tags: [performance, locking, profiling, shell, desktop]
description: "With VLC playing a video, OTW's desktop took vlc.exe's process lock about 2,800 times every 5 seconds, and fewer than one in ten of those holds drew a frame. Counting why showed the rest: a 'did you draw anything?' flag polled once a millisecond, and the pointer's shape looked up three locks at a time. Both now live in atomics the program sets; what's left is one hold a frame."
---

This continues [the post on the desktop's video frame](2026-12-09-the-desktop-and-the-thread-stacks.md)
and [#256's post](2026-12-09-a-callback-without-the-lock.md). Each OTW process
has one big lock. A thread holds it while it runs one of OTW's Win32
functions. The desktop takes it too, *urgently* (ahead of the program's own
threads), whenever it looks at the program's windows. Every one of those
holds makes VLC's threads wait.

## The symptom

VLC 3.0.24 plays a 1080p H.264 clip in a loop on a mini2 VM (8 CPUs, 3 GB,
`OTW_PROFILE=1`). The profiler reports every 5 s which callers held
vlc.exe's lock, how often, and for how long. After #256 merged the desktop's
two composing passes into one, the line for the desktop still read about
**2,800 holds per 5 s**. That's around 550 a second, while the desktop
draws at most 30 frames a second. #256 had removed ~270 holds per 5 s.
Composing, then, was only a small part of the total.

## Counting why

The profiler names every urgent hold `(the desktop)`, so its report can't
say which desktop code took the lock. The first commit adds a reason to each
place in `baremetal/src/desktop.rs` that takes a program's lock (a `look(lock,
why)` in place of `Hold::urgent`). `OTW_PROFILE` then prints one line per
report:

```
OTW kernel: [desktop looks] compose 206, tasks 206, changed 919, pointer 1341, input 0, other 0
```

Means over the steady periods of the baseline run (VLC playing, nobody
touching the mouse):

| why the desktop took vlc.exe's lock | holds / 5 s |
|---|---|
| `pointer`: which program is under the pointer, and the shape it asks for | ~1,350 |
| `changed`: did the program draw anything new? | ~950 |
| `tasks`: the taskbar's buttons | ~210 |
| `compose`: drawing its windows into the frame | ~210 |
| input, other | ~0 |

The frame itself accounted for less than a tenth of the holds.

```mermaid
sequenceDiagram
    participant D as desktop (each 1 ms step)
    participant L as vlc.exe's lock
    Note over D: 33 ms since the last frame
    loop every step until VLC has drawn
        D->>L: try_urgent: read gui.dirty
        L-->>D: false
    end
    loop every 30 ms, and every frame
        D->>L: over_program: top_level_at
        D->>L: program_shape: which program is at x,y
        D->>L: program_shape: its cursor
    end
    D->>L: tasks(): taskbar buttons
    D->>L: compose: the windows
```

**changed.** Once 33 ms have passed since the last frame, the desktop asks
on every step (each millisecond) whether any program drew something new.
It keeps asking until one has. The answer is one `bool`, `gui.dirty`, but
reading it meant taking the lock. #176 had already made that a `try_urgent`
so the desktop never waits for a busy lock. A free lock was still taken,
though, and VLC at 18-30 fps leaves 3 to 20 empty steps between its frames.

**pointer.** Every 30 ms, and again before every frame, the desktop worked
out the pointer's shape. `over_program` took each program's lock to
hit-test its top-level windows. `program_shape` then took them again to
find which program was under the pointer, and once more to read that
program's `SetCursor` handle and `ShowCursor` count. That's three holds per
look, about 270 a second.

**tasks.** The taskbar's buttons (titles, active, flashing, "Not
responding") were read in a separate hold just before composing. The
pointer code also read them on every mouse event.

## The fix

The rule from the issue was to make these reads cheaper without showing
stale or torn state. Two kinds of state were involved, and each needed its
own fix.

**State that changes between frames goes in atomics, as the only copy.**
`GuiState.dirty: bool` and `GuiState.cursor_handle` /
`SharedState.cursor_count` are gone. They now live in a small
`win32::published::Shown` behind an `Arc`, which the program's `GuiState`
holds (`gui.shown`). The desktop keeps a clone of it from `program_started`.
The program's threads set the values as before, still under their lock (45
`gui.dirty = true` became `gui.mark_dirty()`, and `SetCursor`/`ShowCursor`
write the atomics). The desktop reads them with no lock at all. These
atomics are the program's real state, not a copy, so they can't fall
behind: `SetCursor` shows on the very next 1 ms step. Before, the desktop
checked every 30 ms. A `GuiState` that is cloned gets an `Arc` of its own,
so a copy never writes to the desktop's view.

**What depends on the windows is taken in the frame's one hold.** Inside
the hold it already takes to compose a program's windows, the desktop now
also records:

- the taskbar buttons
- a `View` of the program: its top-level window rectangles back to front,
  each with its window region if `SetWindowRgn` gave it one (a shaped
  window is under the pointer only inside its region, as on Windows and as
  `top_level_at` decides), whether it shows a window, and its `Shown`

Between frames, hit testing (`over_program`, which program's pointer
applies) uses these views. They match what the screen shows, because they
come from the same hold that drew it. A window that moves, appears or
disappears marks the program dirty, so the next frame (at most 33 ms later)
draws it and records a new view in the same hold. A program that ends
raises a flag so a frame follows right away. Clicks on taskbar buttons are
also matched against the buttons the last frame drew, which is what the
user clicked on.

```mermaid
flowchart LR
    subgraph program["VLC's threads (under its lock)"]
        P1["draw / move a window<br/>gui.mark_dirty()"]
        P2["SetCursor / ShowCursor"]
    end
    subgraph shown["Arc&lt;Shown&gt; (atomics)"]
        A1[changed]
        A2[cursor handle, count]
    end
    subgraph desktop["the desktop"]
        S["each step: programs_changed()<br/>pointer shape"]
        F["each frame: ONE hold<br/>compose + taskbar + views"]
        V["views: windows' rects<br/>(as the frame drew them)"]
    end
    P1 --> A1
    P2 --> A2
    A1 -- no lock --> S
    A2 -- no lock --> S
    F --> V
    V -- no lock --> S
```

Three things had to stay in order.

- **The pointer shape after a click.** A click can bring another program to
  the front and change the pointer. The desktop used to compute the shape
  *before* drawing the frame, so it would have used the previous frame's
  views. It now computes the shape after composing, from the views that
  frame just recorded, so the frame that shows the new front window also
  shows its pointer.
- **Hung windows and the background.** The background (the desktop picture
  and the shell's windows) used to be repainted whenever the taskbar's text
  changed. That repaint had to happen before composing, because a hung
  window is "washed out" over a copy of the background, and that was why
  the taskbar buttons were read *before* the compose hold. In fact the
  taskbar is painted on the top layer, and the background layer never looks
  at the buttons. `shell::tests::the_background_has_no_taskbar` now pins
  that. So the buttons can be collected during composing and used
  afterwards by the top layer, and the background is no longer repainted
  (tens of milliseconds) every time a title changes.
- **Input still takes the lock.** Delivering a click or a key has to push
  into the program's queue, so `to_program`, `hung_at` and `activate_task`
  still take the lock. They only run on input, not every frame.

## The numbers

Both runs were back to back on an idle mini2, using the same image recipe
and the same clip. "Before" is #256 plus the counting commit. The figures
are means over 10 steady 5 s periods:

| per 5 s | before | after |
|---|---|---|
| desktop's holds of vlc.exe's lock | 2,766 | **307** |
| time the desktop held it | 77 ms | **47 ms** |
| `[desktop looks]` compose / tasks / changed / pointer | 200 / 200 / 1,020 / 1,318 | **291** / 0 / 0 / 0 |
| vlc.exe's lock held, % of the time | 18.4 % | **10.4 %** |
| VLC's frames (from SwapBuffers gaps) | 18.0 fps | **30.1 fps** |
| `GDI32!BitBlt` holds / time | 490 / 84 ms | 653 / 48 ms |

The desktop now takes VLC's lock only to compose: one hold per frame,
about 58 a second, because VLC now draws ~30 frames a second instead of
18. VLC no longer falls behind the clip's 30 fps. Its threads were spending
much of each frame queued behind the desktop's urgent look-ups, and those
look-ups are gone. Its own `BitBlt` calls went up in number (more frames)
but down in total time, since they no longer wait as often. Screenshots
from the two runs show the same desktop: VLC's window in the same place,
the same taskbar button and the same pointer. No aborts in either log.

## What it teaches

- When a lock shows up in a profile, count *why* each hold was taken. The
  hold that looked important (composing the video frame) was the one this
  issue barely needed to touch.
- Polling a flag under a lock costs a hold every time, even with a
  try-lock that never waits. If a flag is all the poller wants, make the
  flag itself the shared state.
- State that is read between frames can come from the frame. The pointer is
  over what the screen shows, so the windows recorded when that screen was
  drawn give the right answer, without a lock and without a second copy
  that the program has to keep up to date.
