---
title: "A wait that ended a millisecond early, and a test that passed because it started the clock"
date: 2026-12-08
issue: [221]
tags: [testing, concurrency, kernel32, debugging]
description: "A 100 ms wait for messages sometimes timed out after 99.6 ms. It happened only in the full test suite, never when the test ran alone. The deadline was counted from a millisecond tick count that drops the fraction of a millisecond already gone, and a test run alone always started at exactly 0 microseconds into a millisecond, because its own wait was what started the clock."
---

OTW's unit test
`a_wait_for_messages_on_the_desktop_sleeps_rather_than_looking_every_millisecond`
makes a thread wait for window messages for 100 ms, with nothing to wake
it, and checks two things: the wait times out, and it lasted at least
100 ms of wall time. The second check sometimes failed:

```
panicked at src/win32/sync.rs:3530:9:
assertion failed: began.elapsed() >= std::time::Duration::from_millis(100)
```

It failed in 2 of 3 full verify runs, on two different machines (a
Zen 3 Linux box and an Apple M5 Mac). It never failed when the test ran
by itself: 30 of 30 runs of the module's tests passed, and so did 5 of 5
runs of the whole library suite on the Mac. That looked like
interference from other tests, such as a shared clock, or another test
waking the waiting process. It was not interference.

## How the wait keeps time

`MsgWaitForMultipleObjects`, `WaitForSingleObject`, `Sleep` and the
others all go through one loop in `win32::sync::wait_for`. When the call
starts, it sets a deadline in *ticks*: the same milliseconds-since-boot
that `GetTickCount` returns.

```rust
None => Some(ctx.shared.borrow().ticks() + timeout as u64),
```

Each time around the loop it reads `ticks()` again, times out if
`now >= deadline`, and otherwise parks (sleeps without the process's
lock) for `deadline - now` milliseconds, at most 10 ms for a wait that
includes messages. `ticks()` is `boot.elapsed().as_millis()`: whole
milliseconds, with the fraction **dropped**.

That drop is the bug. A wait that starts 0.9 ms into a millisecond (say
at 5.9 ms since boot) reads 5 ticks and gets a deadline of 105 ticks.
Tick 105 begins at 105.0 ms, which is only 99.1 ms after the call
started.

## Why it did not always fail

The loop does not look at the clock at 105.0 ms exactly. It parks in
steps of whole milliseconds, and each step oversleeps a little. On mini2
a 10 ms park returns about 65 µs late. Following the start at 5.9 ms:

```mermaid
sequenceDiagram
    participant W as wait_for
    participant C as clock (µs since boot)
    Note over W,C: call at 5.900 ms, ticks() = 5, deadline = 105
    W->>C: park 10 ms
    C-->>W: 15.965 (tick 15)
    W->>C: park 10 ms
    C-->>W: 26.030 (tick 26, the fraction wrapped)
    Note over W,C: ... 7 more parks of 10 ms ...
    C-->>W: 96.485 (tick 96)
    W->>C: park 105 - 96 = 9 ms
    C-->>W: 105.550 (tick 105 >= deadline)
    Note over W,C: Timeout after 99.65 ms
```

Each park's end has the same fraction of a millisecond as its start,
plus the oversleep. While that fraction does not wrap past a whole
millisecond, the last park ends at `deadline + fraction`, after the
whole 100 ms. Once the oversleeps add up past the next whole
millisecond (start at 0.9 ms, plus 0.065 ms per park), the tick count is
one ahead of the plan and the last park is one millisecond short. Nine
parks of about 65 µs each wrap the fraction whenever the call starts
later than about 0.4 ms into a millisecond. So the test should have
failed more than half the time.

## Measuring it

A probe test ran the same wait 60 times in a row and printed how far
into a millisecond each one started and how long it took (mini2, the
test built as usual):

| started (µs into a ms) | took (µs) |
| --- | --- |
| 0 | 100 739 |
| 867 | 99 679 |
| 631 | 99 649 |
| 351 | 100 632 |
| 55 | 100 648 |
| 764 | 99 656 |
| ... | ... |

34 of 60 waits ended early, every one that started later than about
0.4 ms into its millisecond. With another thread waking the waiting
process at random moments, 25 of 60 ended early (the wake-ups reshuffle
the parks, so the pattern is noisier, but the cause is the same).

Look at the first row. The first wait in the process started at
exactly **0 µs** into a millisecond, and that was true on every run.

## Why it passed alone

OTW's tick count counts from `clock::boot()`, a `OnceLock<Instant>` set
by the first reading of the clock, so that every process of a run
shares one boot time (Firefox compares input timestamps across
processes). In a test binary that runs just this one test, nothing has
read the clock before the wait does. The wait's own `ticks()` call sets
the boot instant, reads 0 µs since boot, and so its start has no
fraction to drop. The deadline is exact, and the test passes every time.

In the full suite, hundreds of tests before it have read the clock, so
the wait starts at a random point in a millisecond, and more often than
not it ends early. Already the probe's second wait, in the same process,
ended early.

```mermaid
flowchart LR
    A[test runs alone] --> B[its wait calls ticks first]
    B --> C[OnceLock sets boot = now]
    C --> D[start = 0 µs into a ms]
    D --> E[deadline exact: passes]
    F[full suite] --> G[other tests started the clock]
    G --> H[start = random µs into a ms]
    H --> I[deadline up to 1 ms early: fails ~57%]
```

## The fix

A deadline must be the first tick at which the whole timeout has passed.
That means counting from the next whole millisecond, not from the one
that already started:

```rust
fn deadline_after(ms: u32) -> u64 {
    crate::win32::clock::uptime_us().div_ceil(1000) + ms as u64
}
```

`wait_for` and `nap_off_cpu`, the two places that set a timed wait's
deadline, use it now. A wait can now last up to one millisecond longer
than its timeout, but never shorter. That is how Windows behaves too: the
kernel computes a relative timeout's due time from the interrupt time in
100 ns units, and the wait ends at the first clock interrupt at or after
that time. With the default 15.6 ms timer resolution, a 100 ms wait
often lasts 109 ms, but it never lasts less than 100 ms.

## Pinning it down

Two unit tests now pin the behaviour. Neither depends on who started the
clock, because each one first spins until the clock is a chosen number of
microseconds into a millisecond:

- `a_deadline_counts_from_the_next_whole_millisecond` checks, 0, 500 and
  900 µs into a millisecond, that `deadline_after(100)` falls at least
  100 ms (and less than 102 ms) after the call.
- `a_wait_made_late_in_a_millisecond_lasts_its_whole_timeout` makes the
  real 30 ms wait for messages 100, 500 and 900 µs into a millisecond
  and checks that each lasted at least 30 ms.

With the old formula put back, both fail in 5 of 5 runs (the 30 ms wait
made 900 µs in took 29.196 ms every time), and the original test, run
after them, failed 3 of 5 times. With the fix, on mini2: 30 of 30 runs of
the module's tests and 6 of 6 runs of the whole library suite (2358
tests, 8 threads) passed.

## What it teaches

- A deadline counted from a truncated clock can be up to one unit early.
  Round the start **up**, or keep the deadline in a finer unit than the
  clock you check it against.
- "Passes alone, fails in the suite" does not always mean another test
  interferes. Here the suite changed only one thing: the phase of the
  clock when the test started. A lazily started clock gives the first
  reader a perfectly aligned start, which hides any rounding bug.
- A timing test that depends on the phase can be made deterministic by
  choosing the phase: spin to a known point in the clock's unit, then
  run.
