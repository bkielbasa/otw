---
title: "The run that ended too soon: a launcher exits, and the program it started still has the script"
date: 2026-12-05
issue: [87]
tags: [testing, processes, firefox, debugging]
description: "OTW's headless runner ended as soon as the first program did, even when that program had only started the real one and handed it the scripted input. Now the run waits for the programs holding the script, and still ends at once when nothing is left to play."
---

OTW's headless runner (`otw-vm --run PROGRAM`) is how OTW's tests drive
real Windows programs without a screen: `OTW_INPUT` holds a little script
(`t 60` waits a minute, `m`/`d`/`u` move and click the mouse, `s FILE`
takes a screenshot, `q` ends everything), and the program plays it as it
asks for input. Programs a program starts run alongside it, each on a
host thread of its own, and the script goes with the keyboard: a child
is *lent* what is left of it and gives the rest back when it ends.

## The symptom

Firefox restarts itself after some startup problems
(`MOZ_APP_RESTART=1`, `MOZ_SAFE_MODE_RESTART=1`): the first `firefox.exe`
starts a second one and exits. With `OTW_TRACE_THREADS=1` (#69):

```
[process] 0x1004 takes the input from 0x1: ["s target/ff/sup5.ppm", "q"] (waits 0)
[process] firefox.exe starts as process 0x1004 alongside 0x1: "C:\Program Files\Mozilla Firefox\firefox.exe"
guest exited with status 0x00000000 after 285957 API calls
```

The second Firefox had the script, screenshot and all, but the run was
over: `main` returned when the first program's `machine.run()` did, and
returning from `main` ends every host thread with it. No screenshot, and
an exit status that looks like success. Any launcher behaves the same
way: an installer's self-extractor that starts the real setup, a
`*-launcher.exe`.

## What the runner now waits for

Two answers were possible: wait for *every* program the first one
started, or only for those holding the script. Waiting for every one
would turn runs that used to end into runs that hang, whenever a program
leaves something behind on purpose (an updater, a helper). The script is
the better signal: if a program it started still holds scripted input,
the test is not over; if nothing was left to play, it is.

```mermaid
sequenceDiagram
    participant R as otw-vm (main)
    participant P1 as first program (process 1)
    participant K as kernel objects
    participant P2 as program it started
    R->>P1: machine.run()
    P1->>K: CreateProcess: lend the script ["s shot.ppm", "q"]
    K->>K: script_holders += P2 (input left)
    K-->>P2: starts on a host thread of its own
    P1-->>R: ExitProcess(0): run() returns
    Note over R: before #87: return from main, P2 dies with it
    R->>K: wait_for_script_holders: P2 runs and holds input
    P2->>P2: plays "s shot.ppm"
    alt the script's q
        P2->>R: std::process::exit(0), everything ends
    else P2 ends with input left
        P2->>K: give the rest back to process 1, exit
        K-->>R: no holder runs: done
    end
    R->>R: print the first program's status
```

The bookkeeping is one set in the kernel objects, `script_holders`: a
process goes in when it is lent a script with something left in it
(commands, or a wait under way) at `CreateProcess`, or when the script is
handed to it because its window is the foreground one (#134). The runner
waits, on the kernel objects' change counter, while any process in the
set is still running and descends from process 1, the runner's first
program. Ancestry matters for more than tidiness: the unit tests share
that kernel state, and a test's own parent process must not keep a wait
in another test alive.

Helpers (a browser's content processes, which share pipes with their
parent) never take the script, so they never hold the run open either.

## Testing it without Firefox

The behaviour is pinned twice, both without real programs:

* A unit test in `win32::spawn` stands in Rust code for the programs: a
  "first program" with pid 1 lends its script to a child that waits for a
  flag, and `wait_for_script_holders` is called as the runner calls it.
  It must still be waiting 150 ms later, and return only after the flag
  lets the child end. A second test checks that a child lent an *empty*
  script, and a helper, are not counted.
* `tests/spawn_vm.rs` runs the real `otw-vm` binary on `SPAWN.EXE r`, a
  tiny hand-assembled program that starts `SPAWN.EXE w` (which sleeps three
  seconds) and exits at once. With `OTW_INPUT="t 30"` the run takes at
  least three seconds and prints `guest exited with status 0x00000000`,
  the first program's status; without input it ends in well under that,
  as before.

## What it teaches

A test harness that says "done" when its first process exits is making a
claim about the program's structure: that the first process *is* the
program. Launchers, restarts and self-extractors break that claim
quietly, and the failure mode is the worst kind: a run that looks clean.
The input script turned out to be the right witness for "is the test
still going?", because it travels with whatever the test is actually
talking to.
