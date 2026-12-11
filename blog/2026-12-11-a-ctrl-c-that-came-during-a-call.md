---
title: "A Ctrl+C that came during a call: the stop nobody made, and a guest that spun on"
date: 2026-12-11
issue: [363]
tags: [concurrency, emulation, unicorn, testing, debugging]
description: "A console test timed out now and then waiting for a spinning program to end on Ctrl+C. It was not a tight time limit: a Ctrl+C that arrived while the program's thread was still inside the API call that printed READY found the CPU out of guest code, stopped nothing, and the jmp $ after the call ran forever. Leaving a hook now stops the CPU if a stop came meanwhile."
---

OTW runs a Windows program's threads on Unicorn CPUs, one per thread. A
console program can be stuck in a loop that never calls the system, and
Ctrl+C must still end it (#48): the console marks the event for the
process and *interrupts* each of its CPUs, which then leave guest code and
run the program's control handlers on a thread of their own.

The test for it starts `CTRLC.EXE 0`, a program that prints `READY` with
`WriteFile` and then executes `jmp $`, waits until `READY` is on the
console, waits 25 ms more, raises Ctrl+C and gives the program 2 s to end
with `STATUS_CONTROL_C_EXIT`. In a loaded `verify.sh` run on mini2 it
timed out once; alone it passed in half a second (#363).

## A tight limit, or a lost Ctrl+C?

Two explanations fit "now and then, under load": 2 s is too little for a
busy machine, or the Ctrl+C is lost in some window and the program spins
for good. They predict different things. A slow machine ends the program
late; a lost Ctrl+C never ends it. So the first step was a test that
widens the suspected window instead of the time limit: raise Ctrl+C the
moment `READY` appears (no 25 ms settling), sixty times in a row, and count
the programs still running 2 s later.

On an idle mini2 that lost nothing: 0 of 60. A loaded machine is what the
verify run had, so the next run pinned the test process to one core
together with three busy loops (`taskset -c 2`), and repeated the sixty
twenty times:

| | Ctrl+C raised | programs still spinning 2 s later | rounds with a loss |
|---|---|---|---|
| idle | 60 | 0 | 0 of 1 |
| one shared core | 1200 | 41 | 7 of 20 |

A program that is still running 2 s later on a machine where it gets a
third of a core is not slow: the rounds that lost some ran 7 to 32 s in
total, and the lost programs were still spinning when the test process
exited. The Ctrl+C was gone.

## How an interrupt reaches a CPU

Each CPU has three flags the rest of OTW can see: `in_guest` (it is running
guest code, inside `uc_emu_start`), `stop` and `interrupt`. Raising Ctrl+C
sets `interrupt` and `stop` on every CPU of the process and, for the ones
in guest code, calls `uc_emu_stop` so that Unicorn returns from
`uc_emu_start` at the next block. The CPU's run loop then sees the flags,
services the event (the handler thread) and goes on.

A CPU in a *hook* is not in guest code. An API call is a hook: the program
calls a thunk, Unicorn calls OTW's code hook, and OTW runs `WriteFile`
with `in_guest` cleared, so that nobody stops an engine that is not
running guest code (and so that address-space changes made meanwhile are
applied when it leaves). The hook then moves the PC to the return address
and Unicorn goes on in the *same* `uc_emu_start`.

```mermaid
sequenceDiagram
    participant T as test thread (Ctrl+C)
    participant C as program's CPU
    participant U as Unicorn
    C->>U: uc_emu_start(entry)
    U->>C: hook: WriteFile("READY")
    Note over C: in_guest = false
    C-->>T: READY is on the console
    T->>T: sleep 25 ms (the CPU thread may not run at all meanwhile)
    T->>C: interrupt: interrupt = stop = true
    Note over T: in_guest is false: no uc_emu_stop
    C->>U: hook returns, PC = return address
    Note over C: in_guest = true
    U->>U: jmp $ ... forever (same uc_emu_start)
    Note over C: the run loop never gets to look at the flags
```

The flags were set; nothing ever made Unicorn return so that the run loop
could look at them. A program that waits or sleeps after its `WriteFile`
would still have ended, because a wait polls for console events itself;
`jmp $` makes no call at all. Under load, 25 ms after the text appeared is not
enough to be sure the CPU thread has got back out of `WriteFile`: the
console buffer is written in the middle of the call, and the host can
leave that thread off the CPU for longer than that.

## The fix: look on the way out

The CPU leaves a hook in one place, the guard that put it in the system
(`HookEntry`, dropped at the end of every hook). It now goes back to guest
code through `CpuFlags::back_to_guest`:

```rust
pub fn back_to_guest(&self, engine: usize) {
    self.in_guest.store(true, Ordering::SeqCst);
    if self.stop.load(Ordering::SeqCst) {
        unsafe { uc_emu_stop(engine as *mut c_void) };
    }
}
```

The order matters. `interrupt` stores `stop` and then loads `in_guest`;
`back_to_guest` stores `in_guest` and then loads `stop`. With sequentially
consistent atomics at least one of the two sees the other's store, so
either the interrupting thread finds the CPU in guest code and stops it, or
the CPU finds the stop on its way out and stops itself. There is no
interleaving where both miss.

Stopping from inside a hook that has just moved the PC works in the
Unicorn OTW builds: a PC write sets `quit_request`, and the CPU loop only
resumes for a `quit_request` when no `stop_request` came with it, so
`uc_emu_start` returns with the PC at the return address and the run loop
goes on from there after servicing the interrupt.

The same guard exists for ARM64 CPUs (whose API calls are `svc` hooks) and
got the same change.

With it, the same loaded run:

| | Ctrl+C raised | programs still spinning 2 s later | rounds with a loss |
|---|---|---|---|
| before | 1200 | 41 | 7 of 20 |
| after | 1200 | 0 | 0 of 20 |

The 2 s limit in the test stays as it was.

## Pinned without a program

The test that found it needs a guest program, a console and a process.
The behaviour it depends on fits in a unit test of an engine and one
hook (`an_interrupt_during_a_hook_stops_the_cpu_when_it_goes_back_to_guest_code`
in `src/kernel/cpu.rs`): code at 0x1000 is the "thunk", the hook interrupts
the address space while the CPU is out of guest code, moves the PC to a
`jmp $` at 0x1100 and goes back to guest code. `uc_emu_start` must return
with EIP at 0x1100 and both flags still set for the run loop; a watchdog
thread stops the engine after 10 s and fails the test if it had to. Before
the fix it is the watchdog that ends it, every time, not now and then: the
race is gone from the test because the test puts the interrupt inside the
hook on purpose.

## What it teaches

"Times out under load, passes alone" invites a bigger time limit. Asking
what a bigger limit would *not* fix found a lost wake-up: a flag set for a
thread that was, at that moment, in the one state where nobody acts on
flags. Any "set a flag, then poke the thread if it is in state X" protocol
needs the thread to check the flag on its way *into* state X, and the
check and the poke must be ordered so one of them always sees the other.
