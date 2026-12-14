---
title: "A timeout that fires too early to count: Unicorn's uc_emu_start on a loaded host"
date: 2026-12-14
issue: [410, 368, 163]
tags: [concurrency, emulation, unicorn, testing, debugging, ci]
description: "Unicorn starts the timeout's thread before it clears the CPU's exit request of earlier runs. A thread that is off its CPU for longer than the timeout in between loses the timeout's stop, and code that loops for ever runs on. Pinning the test to one core made a 1-in-2 CI flake happen on demand."
---

[Unicorn](https://www.unicorn-engine.org/)'s `uc_emu_start(uc, begin, until,
timeout, count)` takes a timeout in microseconds: a helper thread sleeps that
long and then calls `uc_emu_stop`. Code that never ends on its own (`jmp $`,
two blocks jumping to each other for ever) is meant to be ended by it. A unit
test of OTW checks exactly that, with a 2 ms timeout, 101 times in a row,
and a "rescuer" thread that calls `uc_emu_stop` every 2 s so that a lost stop
fails the test instead of hanging it.

It passed everywhere except on GitHub's macOS x86_64 runner, where it failed
in about half the jobs (#410):

```
test cpu::tests::a_timeout_ends_endless_chained_blocks ... FAILED
test cpu_arm64::tests::a_timeout_ends_endless_chained_blocks ... FAILED
a 2 ms timeout ended the run after 1.781465131s: its stop was lost
a 2 ms timeout ended the run after 1.782227215s: its stop was lost
```

1.78 s is the rescuer's 2 s minus the 0.22 s the test had run: the very
first runs, started in the first fraction of a second of a test binary
that starts 161 tests at once on a 4-core machine. The timeout's stop had
not ended them; the rescuer had. Our ARM Mac and a 16-core Linux box never
failed it.

## Where a stop goes

`uc_emu_stop` does two things: it sets `stop_request`, which the CPU loop
looks at between blocks, and it calls `cpu_exit`, which sets the CPU's
`exit_request` (and the counter that every translated block checks at its
start, so chained blocks notice). `uc_emu_start`, in order:

```c
uc->stop_request = false;          // a stop meant for an earlier run
...
if (timeout) {
    enable_emu_timer(uc, timeout * 1000);   // pthread_create: the timer runs
}
uc->vm_start(uc);                  // resume_all_vcpus:
    cpu->exit_request = 0;         //   ... clears this too
    ... run guest code ...
```

The timer thread is running before `exit_request` is cleared. On an idle
machine the starting thread gets from `pthread_create` to the clearing in a
few microseconds, long before any timeout. On a loaded one it can be
preempted right after creating the thread, for longer than the timeout:

```mermaid
sequenceDiagram
    participant S as thread calling uc_emu_start
    participant T as timeout thread
    participant C as CPU state
    S->>C: stop_request = 0
    S->>T: pthread_create
    Note over S: preempted (busy host)
    T->>T: sleep 2 ms
    T->>C: stop_request = 1
    T->>C: cpu_exit: exit_request = 1
    Note over T: done, never fires again
    S->>C: resume_all_vcpus: exit_request = 0
    S->>C: run blocks: exit_request? no ... jmp $ for ever
```

`stop_request` is still set, but the CPU loop only looks at it after
`cpu_exec` returns, and chained blocks that loop for ever never return: the
only thing they check is the exit request that was just wiped. The timeout
fired once and is gone. Any other thread's `uc_emu_stop` that lands in the
same window is lost the same way.

## Making a 1-in-2 CI flake happen on demand

A guess about preemption is only worth something if the preemption can be
produced. Two ways did it, on a Linux box that never failed the test:

- **Starve it of CPUs.** The unmodified test, eight copies at once all
  pinned to one core with `taskset -c 1`: 2 of the 8 failed exactly as on
  CI (`ended the run after 1.50s`, `1.16s`). On one core every
  `pthread_create` hands the core to someone else for a while.
- **Shrink the timeout below the preemption.** A probe that runs `jmp $`
  3000 times with a 1 us timeout (the timer then fires after its first
  `usleep`, some 60 us later), 16 copies on 16 cores: 7 to 18 runs in
  every 3000 lost their stop.

And then a test that needs no luck: a test-only callback
(`otw_before_start`) at the top of `resume_all_vcpus`, before the clearing,
that waits until `uc_query(UC_QUERY_TIMEOUT)` says the timeout has fired.
That is the preempted thread, made deterministic. Without a fix the run
spun until the test's 10 s watchdog stopped it, every time.

## The fix

The clearing cannot move: it is there so that a stop meant for an earlier
run does not end this one. But `stop_request` was cleared *before* the
timer started, so if it is set after `exit_request` has been cleared, the
stop is for this run. `resume_all_vcpus` now looks:

```c
cpu->exit_request = 0;
...
smp_mb();
if (uc->stop_request) {
    cpu_exit(cpu);        // returns before any guest code runs
}
```

and `uc_emu_stop` puts a write barrier between setting `stop_request` and
`cpu_exit`'s `exit_request`. With the two orderings it is the classic
pattern where one side writes A then B, the other writes B then reads A:
either the stopper's `exit_request = 1` comes after the clearing (and the
CPU sees it at the next block), or the clearing came after it, and then
the read of `stop_request` must see the store made before it.

```mermaid
flowchart TD
    A["uc_emu_start: stop_request = 0"] --> B["start timeout thread"]
    B --> C["resume_all_vcpus: exit_request = 0"]
    C --> D{"full barrier; stop_request set?"}
    D -->|yes: a stop came since A| E["cpu_exit: return at once"]
    D -->|no| F["run; a later uc_emu_stop is seen at the next block"]
```

After the fix: the deterministic test passes in a millisecond, the 1 us
probe's runs that took over 10 ms dropped from 189 in 48,000 on 16 loaded
cores to 1 (a run can also be slow just for being descheduled, which the
probe cannot tell from a lost stop), and the eight pinned copies of the
original test all pass. A stop asked for while no run is
going still does not end the next one.

## What it teaches

- **A timer that starts before the state it acts on is ready is a race
  with the scheduler**, and its window is "as long as the starting thread
  can be preempted", which on a busy CI runner is milliseconds. Anything
  that "clears old requests" after a helper thread is already running can
  clear the helper's request.
- **A flake that only one CI runner shows is often just the most loaded
  one.** `taskset` to a single core, many copies in parallel, reproduced in
  a minute what a 4-core macOS VM did one time in two, on hardware that
  never showed it otherwise.
- **To test a race window, put a hook in it.** A callback at the one point
  where the thread may be preempted turns "sometimes, under load" into
  "every run", and the test pins the fix for good.

This is the second window of this shape in the same function: the
[previous one](2026-12-11-a-stop-unicorn-forgets.md) lost a stop asked for
just *before* `uc_emu_start` cleared `stop_request`; this one, a stop just
after.
