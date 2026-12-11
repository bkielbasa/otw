---
title: "A stop Unicorn forgets: the window between looking and starting"
date: 2026-12-11
issue: [368, 363]
tags: [concurrency, emulation, unicorn, testing, debugging]
description: "A CPU about to run guest code looks for a stop, then calls uc_emu_start, which clears any stop asked of it. A stop that came in between was saved only by a 20 ms retry loop, and a host thread descheduled for longer lost it. The engine now looks at OTW's own stop flag after it has cleared its requests."
---

OTW runs each thread of a Windows program on a Unicorn CPU of its own.
Another thread sometimes has to stop one of them in the middle of guest
code: to make it apply an unmap before it touches that memory again, or
to service Ctrl+C or the end of the process (#48). Each CPU has an
`in_guest` flag (it is in `uc_emu_start`, running guest code) and a `stop`
flag, and the stopper does:

```rust
flags.stop.store(true, SeqCst);
if flags.in_guest.load(SeqCst) {
    uc_emu_stop(engine);   // from another host thread
}
```

The CPU's run loop, the other side:

```rust
flags.in_guest.store(true, SeqCst);
let result = if flags.stop.load(SeqCst) {
    Ok(())                              // stopped before it began
} else {
    uc.emu_start(pc, until, timeout, count)
};
flags.in_guest.store(false, SeqCst);
```

The previous fix ([a Ctrl+C that came during a call](2026-12-11-a-ctrl-c-that-came-during-a-call.md),
#363) closed the case of a CPU in a hook. While making it, a second window
showed up, between the `stop` check and the moment Unicorn is really
running guest code (#368).

## What `uc_emu_start` does first

`uc_emu_stop` sets the engine's `stop_request` and asks the CPU loop to
leave its current block (`cpu_exit`: `exit_request = 1`). But
`uc_emu_start` begins by clearing both, so that a stop meant for an earlier
run does not end this one:

```c
uc->emulation_done = false;   // before this, uc_emu_stop leaves the loop alone
...
uc->stop_request = false;
...
uc->vm_start(uc);             // resume_all_vcpus: cpu->exit_request = 0
```

A stop that arrives after the run loop's check and before those lines is
wiped out, and guest code that makes no more calls (`jmp $`) then runs for
good.

```mermaid
sequenceDiagram
    participant S as stopping thread
    participant C as CPU thread
    participant U as Unicorn
    C->>C: in_guest = true
    C->>C: stop? no
    Note over C: host thread off its CPU
    S->>S: stop = true
    S->>U: uc_emu_stop: stop_request = 1, exit_request = 1
    S->>U: (retries for 20 ms, then gives up)
    C->>U: uc_emu_start
    U->>U: stop_request = 0 ... exit_request = 0
    U->>U: jmp $ ... for ever
```

OTW knew about this, and covered it with a retry: `interrupt` went on
calling `uc_emu_stop` every 50 us for 20 ms while the CPU was in guest code
with `stop` still set. That works while the CPU's host thread gets back
onto a CPU within 20 ms of its check, which on a loaded machine it need
not.

## Reproduced, every time

A race that needs a 20 ms deschedule at one exact instruction is no use as
a test. The run loop's "check, then start" became a function of the CPU's
flags (`CpuFlags::run_guest`), and tests can give it something to run
between the two, standing in for the host thread being off its CPU there.
The test (`a_stop_asked_for_between_the_check_and_the_start_is_not_lost`,
for x86 in `src/kernel/cpu.rs` and for ARM64 in `src/kernel/cpu_arm64.rs`)
puts a `jmp $` (`b .`) at the start address and, in that gap, runs
`interrupt` on another thread to the end, retries included. A watchdog
stops the engine after 5 s and fails the test if it had to.

Before the fix:

```
test kernel::cpu::tests::a_stop_asked_for_between_the_check_and_the_start_is_not_lost ... FAILED
... finished in 5.00s
```

Five seconds: the watchdog, every run. The stop had been asked for and
retried; Unicorn cleared it and spun.

## The fix: the engine looks at the flag itself

The race is between OTW's flag and Unicorn's own request, so the place to
close it is where Unicorn clears its request. OTW builds a patched Unicorn
already (`vendor/unicorn-engine-sys/OTW.md`); it now has
`otw_watch_stop(uc, flag)`, which gives the engine a byte to watch, and
`resume_all_vcpus`, after clearing the old requests, looks at it:

```c
if (uc->stop_flag) {
    otw_smp_mb();
    if (*uc->stop_flag) {
        uc->stop_request = true;
        cpu_exit(cpu);
    }
}
```

`run_guest` hands it the CPU's `stop` flag for the length of
`uc_emu_start` (and puts back the one watched before, for runs nested in a
hook). The order is the usual one: the stopper writes `stop` and then
`stop_request`/`exit_request`; the engine clears its requests, fences,
then reads `stop`. Either it reads `stop` set and stops itself before any
guest code runs, or the stopper's requests come after the clearing and
the CPU loop sees them at the next block.

```mermaid
flowchart TD
    A["run loop: stop set?"] -->|yes| Z["not started"]
    A -->|no| B["uc_emu_start: clear stop_request"]
    B --> C["resume_all_vcpus: clear exit_request"]
    C --> D{"fence; OTW's stop set?"}
    D -->|yes| E["stop_request = 1, cpu_exit: returns at once"]
    D -->|no| F["run guest code; a later uc_emu_stop is seen at the next block"]
```

With that, the 20 ms retry loop in `interrupt` had nothing left to do and
went: `interrupt` sets the flags and stops the engines that are in guest
code, once. The same window could make an unmap's `barrier` wait its
5 s limit for a CPU that had lost its stop; it is closed for it too.

After the fix the test passes in milliseconds, and a run started outside
`run_guest` afterwards does not watch the flag
(`the_engine_watches_the_stop_flag_only_during_run_guest`).

## What it teaches

A retry with a time limit turns "never lost" into "lost only when the
other thread is slow enough", and the slowness it needs is exactly what a
loaded machine provides. When a library clears a request on entry, the
fix is to have it look at the caller's flag after it has cleared it,
ordered so that one of the two sides always sees the other.
