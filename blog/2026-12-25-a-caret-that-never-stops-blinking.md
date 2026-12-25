---
title: "Idle Firefox, busy main thread: a caret that never stopped blinking"
date: 2026-12-25
issue: [2027]
tags: [firefox, user32, performance, debugging]
description: "An idle Firefox woke its main thread every 530 ms because SystemParametersInfo said TRUE for SPI_GETCARETTIMEOUT without writing a value. How per-thread context switches and Firefox's own timer log found it."
---

An idle Firefox on about:blank showed up in OTW's Task Manager with a
steady share of a CPU. The headless runner agreed: its main thread
dispatched Firefox's internal wake-up message (`nsAppShell`'s registered
message, the first one the process registers) about 250 times a second.
That looked like a broken timer or a wait that returned early. It turned
out to be two separate things, and only one of them was a bug.

## First question: what does Windows do?

A wake-up rate means nothing without a baseline, so the first step was
to run the same idle Firefox on Windows (a GitHub Actions Windows Server
2025 runner) and count. Hooking Firefox there would be heavy. The kernel
already counts what we need: `NtQuerySystemInformation(SystemProcessInformation)`
returns, for every thread, its `ContextSwitches` and its CPU time. Two
snapshots some seconds apart give each thread's wake-ups a second (a
context switch onto a thread is a wake-up or a preemption), and sorting
the threads by `CreateTime` makes order 0 the main thread.

| Interval after start (new profile) | Browser CPU | Main thread switches |
| --- | --- | --- |
| 30 to 60 s | 59 to 255 ms/s | 22 to 249 /s |
| 120 to 180 s | 4 ms/s | 0.3 /s |
| 300 to 360 s | 0 to 0.5 ms/s | 0.4 /s |

So the "250 a second" was real Windows behaviour too: a new profile's
first minutes are busy (imports into IndexedDB, module loading, startup
caches). Under an emulator that work simply lasts longer, about three
minutes instead of one. A wake-up rate measured in the first minute was
not measuring idleness.

## Then measure where it should be quiet

Run long enough for the first-run work to end, and OTW's Firefox did
calm down, but not all the way:

```mermaid
xychart-beta
    title "Main thread message waits a second (headless OTW, new profile)"
    x-axis "seconds after start" [0, 30, 60, 90, 120, 150, 180, 210, 240, 270, 300, 330, 360, 390]
    y-axis "waits/s" 0 --> 260
    line [64, 141, 76, 71, 54, 250, 4.6, 2.2, 2.1, 2.0, 2.3, 2.2, 2.0, 2.1]
```

About 2 wake-ups a second for good, five times what Windows showed. The
trace put a rhythm on it: the main thread woke every 532 ms, and the
timer thread re-armed its waitable timer a few times a second.

## Naming a wake-up: Firefox's own timer log

Stack traces at `PostMessageW` only showed the event loop calling itself
(`TaskController::ProcessPendingMTTask` scheduling the next task). What
names the work is Firefox itself: release builds keep `MOZ_LOG`, and the
`TimerFirings` module logs every timer as it fires, with its callback's
name:

```
MOZ_LOG=TimerFirings:4,timestamp MOZ_LOG_FILE=C:\timers.log
```

Idle, on OTW:

```
1.87/s Main Thread | fn timer (SLACK, 530 ms): CaretBlinkCallback
0.04/s Main Thread | fn timer (ONE_LOW, 10000 ms): PresArenaPurge
```

On Windows, with the same log: no `CaretBlinkCallback` at all after
start, and nothing more often than once in 45 s.

## Why the caret blinked for good

Windows stops blinking a caret some seconds after the last input
(Settings, "text cursor"; `HKCU\Control Panel\Desktop\CaretTimeout`).
Firefox follows that: it asks `SystemParametersInfo(SPI_GETCARETTIMEOUT)`
and blinks `timeout / (2 * GetCaretBlinkTime())` times, rounding up. A
timeout of 0 or less means "blink without end":

```cpp
static int32_t GetSystemParam(long flag, int32_t def) {
  DWORD value;
  return ::SystemParametersInfo(flag, 0, &value, 0) ? value : def;
}
...
int32_t timeout = GetSystemParam(SPI_GETCARETTIMEOUT, 5000);
```

Note the uninitialised `value`: Firefox trusts the TRUE. OTW's
`SystemParametersInfo` said TRUE for every action it did not know and
wrote nothing above 0x1000, so Firefox's timeout was whatever the stack
held, and the caret in the focused address bar blinked forever, waking
the main thread (and the timer thread, and the compositor) twice a
second.

```mermaid
sequenceDiagram
    participant FF as Firefox main thread
    participant U as SystemParametersInfo
    participant T as Timer thread
    FF->>U: SPI_GETCARETTIMEOUT, &value (uninitialised)
    U-->>FF: TRUE (nothing written)
    Note over FF: blink count = f(garbage): forever
    loop every 530 ms, idle or not
        T->>FF: CaretBlinkCallback
        FF->>FF: repaint caret, re-arm timer
    end
```

What Windows answers was measured rather than taken from the
documentation: TRUE and 5000 for a GET with uiParam 0; FALSE with
ERROR_INVALID_PARAMETER for any other uiParam, FALSE with ERROR_NOACCESS
without a pointer; and the SET takes the timeout in pvParam itself
(uiParam must be 0), 0 included. OTW now answers the same. After the
fix the log shows ten `CaretBlinkCallback`s in the whole run (five
blinks, on and off), then none; once idle (from 300 s on), the main
thread's waits went from about 2.1 to about 0.8 a second.

## What to take away

- Measure the baseline first. The big number (250 wake-ups a second) was
  Firefox doing first-run work on Windows too; the bug was the small
  residue that never went away.
- `NtQuerySystemInformation(SystemProcessInformation)` gives every
  thread's context switches without a debugger or ETW: two snapshots are
  a cheap wake-up profiler for any Windows program.
- `MOZ_LOG=TimerFirings:4` names every timer Firefox fires, in release
  builds.
- A compatibility layer that returns success for queries it does not
  understand is worse than one that fails: callers like Firefox keep a
  default for the failure and none for a success that wrote nothing.
