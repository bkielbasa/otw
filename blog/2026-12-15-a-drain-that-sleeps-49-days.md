---
title: "A drain that sleeps for 49 days: IAudioClock's QPC position on the wrong origin"
date: 2026-12-15
issue: [181]
tags: [audio, debugging, emulation, kernel32, performance, testing]
description: "IAudioClock::GetPosition returns a QPC timestamp that programs subtract from their own QueryPerformanceCounter reading. Hand it from another clock and VLC's delay goes negative, it drops every buffer, and its end-of-stream drain calls Sleep with a negative DWORD."
---

`IAudioClock::GetPosition` returns two numbers: the stream position, and
`pu64QPCPosition`, *the performance counter at the moment the position was
read*, in 100 ns units. Programs use the second one to work out how much
time has passed since then, by subtracting it from their own
`QueryPerformanceCounter` reading. That only works if both readings come
from the same clock with the same origin. Anyone who implements WASAPI
(an emulator, a compatibility layer, a virtual audio driver, a test double)
has to get this right, and when they don't, nothing errors. The arithmetic
just goes quietly wrong in the program.

This post is about what VLC 3 does with a QPC position that is a few
seconds off, and about a frame counter that hid the problem.

## The symptom: 700 frames, one picture

OTW's headless runner has a test that plays a 6-second 1080p H.264 clip in
VLC 3.0.24 for a minute. The issue (#181) said VLC showed *fewer* frames
when OTW shaded the picture on *more* host CPUs, which looked like a
scheduling problem. Measured again on current code (mini2, Zen 3, 16
threads, load average 2 to 7), the effect was gone:

| | `OTW_DRAW_CPUS` 1 | 2 | 4 | 8 |
|---|---|---|---|---|
| swaps in 60 s, threads taking turns | 724 | 719 | 707 | 720 |
| swaps in 60 s, a CPU per thread | 772 | 769 | 767 | 770 |
| median time between swaps | 76 to 78 ms in every run | | | |

Every run gave about 13 swaps a second. A 6-second clip, though, has 180
frames, and 700 is more than that. The test counted `SwapBuffers` calls,
and VLC's video output **shows its last picture again every 80 ms**
(`VOUT_REDISPLAY_DELAY`) whether or not a new one has arrived. To count
pictures, the trace now hashes a sample of each frame's texture uploads
(one texel in 61) and prints the hash with each swap:

```
[gl frames] SwapBuffers 1: ... 0 us since the last; picture 968d993504fafcf8
[gl frames] SwapBuffers 2: ... 58052 us since the last; picture 968d993504fafcf8
[gl frames] SwapBuffers 3: ... 48511 us since the last; picture 968d993504fafcf8
```

Over the whole minute there was **one** distinct picture with threads
taking turns, and four to six with a CPU per thread. The playback also
never finished. Four minutes in, VLC's input thread was still logging
`waiting decoder fifos to empty` ten times a second, for a clip that had
reached `EOF reached` 4.6 seconds after it started.

## Idle, not starved

With every frame late, the obvious suspect was the decoder not getting
enough of the emulated CPU. The host thread that runs the emulated CPU
disagreed: `ps -L` showed it busy for 12 of the first 50 seconds. The
program was mostly *waiting*. A watchdog that prints each thread's last
API calls showed the waits, and one of them stood out:

```
thread 4152:
  OLE32.dll!WASAPI_Clock_GetPosition([8e6280, 459bfd68, 459bfd70]) = 0x0
  OLE32.dll!WASAPI_Clock_GetFrequency([8e6280, 459bfd78]) = 0x0
  OLE32.dll!WASAPI_Clock_Release([8e6280]) = 0x0
  KERNEL32.dll!QueryPerformanceCounter([459bfd80]) = 0x1
  KERNEL32.dll!Sleep([fffff7b9]) off the CPU
```

`Sleep(0xFFFFF7B9)` is 4,294,965,177 ms, about 49.7 days. It is −2119
stored in a DWORD.

## Where the negative number comes from

VLC 3's WASAPI output works out its delay (how long until the last sample
it wrote is heard) roughly like this (`modules/audio_output/wasapi.c`,
`TimeGet`, abridged):

```c
IAudioClock_GetPosition(clock, &pos, &qpcpos);
IAudioClock_GetFrequency(clock, &freq);
lldiv_t w = lldiv(sys->written, sys->rate);
lldiv_t r = lldiv(pos, freq);
*delay = ((w.quot - r.quot) * CLOCK_FREQ)
       + ((w.rem * CLOCK_FREQ) / sys->rate)
       - ((r.rem * CLOCK_FREQ) / freq)
       - ((GetQPC() - qpcpos) / (10000000 / CLOCK_FREQ));
```

The delay is "written minus played", less the time since the position was
read. Its drain at end of stream (`mmdevice.c`, `Flush` with `wait`, abridged)
trusts that number completely:

```c
if (wait)
{   /* Loosy drain emulation */
    mtime_t delay;
    if (SUCCEEDED(TimeGet(aout, &delay)))
        Sleep((delay / (CLOCK_FREQ / 1000)) + 1);
    return;
}
```

On Windows, `GetQPC() - qpcpos` is a few microseconds, and the delay is
never far below zero. In OTW, `QueryPerformanceCounter` counted from the
machine's start (for the headless runner, the first clock reading of the
run). `GetPosition`, however, stamped its QPC position from the audio
mixer's own steady clock, which starts at the first sound, seconds later.
`GetQPC() - qpcpos` was therefore the whole gap between those two origins,
about two seconds, and the delay was about two seconds below zero:

```mermaid
sequenceDiagram
    participant V as VLC (wasapi.c)
    participant C as IAudioClock (OTW)
    participant K as QueryPerformanceCounter (OTW)
    Note over C: stamps from the mixer clock<br/>(origin: first sound)
    Note over K: counts from the machine's start
    V->>C: GetPosition(&pos, &qpcpos)
    C-->>V: pos = played, qpcpos = t on the mixer clock
    V->>K: QueryPerformanceCounter
    K-->>V: t + gap on the machine clock
    Note over V: delay = written - played - gap<br/>about -2.1 s
    alt during playback
        Note over V: audio is 2 s "late": every buffer dropped<br/>("buffer too late (-1436888 us): dropped")
    else drain at EOF
        V->>K: Sleep((DWORD)(-2119 + 1)) = 49 days
    end
```

That one wrong number did three things:

1. **During playback** the audio output looked two seconds behind, so the
   core dropped every buffer as `buffer too late`. Audio is VLC's master
   clock, so the video decoder also saw itself as hopelessly late
   (`more than 5 seconds of late video -> dropping frame (computer too
   slow ?)`), dropped frames and fell further behind.
2. **At end of stream** the audio decoder thread drained by calling
   `Sleep` with the negative delay converted to a DWORD, which never comes
   back in practice. The input thread then waited for that decoder
   forever: `waiting decoder fifos to empty`.
3. **Nothing reported an error.** Every call returned `S_OK`, and the run
   only looked slow.

The fix takes the QPC position from the same clock
`QueryPerformanceCounter` reads. The mixer's clock still drives the
mixer, where only differences between its readings matter. The capture
side (`IAudioCaptureClient::GetBuffer`'s `pu64QPCPosition`) had the same
mistake and got the same fix.

## After the fix

The same test, same host, `OTW_DRAW_CPUS` 1 to 8, both threading modes:
no `Sleep` with a negative delay, `buffer too late` gone (0 in 7 of 8
runs), the input's drain over in about a second (9 to 12 waits instead of
499 per minute), and the playlist ending (`nothing to play`) about six
seconds after the first frame, as it should for a 6-second clip. VLC
still shows only one to four new pictures, because an emulated H.264
decoder is nowhere near 30 frames a second at 1080p. Those pictures are
now honestly late rather than lost to a broken clock, and the test checks
both that the playlist ends and how many distinct pictures it shows.

## What to take from it

- **A timestamp an API hands out is a promise about its time base.**
  `pu64QPCPosition`, `QueryPerformanceCounter`, `GetTickCount` and
  `timeGetTime` are all read against each other by real programs. If one
  of them has its own origin, the error shows up as a constant offset in
  someone else's arithmetic, a long way from where it was made.
- **A negative duration passed to an unsigned sleep is a hang, not an
  error.** VLC's drain assumes the delay is never negative, which is true
  on Windows. A layer that breaks that assumption turns an off-by-seconds
  error into a 49-day sleep.
- **Count what you mean to count.** Players redraw: a swap counter
  measures how often the screen is refreshed, not how many pictures the
  decoder delivered. A cheap content hash per frame was enough to show
  that 700 "frames" were one picture.
- **Look at idle time before blaming CPU starvation.** The issue's theory
  was that the decoder got too little of the CPU. The process was idle 75%
  of the time, and that pointed at a wait, not at the scheduler.
