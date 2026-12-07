---
title: "A redraw that starved the decoder: VLC never reached the end of a 1080p clip on one CPU"
date: 2026-12-07
issue: [168, 161]
tags: [opengl, scheduling, concurrency, unicorn, testing, performance]
description: "Headless, VLC showed the first frame of a 1080p clip and then redrew it for ever: no EOF, and the test script never went on. VLC redraws its picture every 80 ms, each draw took 100 ms inside the call, and the hosted runner gives all of a process's threads one CPU. The decoder got what was left. A big draw is now shaded on a host thread of its own while its thread is off the CPU, as in a wait."
---

OTW tests real Windows programs in two places: on its bare-metal kernel in a
VM, and in a *headless runner* (`otw-vm --run`) that runs the program's code
under Unicorn on a Linux build host, with a script (`OTW_INPUT`) standing in
for the user. After [#161](2026-12-07-a-video-frame-that-froze-the-desktop.md)
VLC 3.0.24 played a 1080p H.264 clip on bare metal, slowly. In the headless
runner the same clip never played at all.

## The symptom

The test makes a 6-second 1920x1080 clip with ffmpeg, starts
`vlc.exe -vv clip1080.mp4` with the script `t 60; s shot.ppm; q` (wait 60 s,
take a screenshot, end OTW), and gives it two minutes:

```
vlc_1080: None after 120.06s, first frame after Some(4.0s)
vlc_1080: 938 frames shown
vlc_1080: median draw 102408 us, median time between frames 120799 us
vlc_1080: no EOF yet (#168), ended false
```

938 `SwapBuffers` in two minutes, all of the same picture. VLC's log never
said `Decoder wait done` (the input thread waits for its decoders to have
the first frames before the clock starts), never `EOF reached`, and the
script never got to its `q`: otw-vm had to be killed. A 300 KB clip with
the same VLC played to its end and quit through the script.

## One CPU for all of a process's threads

The headless runner does not give a program's threads host threads of their
own (that is opt-in, `OTW_PARALLEL_THREADS=1`). All of a 64-bit process's
threads take turns on one emulated CPU. A thread comes off it when it
waits (the wait runs the threads that can go on, nested in it), or at its
next API call once it has had its 15 ms slice. Code that makes no call
keeps the CPU.

The draw is one call. VLC's video output thread calls `glDrawElements`
once a frame, and OTW shades 2,073,600 pixels in it: 100 ms on the build
host since #161. For those 100 ms no other thread of VLC runs.

How often does VLC draw? Its video output redisplays the current picture
when no new one is due, every `VOUT_REDISPLAY_DELAY`: 80 ms. With a 100 ms
draw that is back to back. The trace's numbers say it: a draw of 102 ms
every 121 ms, so the video output thread had the CPU 85% of the time,
drawing the same frame again and again. The decoder (libavcodec decoding
1080p H.264 under emulation), the demuxer and the audio output shared the
remaining 15%, and never caught up far enough for the input to read the
file to its end.

```mermaid
sequenceDiagram
    participant V as vout thread
    participant CPU as the process's one CPU
    participant D as decoder / input threads
    Note over V,D: before: the draw holds the CPU
    loop every 80 ms (redisplay)
        V->>CPU: glDrawElements
        Note over V,CPU: shade 2 M pixels, 100 ms
        CPU-->>D: the rest: about 20 ms
    end
    Note over V,D: after: the thread comes off the CPU
    V->>CPU: glDrawElements: start the pass on host thread 2, nap 1 ms
    CPU-->>D: decode, demux, audio (as during a wait)
    V->>CPU: glDrawElements again: not done, nap again
    CPU-->>D: ...
    V->>CPU: glDrawElements again: done, framebuffer back
    V->>CPU: SwapBuffers
```

The script stalled for the same reason. Its timed step (`t 60`) is checked
when VLC's Qt thread looks for messages, and that thread, too, only got the
CPU in the gaps.

## Why giving the lock up did nothing

#161 had already made the draw run without the process's lock, so that on
bare metal the desktop and VLC's other threads (on other CPUs) are not held
up by it. The issue's lead was that the hosted runner never lets that lock
go. True, but beside the point: with every thread of the process on one
CPU, no other thread could have run anyway. The scarce thing headless is
not the lock, it is the CPU. (Binding the hosted lock as bare metal does
was tried during #161 and made VLC hang outright at `Decoder wait`; it is
not needed for this fix.)

## The fix: shade with the thread off the CPU

The draw was already split in three parts for #161: take the framebuffer
and textures out of the context (`begin_pass`), shade (`Pass::run`, which
touches nothing of the process), put them back (`finish`). The middle part
can run anywhere, so in the hosted runner it now runs on a host thread of
its own. The question is what the calling thread does meanwhile.

The first attempt had it do what a wait does when its thread cannot come
off the CPU: run the threads that can go on, *nested* in the call
(`run_ready_threads`), until the shading was done. The clip reached its
end in a release build. In a debug build VLC showed 7 frames in a minute.
A nested thread runs until it waits or comes off the CPU, and a thread
that cannot come off (one inside a window procedure) runs further
threads nested in its own wait. The vout thread, under them all on the
host stack, can only go on when every thread above it has returned. In
that run, after its 7th frame the vout thread never drew again, while
the input sat at `waiting decoder fifos to empty`, which needs the vout
thread to take the last pictures: it was stuck below a thread that
waited, directly or not, for it.

So the thread now comes off the CPU, as a thread that waits for a pipe
does. `slow::start_off_cpu` starts the shading on a host thread, takes
the calling thread off the CPU for a millisecond (`nap_off_cpu`), and the
call returns. The runner saves the thread's registers and will make the
call again. `glDrawElements` made again first asks `resume_off_cpu`:
still shading, and the thread naps again; done, and the framebuffer goes
back into the context and the call returns, the draw complete. Meanwhile
the thread is just a thread off the CPU, and every other thread, the one
under it included, runs as it would during a wait.

It does so only when it helps:

- the draw is big (64K pixels or more, from the triangles' box on the
  screen: `Pass::pixels`); a thread for a small draw costs more than it
  gives;
- the thread can come off the CPU (not the process's first thread, not
  inside a callback); otherwise it shades in the call, as before;
- the threads do not already run on CPUs of their own (bare metal,
  `OTW_PARALLEL_THREADS`), where `rendering` gives the lock up instead;
- nothing of the process's state is borrowed across the call (the same
  rule as for giving the lock up).

## After

The same test on the same host (the run before in a release build, the
one after in the debug build the test suite uses, with VLC's other test
running beside it):

| | before | after |
|---|---:|---:|
| `Decoder wait done` | never | after 2,090 ms |
| `EOF reached` | never in 120 s | yes |
| the script's `q` | never; killed after 120 s | at 60 s; otw-vm exits 0 after 62 s |
| frames shown in the first minute | about 470 (all the first picture) | 662 |
| median time between frames | 121 ms | 76 ms |
| median `glDrawElements` call | 102 ms | 0.17 ms |

The draw call is now short because the shading happens with the thread
off the CPU; a frame still takes about 100 ms to shade on its host
thread. VLC behaves as on a slow machine: `More than 11 late frames,
dropping frame`, pictures `too late to be displayed`, and it reaches
the end of the file.

The real test now asserts `Decoder wait done`, `EOF reached`, and that
the script's `q` ended otw-vm. Unit tests, with no VLC and no emulator,
pin down the rest: a big draw starts on a host thread of its own and
takes its thread off the CPU; the call made again while it runs takes
the thread off again, and once it is done gets the work back, once,
for that thread of that process only; a small draw, threads on CPUs of
their own, a thread that cannot come off the CPU, or a borrowed state
keep it in the call; a thread that cannot come off again waits for its
draw; a panic in the shading comes back to the call; and `Pass::pixels`
says a full-window quad covers the window and a quarter quad a quarter.

Running VLC's two real tests side by side with ffmpeg on the build host
for the first time also showed a test bug: both installed VLC in the same
test process, and the installer reads its drive from the process's
environment, which each test set to its own. One of the two installs
failed with NSIS exit code 2. The installs now take turns.

## What it teaches

- On a cooperative scheduler, "slow work without the lock" is not enough:
  the work must also give the CPU away, or nothing else runs anyway.
- And it must give it away the way a wait does, by leaving the CPU, not
  by running the others on top of itself: a thread nested above you can
  wait for you, and then neither goes on.
- A program's steady-state behaviour can multiply a cost. One 100 ms draw
  a frame looked acceptable; VLC's 80 ms redisplay turned it into 85% of
  the CPU for the same picture.
- Read the gaps as well as the work: a draw of 102 ms every 121 ms says,
  without a profiler, how much the rest of the program got.
