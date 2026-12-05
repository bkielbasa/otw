---
title: "Idle, not hung: VLC waited for input that no thread was allowed to play"
date: 2026-12-05
issue: [139]
tags: [testing, concurrency, qt, unicorn, debugging, profiling]
description: "With threads on host threads of their own, VLC showed no window in the headless runner for 15 minutes. Per-thread CPU times and API statistics showed it was not stuck at all: it was waiting for input, and the only thread allowed to play the test's scripted input was blocked waiting for VLC's interface."
---

OTW's headless runner can run a 64-bit program's threads in two ways.
By default they take turns on one emulated CPU. With
`OTW_PARALLEL_THREADS=1`, each gets a Unicorn CPU and a host thread of its
own, as on OTW's bare-metal kernel, where threads always run in parallel.
The second mode was meant as a faster way to reproduce a bare-metal VLC
crash (#137). It did not get that far:

```
otw-vm --run "C:\Program Files\VideoLAN\VLC\vlc.exe"   # OTW_PARALLEL_THREADS=1
OTW_INPUT="t 60; s shot.ppm; q"
```

showed no window in 15 minutes, and the screenshot scripted at 60 seconds
never came. The last lines on stderr were VLC's own (`main playlist:
playlist is empty`). Without the variable, the main window appeared after
about a minute. Hang or extreme slowdown?

## Looking without a debugger

The build machine has no `gdb` or `perf`, and `ptrace` is limited to a
process's own children, so the run was watched from outside: every 30
seconds, `ps -L` listed each host thread with its CPU time and the kernel
function it slept in, while `OTW_STATS=1` had OTW print each thread's API
calls and the time spent in them.

| t | thread | CPU time | waiting in |
|---|---|---|---|
| 30 s | `main t4120` (Qt) | 1 s | `futex_do_wait` |
| 30 s | `otw-vm` (first thread) | 0 s | `futex_do_wait` |
| 120 s | `main t4120` (Qt) | 2 s | `futex_do_wait` |
| 120 s | others | 0 s | `futex_do_wait` |

No thread was burning CPU, so not a slowdown or a livelock. All asleep
looks like a deadlock, but the statistics said otherwise:

```
[stats] main t4120 after 30s: 183833 calls
[stats]   USER32.dll!MsgWaitForMultipleObjectsEx        61 calls     28.26s
[stats]   USER32.dll!DispatchMessageW                 42 calls   288.75ms
[stats]   USER32.dll!CreateWindowExW                   4 calls     2.84ms
[stats] main t4120 after 60s: 183850 calls
[stats]   USER32.dll!MsgWaitForMultipleObjectsEx        64 calls     58.30s
```

Thread 4120, VLC's Qt interface, had made 184,000 calls in the first
seconds (creating its four windows, painting with `BitBlt`) and then spent
the rest of the time in `MsgWaitForMultipleObjectsEx`, Qt's event loop
waiting for messages. VLC had started and was **idle**: a media player
with nothing to play, waiting for the user.

## Who plays the script

The test's user is the `OTW_INPUT` script. A thread plays its next step
when it looks for input: in `GetMessage`'s idle loop, or while it waits in
`MsgWaitForMultipleObjects` (#126). But both places skipped threads on a
CPU of their own (`memory.is_worker()`): such a thread "does not take the
first thread's place", and the script was the first thread's.

VLC's first thread does not look for input at all. It starts the Qt
interface on a thread of its own and waits for it, with no message queue
involved. In the default mode that does not matter: threads off the CPU
are looked at by whoever runs, and the Qt thread's wait feeds the script
when its step is due. In parallel mode, nobody was left to do it:

```mermaid
sequenceDiagram
    participant S as OTW_INPUT script
    participant T1 as first thread (vlc.exe main)
    participant Q as Qt thread (own CPU)
    T1->>Q: start the interface
    T1->>T1: WaitForSingleObject(interface): no messages
    Q->>Q: CreateWindowExW x4, paint
    loop every few ms
        Q->>Q: MsgWaitForMultipleObjectsEx: no message
        Note over Q: before: a worker may not play the script
    end
    Note over S: "t 60" never started, "s" and "q" never reached
    Q->>S: after: due step played from the Qt thread's wait
    S-->>Q: t 60 ... s shot.ppm (window list) ... q
```

Even the first step, `t 60`, needs a thread to play it: the timer it sets
starts only then. Nothing ever started it.

## The fix, and one that was wrong

A thread on a CPU of its own that waits for messages in
`MsgWaitForMultipleObjects` may now play the script's due step too. The
script is process state, taken under the process's lock, so two threads
playing it take turns; a timed step (`t n`) still holds everything after
it until it is due.

The first attempt also let such a thread play the script from
`GetMessage`'s idle loop. That run was worse: every thread sat at zero
CPU, Qt never registered its window classes, and one thread slept in
`hrtimer_nanosleep` instead of a futex: the idle loop's short nap between
looks. Why that loop starved the Qt thread was not chased further; the
`GetMessage` change was taken out again, since the wait path alone is
enough, and the change stays as narrow as the problem.

With the fix, the same run lists `VLC media player` as a visible
top-level window at 60 s, takes the screenshot and ends through the
script's `q`, 61 seconds after it started, as the one-CPU mode does. A
unit test in `win32::sync` waits for messages on a stand-in "worker"
thread and checks that the script's step came from that wait (and that a
step not yet due does not), and `tests/vlc_setup.rs` now runs VLC a second
time with `OTW_PARALLEL_THREADS=1`.

## What it teaches

"No window in 15 minutes" read like a hang, and all threads asleep in
futexes looked like a deadlock. Two cheap measurements, CPU time per
thread and calls per thread, separated *stuck* from *waiting*: a deadlocked
program stops making calls in the middle of its work; this one had
finished its work and was in its event loop. The bug was not in the
program or the emulator but in the test harness's notion of who is allowed
to be the user.
