---
title: "A clock switched off for one syscall: how starting one Unicorn engine timed out another"
date: 2026-12-15
issue: [454]
tags: [concurrency, emulation, unicorn, qemu, testing, debugging]
description: "A flaky test looked like a spin loop that gave up too soon. Measuring showed the loop had about a thousand times the margin it needed. The real cause was in QEMU code inside Unicorn: every new engine briefly sets a process-wide 'use the monotonic clock' flag to 0, and another engine's timeout thread that reads the clock just then sees decades go by and stops its run."
---

A test that fails once in a hundred runs on a busy machine usually gets
blamed on timing, and the timing in the code is usually the first suspect.
This one came with an explanation already attached, and it was wrong.

## The test and the explanation

OTW runs Windows programs, and its headless test runner gives each guest
thread its own [Unicorn](https://www.unicorn-engine.org/) engine on its own
host thread. One unit test checks that two 32-bit guest threads really run
at the same time. Each one gets its own engine, and both engines share the
guest memory. The first thread sets a flag and spins until the second
answers. The second waits for the flag and answers. Then both do 100,000
`lock inc`s on one counter. If the engines took turns, the first thread
would never see the answer while it spun.

The spin had a limit: up to 2^24 iterations of `cmp; je; pause; loop`. Each
engine's `uc_emu_start` had a 60 s time limit. On the Mac, under load, the
test failed now and then, and the bug report gave the obvious reason: the
host had not scheduled the second thread within 2^24 spins, so the spin
should be longer, or should wait on a clock.

## Measuring the margin first

Before changing a number, I measured how big it was. If thread 1 sleeps
2 s before it starts, thread 0 spins alone the whole time. On an idle Mac
(Apple M5 Pro) it had used 14.1 M of its 16.8 M spins after those 2 s, so
the bound gives the other thread about **2.4 s**. To see how many spins
it actually needs, the instrumented test printed the count on every run.
Across 300 runs with 20 busy loops and two other test binaries competing
for 15 cores, the most it ever needed was **1,912 spins**. The median was
20.

For the explanation to hold, the second host thread would have to wait
for a core for more than two seconds while the first one kept running.
That is possible in principle, but it did not fit a failure rate of about
1 in 150. So I kept the instrumentation in and waited for a real failure.

## The failure, with numbers

It came in run 86 of 150 full test-suite runs (four test threads, four
other test binaries and 15 busy loops on the Mac):

```
=== run 86 FAILED rc=101
[i454] thread 0 emu 122.625µs .. 1.18525ms
[i454] thread 1 emu 122µs .. 8.11875ms
panicked at crates/otw-kernel/src/cpu.rs:3983:13:
assertion `left == right` failed: thread 0 did not finish
```

The spin bound did not run out. Thread 0's `uc_emu_start` returned
without an error about **1 ms** after it began, with a 60 s limit, and the
guest was stopped partway through its code. The test was not too
impatient. Something had ended a run that should have kept going.

## What ends a run

In Unicorn's CPU loop (`tcg_cpu_exec`, `resume_all_vcpus`), a run ends
for only three reasons: a stop request (`uc_emu_stop`), an invalid memory
access (that would have returned an error, and this run returned `Ok`),
or `EXCP_HLT`, which comes from reaching the `until` address or a guest
`hlt`. Nothing in the test calls `uc_emu_stop`. Something else does: the
timeout thread that `uc_emu_start` creates when it gets a time limit.

```c
static void *_timeout_fn(void *arg)
{
    struct uc_struct *uc = arg;
    int64_t current_time = get_clock();
    do {
        usleep(TIMEOUT_STEP);
        if (uc->emulation_done) break;
    } while ((uint64_t)(get_clock() - current_time) < uc->timeout);
    if (!uc->emulation_done) {
        uc->timed_out = true;
        uc_emu_stop(uc);
    }
    return NULL;
}
```

For a 60 s limit to fire after 1 ms, `get_clock()` has to jump. Here is
`get_clock()`:

```c
static inline int64_t get_clock(void)
{
    if (use_rt_clock) {
        struct timespec ts;
        clock_gettime(CLOCK_MONOTONIC, &ts);   /* time since boot */
        return ts.tv_sec * 1000000000LL + ts.tv_nsec;
    } else {
        return get_clock_realtime();           /* gettimeofday: since 1970 */
    }
}
```

`use_rt_clock` is one global for the whole process, and this is how it is
set:

```c
void init_get_clock(void)
{
    struct timespec ts;

    use_rt_clock = 0;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) == 0) {
        use_rt_clock = 1;
    }
}
```

In QEMU, where this code comes from, `init_get_clock` runs once when the
emulator starts. In Unicorn it runs in `machine_initialize`, which runs
whenever an engine is lazily initialised, so once for every engine. A
process with many engines (OTW's test suite creates them on many threads
all the time) keeps writing 0 and then 1 to a flag that every running
timeout thread reads every few microseconds. A read that lands between
the two stores, which is the length of one `clock_gettime` call, gets the
time of day instead of the time since boot. Measured from a
monotonic starting point, that looks like about 56 years have passed. The
difference is far past any timeout, so the thread marks the run as timed
out and stops it.

```mermaid
sequenceDiagram
    participant A as Thread A (engine 1, running)
    participant T as Engine 1's timeout thread
    participant B as Thread B (creating engine 2)
    participant G as use_rt_clock (process-wide)
    A->>T: uc_emu_start(..., 60 s): start timer
    T->>G: get_clock(): flag is 1
    Note over T: start = e.g. 4,000 s since boot
    B->>G: init_get_clock(): flag = 0
    T->>G: get_clock(): flag is 0
    Note over T: now = 1.77e9 s since 1970<br/>elapsed is far past 60 s
    B->>G: clock_gettime OK, flag = 1
    T->>A: timed_out = true, uc_emu_stop
    Note over A: uc_emu_start returns Ok after 1 ms,<br/>guest code not finished
```

The unsigned comparison makes this worse. If the read goes the other way
(the starting point is a time-of-day reading and a later one is
monotonic), the difference is negative, and casting it to `uint64_t`
turns it into a huge positive number. So a jump either way ends the run.

## Making it happen on demand

The race is easy to provoke once you know what it is. One thread reads
`use_rt_clock` in a tight loop while another calls `init_get_clock()`
200,000 times. Before the fix, the reader saw 0 in **30 of 30** runs. A
test closer to the symptom runs `jmp $` with a 60 s limit while another
thread creates 300 engines and then stops the run. Before the fix,
**20 of 30** of those runs reported "timed out" after 30 to 44 ms. The
engines started being created at 20 ms. The bug is not specific to macOS:
on a Linux machine (Zen 3) the same two tests failed 30 of 30 and 9 of 30.

## The fix

The flag is now written once, with its final value:

```c
void init_get_clock(void)
{
    struct timespec ts;
    use_rt_clock = clock_gettime(CLOCK_MONOTONIC, &ts) == 0;
}
```

The timeout loop also compares signed values, so a clock that goes
backwards (possible with the time-of-day fallback) makes it wait longer
instead of stopping the run at once. After the change both tests passed
100 of 100 runs on the Mac. OTW's runner passes no time limit to
`uc_emu_start`, so only runs with a limit were affected, which so far
means tests. Anyone who embeds several Unicorn engines in one process and
uses its timeouts has the same race.

I also changed the original test, although its spin bound was never the
cause: each thread now waits for the other with no bound, and the run's
60 s limit is the only deadline. Making the threads take turns on purpose
still fails it, because the first thread is stopped inside its wait loop
when the time limit runs out. When a thread stops short, the test now
reports how long the run lasted and whether its time limit stopped it.
With that in the message, this failure would have pointed at the clock
straight away.

## What to take from it

- **Re-initialising a shared global must not go through a wrong value
  on the way.** `x = default; if (probe()) x = better;` is fine when it
  runs once before any threads start. It is a data race with a visible
  wrong value as soon as it can run again while other threads read `x`.
  Compute the value in a local variable and store it once, or run the
  initialisation only once (`pthread_once`, a constructor).
- **Elapsed time as an unsigned difference turns any jump backwards into
  "time is up".** Compare signed values, or clamp to zero, unless the
  clock is guaranteed to be monotonic.
- **Measure the margin before you increase it.** The spin bound had about
  a thousand times the headroom it needed. Making it bigger would have
  hidden the failure without fixing anything, and the flake would have
  come back in the next test that uses a time limit.
- **Make a failing assertion report its timings and cause.** "Did not
  finish" did not say much. "Stopped after 1.06 ms of a 60 s limit, by
  the timeout" points straight at the clock.
