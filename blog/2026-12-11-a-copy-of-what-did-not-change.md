---
title: "A copy of what did not change: the desktop keeps the window surfaces, and takes a program's lock only to learn what moved"
date: 2026-12-11
issue: [277]
tags: [performance, locking, graphics, profiling]
description: "With VLC playing 1080p video, OTW's desktop still copied VLC's window surface into every frame with vlc.exe's lock held. It now keeps its own copy of what each frame shows of a window, copies it again only when the program drew on it, and composes the frame after giving the locks back. The first version won nothing, and the profile's own counters showed why."
---

OTW's desktop composes the screen itself: each frame it walks the running
programs back to front and puts their top-level windows into one big
frame. A window's pixels belong to its program. They live in the program's
GDI state, and that state is guarded by the program's process lock, the one
lock all of the program's threads take to make a Win32 call. So the
desktop takes each program's lock once a frame, as briefly as it can
(#219, #256, #270), and every millisecond it holds the lock is a
millisecond in which none of the program's threads can make a call.

With VLC 3.0.24 playing a 1080p clip in a loop, #270 left one thing in
that hold that did not have to be there. The video itself is a GL layer: a
frame VLC presents goes into a buffer of the window's layer, and the
desktop takes only a reference to it under the lock and draws it after
(#219). But around the layer the desktop still copied VLC's window surface
(its frame, menu bar and controls) from the program's GDI state into the
screen's frame, every frame, with vlc.exe's lock held. The surface under
the layer was skipped, the rest was copied whether or not anything in it
had changed since the last frame.

## Taking the pixels out of the hold

The idea in the issue: let the desktop keep its own copy of each window
surface, copy it again only when the program drew on it, and compose the
frame from the copies after the locks are given back. With the lock the
desktop then only has to learn *whether* the surface changed.

```mermaid
sequenceDiagram
    participant D as desktop
    participant L as vlc.exe's lock
    participant S as VLC's surface
    participant C as desktop's copy
    participant F as frame
    Note over D,F: before: every frame
    D->>L: take
    D->>S: read the surface around the video
    S->>F: copy (lock held)
    D->>L: give back
    D->>F: draw the GL layer
    Note over D,F: after: a frame where VLC drew nothing new
    D->>L: take
    D->>D: drawn count the same: keep the copy
    D->>L: give back
    C->>F: copy (no lock)
    D->>F: draw the GL layer
```

Three pieces make that work.

**A count of changes to the windows' pixels.** OTW already had a flag that
tells the desktop a program has something new to show (`mark_dirty`, read
without the lock since #270). Every path that changes a window surface sets
it, since a missed one would leave the screen stale. That flag now also
bumps a counter, `drawn`, next to it. Two callers were split off:
presenting a GL frame (`present_layer`) and showing another process's
frame for a child window (`show_hosted`). Those change a layer, not the
surface, so they call a new `mark_layer_dirty`, which asks for a frame
without moving the count. Putting a layer's pixels into the surface
(`flatten_layer`, when a program reads its own window back) moves it.

**What composing needs, without the pixels.** `gdi::compose_window` was one
function that read everything under the lock. It is now
`shoot_window`, which takes the look (opaque, layered, glass), the window
region and the layer shot under the lock, and `WindowShot::compose`, which
does the same drawing later from any surface it is given. The old function
is the two together, so every existing test of it still holds, and a new
test checks that composing from the copy gives the same pixels as composing
from the live surface.

**The copies.** `SurfaceCopies` keeps one surface per (program, window). A
copy is made again when the count moved, when the surface's size or format
changed, or when the copy is a second old. The last rule keeps the old
guarantee: a change nobody announced still shows within a second.

## The first measurement said no

Every run is in the same mini2 VM (QEMU/KVM, 3 GB), with the kernel built
with `OTW_PROFILE=1`. VLC plays the clip in a loop, and the profile's
5-second periods are read from a 60-second window once playback has
settled. The figure is the lock profiler's line for vlc.exe:
`(the desktop) N× T ms`, the desktop's holds of the lock and their total
time.

The first version copied the whole surface whenever it was stale, and it
won nothing: about 50-70 ms per 5 s before, about the same after. The new
`[paint]` line, which counts copies, showed why:

```
[paint] windows 154 us (6 us with the programs' locks; surfaces copied 52, kept 148)
```

One frame in four or five still copied. VLC's Qt interface draws with GDI
all the time: the position slider and the time move while it plays (about
750 `BitBlt` calls per 5 s). Each of those frames now copied the *whole*
1920×1080 surface, video area included. Before, the desktop had skipped
that part, because the layer covers it. The copies saved on the quiet
frames were spent on the busy ones.

## Copy only what the frame shows

So a copy holds only what a frame reads: the surface inside its window
region, less what an opaque layer covers (`WindowShot::reads`). The copy
remembers that region (`valid`). If a later frame needs more, it is
stale whatever the count says. That happens when the layer goes away, or
when the window stops responding and is washed out with its surface shown
under the layer.

| | (the desktop) on vlc.exe, per 5 s | holds |
|---|---:|---:|
| before | 44-67 ms (mean 51) | 303-316 |
| after | 30-41 ms (mean 35) | 303-316 |

The desktop holds vlc.exe's lock about a third less. A copy is still
made about one frame in five (`surfaces copied 40, kept 160`), but now of
the controls around the video, not of the picture under it. What remains
of the hold (about 115 µs per frame) is reading what the taskbar and the
pointer need and taking the layer shot, which #270 put in the same hold.
The pixels themselves now go into the frame with no program's lock held.

The cost is memory: the desktop keeps one more copy of each visible
top-level window, at most a screenful each. A copy whose window was not
composed in a frame (gone, hidden, its program ended) is dropped at the
end of that frame.

## Tests

`the_desktop_copies_a_window_surface_again_only_once_it_changed` pins each
behaviour above with a 1100×800 window and a 1024×768 GL child:

- The first frame copies the window and an unchanged one keeps the copy.
- A GL frame and another process's frame ask for a new frame without
  moving the count.
- A `PatBlt` on the window is copied, but not under the layer.
- A washed-out window gets the part under the layer copied.
- Composing from the copy gives the same pixels as composing from the live
  surface.
- A read of the GL window's pixels, which flattens the layer, counts as
  drawing.
- A copy a second old, or of a surface of another size or format, is made
  again, and a window not composed in a frame is forgotten.

## What it teaches

Moving work out of a lock is only half the job: what is left in the lock
has to be small in the cases that actually happen. "The surface did not
change" sounded like the common case for a video player. The profile's
own counters showed that VLC changes its surface constantly, just not
where the video is. The win came from copying the part that is shown, not
from copying less often.
