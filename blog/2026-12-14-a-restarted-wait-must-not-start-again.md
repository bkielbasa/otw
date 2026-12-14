---
title: "A restarted wait must not start again: the wake-up lost when a sleep was preempted on its way back in"
date: 2026-12-14
issue: [409]
tags: [concurrency, scheduling, debugging, kernel32, testing]
description: "A condition variable built on a wake-up counter is only right if a sleeper counts from where it first went to sleep. A user-mode scheduler that restarts blocking calls kept that count across the restart, except when it preempted the thread at the restarted call's entry. The wake-up that had woken the thread was then lost, and VLC slept for good about one run in forty."
---

Anyone who writes a scheduler that runs threads on fewer CPUs than they
think they have (green threads, an emulator, a user-mode kernel, a
deterministic test harness) ends up with *restartable* blocking calls: a
thread that has to wait is switched away from in the middle of the call,
and when it may go on, the call is simply made again. Linux has the same
idea in `-ERESTARTSYS` and `restart_block`. The trap is that the call made
again must *continue* the first one, not start a new one. This post is
about a restart that started over in one rare case, and about the evidence
that showed it.

## The symptom: a test that failed one time in forty

OTW runs unmodified Windows programs on its own kernel; its headless
runner runs them under an emulated CPU for tests. One test starts VLC
3.0.24 on a 2-second clip, waits 90 seconds of wall time, and checks VLC's
verbose log for `Received first picture`. About once a week it failed
with "no picture was decoded", sometimes on a loaded machine, once with
the test running alone. Every rerun passed.

The 90 seconds looked like the suspect, so the first step was to measure
it. A loop ran `vlc.exe` exactly as the test does, many copies at once,
with every log line stamped with the milliseconds since start:

| Host | Copies at once | Runs | No picture |
|---|---|---|---|
| mini2 (Zen 3) | 3 | 6 | 0 |
| mini2 | 5 | 100 | 1 |
| mini2 | 8 | 56 | 5 |
| Mac (M5 Pro) | 6-10 | 212 | 4 |

In every good run the first picture came 3 to 9 seconds after start. The
90-second timer was never close. The bad runs had not been slow: they had
stopped. Their logs ended in different places: right after the video
window's `WM_DESTROY`, after `removing module "inhibit"`, or while the Qt
interface was still starting. More load meant more failures, so this
looked like a race and not a timing assumption in the test.

## A snapshot of every wait at the moment the run ends

A hung run gives no error, so the runner was taught to describe itself
when the test script ends it (`OTW_TRACE_LONG_WAITS`). For each thread it
prints what the thread waits for, the code addresses on its stack when it
went to sleep, and for a condition variable two numbers: how many
wake-all calls the variable has had, and the count the sleeper is waiting
to see change. One stuck run on the Mac:

```
thread 4148 is off the CPU waiting for thread 4172's end:
    ... libwinhibit_plugin.dll+0x13ed ...
thread 4172 is off the CPU waiting for wake-up on 0x103164f8
    (wakes { all: 1049 } counted from 1049):
    libvlccore.dll+0xaf3f4 libvlccore.dll+0xb0185 ... libwinhibit_plugin.dll+0x15fb
```

Thread 4148 is VLC's video output thread. It is closing the screensaver
inhibitor: `vlc_cancel` on the inhibitor's thread, then `vlc_join`. The
inhibitor thread (4172) sits in `vlc_cond_wait` and was never woken.

The condition variable address explains how. libvlccore is built to run
on Windows 7, where `WaitOnAddress` does not exist, so it falls back to 32
buckets of its own, each a `CRITICAL_SECTION` followed by a
`CONDITION_VARIABLE`:

```c
static struct wait_addr_bucket {
    CRITICAL_SECTION lock;      /* 0x28 bytes on x64 */
    CONDITION_VARIABLE wait;    /* +0x28 */
} wait_addr_buckets[32];        /* 0x30 apart */
```

The waits listed were at 0x...318, 0x...4c8, 0x...588, 0x...648 and so
on: all 0x30 apart, all at +0x28 in a bucket. The waiter takes the
bucket's lock, reads the watched word, and if it still has the old value
calls `SleepConditionVariableCS`. The waker changes the word, takes and
drops the bucket's lock, and calls `WakeAllConditionVariable`. That
protocol is correct. A lost wake-up had to be in OTW's condition variable.

## The counter, and what the restart has to keep

OTW implements condition variables with a counter per variable:
`WakeAllConditionVariable` adds one, and a sleeper records the counter
when it starts sleeping and wakes when it differs. There is no list of
sleepers, so there is nothing to miss, provided the sleeper reads the
counter **once**, when it first goes to sleep.

The restart is the delicate part. A thread that sleeps is taken off the
CPU and its `SleepConditionVariableCS` is made again when the scheduler
lets it run. When the scheduler sees the counter change, it moves the
thread's recorded wait to a `resumed` table and runs the thread. The call
made again finds its old wait there and keeps the old count, so the
change it was woken for still counts.

The `[wait]` snapshot by itself could not say which half failed. A small
ring of the last events on each condition variable did:

```
0x10316318: wake (all): all 4
0x10316318: thread 4112 SleepConditionVariableCS step Some(SLEEPING)   (2 ms later)
0x10316318: thread 4112 off the CPU sleeping
...
thread 4112 waits for wake-up on 0x10316318 (wakes { all: 4 } counted from 4)
```

The wake-up came, the thread was put back on the CPU, made its call
again, and went back to sleep counting from **4**. It had first gone to
sleep counting from 3. Its old wait had been forgotten between the
scheduler resuming it and the call being made again.

## Preempted on the way back in

Only one thing runs between those two points. A 64-bit program's threads
take turns on one emulated CPU, and to keep one thread from holding it,
every API call first asks whether the running thread's 15 ms time slice is
up. If it is, the thread is switched away from *before* the call does
anything, and the call is made again later. The slice is measured for the
process, not the thread, so a thread that has just been resumed often
finds it already used up, the more so on a busy host.

So the restarted sleep was itself preempted at its entry. The scheduler
then dropped the `resumed` entry, because the thread had "run" and was no
longer waiting. Because the call had been preempted, the thread was in no
wait at all and could run at once. When it did, the call was made a third
time. It found no earlier wait to continue, read the counter afresh, and
the wake-all that had woken it was lost:

```mermaid
sequenceDiagram
    participant W as waiter (inhibit thread)
    participant S as OTW scheduler
    participant K as waker (vout thread)
    W->>S: SleepConditionVariableCS: counts from 3, off the CPU
    K->>S: WakeAllConditionVariable: counter 3 -> 4
    S->>S: counter changed: wait moved to "resumed"
    S->>W: run (call is made again)
    W->>S: API entry: slice up? yes (process-wide, 15 ms)
    S->>S: preempted before the call; "resumed" dropped
    S->>W: run again (no wait recorded: always ready)
    W->>S: SleepConditionVariableCS again: no earlier wait, counts from 4
    Note over W: sleeps until a wake-all that never comes
    K->>S: vlc_join(inhibit thread): waits for ever
```

The same thing can happen to any restartable wait: a timed wait that is
preempted there starts its whole timeout again. The condition variable is
where it shows, because a broadcast happens once.

## The fix and the test

A thread put back on the CPU out of a wait is now not preempted at its
next API call, which is the call it makes again. The scheduler marks the
thread as it resumes it; the preemption check clears the mark and lets
that one call through. The call finds its old wait, keeps its count, and
the thread can be preempted as usual at its next call.

A unit test reproduces the sequence without VLC or an emulated CPU. It
uses the runner's fake thread switcher. Thread 2 sleeps on a condition
variable and comes off the CPU. Thread 1 wakes it, with the slice already
over. The scheduler runs thread 2, whose "call" first asks the preemption
check, as the real dispatcher does, and then makes
`SleepConditionVariableCS` again. Before the fix thread 2 was preempted
and later slept again. Now the call returns TRUE with the section taken
back:

```rust
wake(&ctx, cv, true);
ctx.shared.borrow_mut().sync.slice_start = Some(Instant::now() - time_slice() * 2);
assert!(run_ready_threads(&ctx, &mut threads));
assert_eq!(threads.read_u32(0x80), Some(0x101), "the call made again saw the wake-up");
```

With the fix, the same stress loop ran 120 times with eight copies at once
on mini2 (5 of 56 had hung before) and 200 times with ten at once on the
Mac (4 of 212 before). Every run showed its first picture, within
3 to 9 seconds.

## What it teaches

- **A restarted blocking call is a continuation.** Whatever it recorded
  when it first blocked (the count it waits to change, its deadline,
  how far it got) has to survive until the restart has actually run. Every
  path between "resumed" and "running the restarted call" is a place
  where that state can be dropped, and preemption is one of those paths.
- **Generation-counter condition variables have one fragile moment**,
  when the sleeper reads the counter. Read twice, they lose wake-ups
  without any visible race in the program.
- **When a hang has no error, make the stuck run describe itself.** Ask
  for each thread's wait, its stack, and *the number it waits to change
  next to the number it has now*. "Counted from 1049, now 1049" across
  several threads is the signature of a lost wake-up, not of a slow
  program. A short history of events per object then shows where the
  wake-up went.
- **Raise the failure rate before chasing it.** Eight copies at once
  turned one failure in forty-five into one in eleven, which made a
  traced reproduction take minutes instead of days.
