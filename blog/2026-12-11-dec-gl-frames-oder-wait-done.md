---
title: "Dec[gl frames]oder wait done: a regression that was a torn log line"
date: 2026-12-11
issue: [366, 220]
tags: [testing, debugging, concurrency, msvcrt]
description: "A change to how the runner allocates and counts its locks seemed to make VLC stall: the decoders never finished waiting, no picture was decoded. VLC was fine. One of the runner's own diagnostics had landed in the middle of VLC's log line, which VLC writes a character at a time, and the test looked for the line it cut."
---

The work for #366 (a refused allocation in a nested program ends only that
program on the headless runner) changed two things every program touches:
the runner got a global allocator of its own, and every `Mutex`, `RwLock`
and `Condvar` of the library started counting its holds per host thread.
Then the VLC tests failed on the build host, twice in two runs, and passed
on master run straight after:

- `vlc_plays_a_short_clip_and_reports_a_broken_one`: "no picture was
  decoded";
- `vlc_plays_a_1080p_clip`: "the input never stopped waiting for its
  decoders", with 121 frames shown and the first one after 5 s.

Both read like a stall in the decoder threads, and VLC's decoders are
lock- and allocation-heavy. That was the hypothesis. It was wrong.

## Measuring first

The branch and master were run side by side on the same host, three
passes each, at the same time (so both saw the same load):

| | 1080p frames shown | median gap between frames | "Decoder wait done in" | result |
|---|---|---|---|---|
| with #366, pass 1-3 | 118, 204, 285 | 122, 205, 205 ms | 1840, 1497, 1540 ms | 3 of 3 pass |
| master, pass 1-3 | 171, 198, 173 | 203, 205, 202 ms | 1553, 1443, 1709 ms | 3 of 3 pass |

No difference: the counted locks are a thread-local increment on the way
in and a decrement on the way out, and the allocator only does anything
when the system refuses a block. And the 1080p failure then turned up on a
batch *without* #366 as well.

## Reading the log that failed

The failed run's log had VLC's "Received first picture", its "EOF
reached", the script's quit. What it did not have was the line the test
looks for. In its place:

```
[0000000000ba1ca0] main input debug: Dec[gl frames] draws are whole rectangles in integers
oder wait done in 2646 ms
```

VLC said "Decoder wait done in 2646 ms". Something wrote a line of its
own in the middle.

msvcrt's stderr is unbuffered, and MinGW's `vfprintf` puts VLC's message
out a character at a time through `fputc` (5,000-21,000 calls in 5 s,
#220). With no console, OTW passes each character straight on to the
runner's stderr, and since #220 without even taking the process's lock.
The runner's own diagnostics (`[gl frames]`, `[class]` and `[menu]` with
`OTW_DEBUG_WINDOWS`) go to the same stderr from other host threads, a line
at a time under stderr's lock. Nothing stops one of them from falling
between two of VLC's characters.

```mermaid
sequenceDiagram
    participant In as VLC input thread
    participant Gl as GL thread (OTW host code)
    participant E as runner's stderr
    In->>E: fputc 'D'
    In->>E: fputc 'e'
    In->>E: fputc 'c'
    Note over Gl: first frame drawn
    Gl->>E: "[gl frames] draws are whole rectangles in integers\n"
    In->>E: fputc 'o' ... 'd' ... '\n'
    Note over E: "Dec[gl frames] ..." / "oder wait done"
```

Why always the lines the tests check? Because of when they are written.
"Decoder wait done" and "Received first picture" are logged as the first
picture is ready, which is exactly when the runner logs its one-off
diagnostics about the first draw and the video window it just made.
Another 1080p log from a passing run had `[0000000[gl frames] draws are
whole rectangles in integers`: the same tear, in a line no test looks at.

## The fix

The program's stderr is gathered into whole lines before it reaches the
runner's stderr (`ucrt::StderrLines`, the same line gatherer the
bare-metal kernel uses for its serial log since #159), and each completed
line goes out in one write, under stderr's lock, as a diagnostic does.
Then a diagnostic can only fall between two lines. What is left after the
last line break goes out when the program calls `exit` or `ExitProcess`.

```mermaid
flowchart LR
    F["fputc / _write to fd 2<br/>(a character a call)"] --> G["StderrLines<br/>(bytes until '\n')"]
    G -- "whole line, one write" --> E["runner's stderr"]
    D["[gl frames], [class] ...<br/>(a line a write)"] --> E
```

The unit test `a_program_s_stderr_reaches_the_log_a_whole_line_at_a_time`
writes VLC's line a byte at a time with the diagnostic dropped in after
the 24th byte and checks that both come out whole.

## What it teaches

A test that reads a log is a test of the log as well as of the program.
When two writers share a stream and one writes a character at a time, the
log is not a list of lines but an interleaving, and the timing of a
change that touches nothing near the log is enough to move the tear onto
the line the test checks. Measuring first (same host, same time, side by
side) showed there was no slowdown to look for; reading the failing log
byte by byte showed what there was.
