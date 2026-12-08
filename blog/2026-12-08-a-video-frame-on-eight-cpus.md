---
title: "A video frame on eight CPUs: 102 ms to 14 ms, and the lock that stopped the rest"
date: 2026-12-08
issue: [164, 176, 181]
tags: [opengl, graphics, performance, profiling, kernel, locking]
description: "VLC played a 1080p clip on OTW's bare-metal kernel at 6 frames a second, each frame a 100 ms integer shader on one CPU. Bands of rows on kernel worker tasks, texel reads without the addressing checks, and a SwapBuffers that lends its framebuffer instead of copying it took a frame's GL work from 120 ms to 21 ms. VLC now shows 12 frames a second. The rest of the gap turned out to be the decoder waiting for the process lock, not the drawing."
---

After [#161](2026-12-07-a-video-frame-that-froze-the-desktop.md), a 1080p
video no longer froze OTW's desktop, but it played badly. VLC 3.0.24 on the
bare-metal kernel (QEMU on the build host, 8 CPUs) showed about 6 frames
a second of a 30-frame-a-second clip. Between keyframes it showed a grey
picture with only the moving parts.

## Where a frame went

`OTW_TRACE_GL_FRAMES=1` prints, at each `SwapBuffers`, the time a frame
spent in each kind of GL call. This was the same clip on the kernel before
this work (medians over 40 frames):

| stage | time |
|---|---:|
| `glDrawElements` (VLC's YUV-to-RGB quad, 1920x1080) | 102.6 ms |
| `glTexSubImage2D` (Y, U and V planes) | 8.5 ms |
| `SwapBuffers` | 8.4 ms |
| `glClear` | 1.3 ms |
| between frames | 165.8 ms (6.0 fps) |

The draw was the frame. Since #161 it runs as one integer loop
(`FragmentProgram::fill_rect`): two million pixels, three bilinear samples
each, all on the calling thread. That thread runs without the process
lock while it shades, and the rows don't depend on each other. Seven of
the machine's eight CPUs sat idle.

## Splitting the rectangle

OTW's library runs both in the bare-metal kernel and in the headless
runner on a host OS. So the split went into the library's platform layer:
`platform::parallel::run(parts, job)` calls `job(0)` to `job(parts - 1)`,
each once, and returns when all are done. The calling thread takes parts
too. Helper threads are made once and then wait for work:

- headless, they are host threads (`std::thread`);
- on bare metal, they are kernel tasks, from a new `System::spawn` that
  wraps the scheduler's `sched::spawn`.

Both use the library's own `Mutex` and `Condvar`. On bare metal those are
built on the kernel's `wait_on`/`wake`. So the pool code, and its unit
tests, are the same everywhere.

`fill_rect` cuts the rectangle's rows into bands, about four per CPU and
at least 8 rows. A 1080p frame on 8 CPUs makes 32 bands of 34 rows.
Each band is a disjoint `&mut` slice of the framebuffer, handed out
through a `Mutex<Option<&mut [u32]>>`, so the split needs no `unsafe`.
The job's closure borrows the caller's stack. `run` doesn't return until
no helper holds it any more. That is the one `unsafe` lifetime erasure,
and a unit test pins it: a part that sleeps on a helper still finishes
before `run` returns.

```mermaid
sequenceDiagram
    participant V as VLC vout thread
    participant L as vlc.exe lock
    participant P as parallel pool
    participant H as kernel helper tasks (7)
    participant D as desktop task
    V->>L: glDrawElements: take the draw out of the context
    V->>L: release (slow::rendering)
    V->>P: run(32 bands)
    P-->>H: notify_all (wake a halted CPU per helper)
    par bands on 8 CPUs
        V->>V: band, yield, band...
    and
        H->>H: band, yield, band...
    and
        D->>L: urgent hold between bands
    end
    H-->>P: last band done
    P-->>V: run returns (13.7 ms after it began)
    V->>L: take it again, put the framebuffer back
```

Two kernel details mattered.

**Kernel code isn't pre-empted.** The bare-metal scheduler switches tasks
only when kernel code waits or yields. A program's code is interrupted by
the timer, but a kernel task shading 32 bands would keep its CPU for the
whole frame. The desktop is a task too, and it needs a CPU every few
milliseconds. So a helper calls `yield_now` after each band (about
3 ms of work). If anything else is ready, the desktop included, it runs
then. During playback the desktop's longest gap between steps was 24 ms.

**Waking seven helpers woke one CPU.** `sched::wake(word, all)` made every
waiter ready but sent a wake-up interrupt to only one halted CPU. The rest
found their tasks at their next timer tick, up to a millisecond later, 30
times a second. `wake` now sends one interrupt per task it woke, to as many
halted CPUs as there are.

## The inner loop

On one CPU, the loop itself got cheaper as well:

- **Reads inside the texture skip the addressing mode.** Each sample used
  to go through `texture::address` (clamp, wrap, mirror, border) twice per
  texel, four texels per bilinear sample. Along a row, a sample's
  coordinates move linearly. So `run_within` binary-searches the span of
  pixels whose reads all fall inside the texture. That span reads the
  texel array directly, and only the pixels at the ends go through the
  addressing mode. VLC's chroma planes are half size, so their first and
  last pixel reach past the edge (u = -0.25 at the first pixel); every
  other pixel is in the direct span.
- **A texture as large as the rectangle is read once a pixel.** VLC's Y
  plane is 1920x1080 on a 1920x1080 rectangle: every sample lands exactly
  on a texel centre, and the bilinear weights are all 0. The planes come
  from floats, so the step per pixel is 2^32 plus a rounding error, not
  2^32 exactly. A step or start within 1/1024 texel of a whole texel (over
  the whole row) is snapped to it. That is below what 8-bit filter weights
  can resolve. The sample then reads one texel instead of four. Along an
  axis whose weight is 0 the neighbour is never read, so a 1-row texture
  doesn't read past its edge either.

With the helpers off (`OTW_DRAW_CPUS=1`), these took the draw from
102.6 ms to 59.1 ms.

## Upload and swap

`SwapBuffers` collected a masked copy of the 8 MB framebuffer. Then
`gdi::draw_frame` copied it into a `Surface`, and `gfx::blit` wrote it into
the window pixel by pixel through the raster-operation code. Now:

- `present` lends the framebuffer, taking it out of the context and putting
  it back. The process lock is held throughout, so no draw can begin
  meanwhile.
- `draw_frame` copies rows straight into a colour surface, inside the DC's
  clip region. DXGI's `Present` gets the same path.

The swap went from 8.4 ms to 1.1 ms. Luminance uploads (each plane of a YUV
frame) now map a byte to a texel in one expression, instead of going
through the generic component arranger. The upload went from 8.5 ms to
4.5 ms.

## After

The same clip and the same machine, medians:

| | before | one CPU | 8 CPUs |
|---|---:|---:|---:|
| draw | 102.6 ms | 59.1 ms | 13.7 ms |
| upload | 8.5 ms | 4.4 ms | 4.5 ms |
| swap | 8.4 ms | 1.0 ms | 1.1 ms |
| between frames | 165.8 ms | 137.2 ms | 83-85 ms |
| frames a second | 6.0 | 7.3 | 11.8-12.0 |

Headless, the same draw takes 11.8 ms on the build host. There, though,
VLC showed fewer frames with more shading CPUs: a 195 ms median gap
between frames with `OTW_DRAW_CPUS=1`, and 1,055 ms with 8. The headless
runner gives all of a process's threads one emulated CPU, and since #168
the decoder has that CPU while a frame is being shaded. A shorter draw
gives it back to the video output thread sooner. That is filed as #181. The picture
during playback is now whole: VLC no longer throws compressed frames away
before decoding them.

## Twelve, not thirty

A frame's GL work is now about 21 ms, well inside the 33 ms a 30 fps
clip allows. Yet frames still come only every 83 ms. The video output
thread spends most of each frame waiting for pictures. VLC's decoder says
why: `more than 5 seconds of late video -> dropping frame`.

The profiler (`OTW_PROFILE=1`, 5-second windows) showed a machine
that was mostly idle:

```
[profile] 39935 samples: idle 84.5%, programs 0.8%, kernel 14.7%
[profile] modules: libavcodec_plugin.dll 0.7%, ...
[profile] lock of vlc.exe: taken 90568, held 93% of the time (51 us a hold);
          42073 waited, 1007 us on average; 32148 slept, 23090 woken and beaten to it
```

libavcodec gets less than 1% of the samples. The decoder's threads aren't
decoding. They are queueing for vlc.exe's process lock, which every
`malloc`, `free` and stdio call through OTW's msvcrt takes. Each contended
wait costs about a millisecond. `OTW_TRACE_LONG_WAITS=10` names the
holders behind waits of 10 ms or more. In 62% of them, the holder had just
taken the lock back after the 1 ms sleep of a message wait
(`desktop::pump`, the loop under Qt's `MsgWaitForMultipleObjects`). Most
of the rest were msvcrt calls.

So the drawing is no longer what limits the frame rate. The limit is now
the process lock. That is a different problem, filed as #176: let a
message wait sleep until there is something to wake for, and give
msvcrt's heap a lock of its own.

## What it teaches

- Measure again after each fix. The 100 ms draw hid a decoder that
  couldn't run either. Once the draw was fast, the frame rate doubled,
  not quintupled. The profile showed idle CPUs and a busy lock, not a
  busy decoder.
- On a kernel without pre-emption, parallel work has to give way
  explicitly, or it trades one stall for another. Small parts with a
  yield between them kept the desktop's longest step gap at 24 ms while
  eight CPUs shaded.
- Waking N waiters means waking up to N idle CPUs. A wake that sends one
  interrupt turns a parallel job's start into a tick-long stagger.
