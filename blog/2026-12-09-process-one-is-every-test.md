---
title: "Process 1 is every test: a script one test gave back, and another took up"
date: 2026-12-09
issue: [272]
tags: [testing, concurrency, input, processes, debugging]
description: "A test of scripted input failed now and then in the full suite and never alone. Another test, playing the headless runner's first program, left its unused script in the kernel objects for process 1, and every test context is process 1."
---

OTW's headless runner drives Windows programs with a script of input
commands (`OTW_INPUT`): `m 10 20` moves the mouse, `d` presses the
button, `t 60` waits 60 seconds, `s shot.ppm` takes a screenshot, `q`
quits. The script belongs to one process at a time. When a program
starts another, it lends the child the script; when the child ends, what
it didn't use goes back to its parent through the kernel objects
(`kobj`), the state every process of an OTW machine shares, and the
parent takes it up the next time it looks for input.

## The symptom

`win32::sync::tests::a_thread_on_a_cpu_of_its_own_waiting_for_messages_plays_the_script`
(#139's test: a thread on a CPU of its own, waiting for messages, must
play the script) failed once in a full `cargo test --lib` run on the
build host:

```
panicked at src/win32/sync.rs:2760: the script's step came from the worker's wait
```

The test gives its context the script `m 10 20; d`, calls the wait once,
and expects the mouse move in the input queue. The queue was empty. Run
alone it passed 3 times out of 3; the full suite passed twice more.

## Making it fail every time

libtest runs tests in name order when given one thread, so a test that
leaves something behind hurts every test after it. Running all of
`win32::spawn`'s tests and then the failing one on one thread failed on
the first try:

```
cargo test --lib -- win32::spawn <the sync test> --test-threads=1
test result: FAILED. 22 passed; 1 failed
```

Then each spawn test alone, followed by the sync test, found the one:

```
...the_headless_runner_waits_for_the_program_holding_the_script_its_first_one_lent => FAILED. 1 passed; 1 failed
(the other 21)                                                                 => ok. 2 passed
```

## The cause

That spawn test (#87) checks that the headless run lasts as long as a
program its first program started still holds the script. So it plays
the first program: it sets its context's process id to **1**, gives
itself the script `t 60; s shot.ppm; q`, and starts a child that is lent
the script and never looks at it. The child ends; `kobj::give_back_script`
puts the unused script where process 1 will find it. Nobody does: the
test is over.

Every other test's context is `ApiContext::default()`, whose process id
is also **1**. The sync test's wait feeds the script (`user::feed_script`),
which first takes back anything given back to its process. It found the
spawn test's script, put it in front of its own, and played the first
command: `t 60`, a 60-second wait. No mouse move came.

```mermaid
sequenceDiagram
    participant S as spawn test (as process 1)
    participant C as its child
    participant K as kobj (one per test binary)
    participant Y as sync test (ApiContext::default, process 1)
    S->>C: CreateProcess, lends "t 60; s shot.ppm; q"
    C-->>K: ends, gives the unused script back to process 1
    Note over S: test over, never takes it back
    Y->>Y: script = "m 10 20; d"
    Y->>K: feed_script: anything given back to process 1?
    K-->>Y: "t 60; s shot.ppm; q"
    Y->>Y: script = "t 60; s shot.ppm; q; m 10 20; d"
    Y->>Y: plays "t 60": waits, input queue stays empty
```

In parallel runs it depended on timing. Many tests run as process 1, and
whichever of them first looked for input took the stray script. Usually
that was a test that didn't care.

The leftover was `t 60; s shot.ppm; q`, the same script the failing test's
comment uses to describe VLC's run. That was a coincidence, and it made the
real cause look like a bug in the code under test.

## Real bug or test bug?

The test was wrong, not the code. On an OTW machine there is one kernel
object state and one process 1, the runner's first program, which takes
back what its children give it. In a test binary, one `kobj` is shared by
every test on every thread, and every test that doesn't ask for a process
of its own claims to be process 1.

## The fix

- The spawn test takes back what its child gave back before it ends, so
  nothing addressed to process 1 is left in the shared kernel objects.
- The two sync tests that play a script now run as a process of their own
  (`kobj::new_pid`), as the spawn tests already do, so a script addressed to
  process 1 can't reach them.

After the fix the ordered pair passes every time, and so do
`win32::spawn` and `win32::sync` together on one thread.

## What it teaches

A global that stands for "the machine" becomes, in a test binary, a
global shared by every test, and a fixed id like process 1 is shared the
same way. A test that plays a well-known process should leave nothing
addressed to it. A test that reads such state should use an id of its own.
Running the suspects and the victim in order with `--test-threads=1` turns
a once-in-a-while failure into one that happens every time, and then you
can search for the culprit one test at a time.
