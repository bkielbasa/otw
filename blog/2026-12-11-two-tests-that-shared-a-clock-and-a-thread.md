---
title: "Tests that failed only in small runs: thread ids that were someone else's, and a clock that starts at its first reading"
date: 2026-12-11
issue: [354, 347]
tags: [testing, debugging, concurrency, kernel32]
description: "Two OTW unit tests failed now and then, and only in filtered cargo test runs. One test waited on a mutex shared between processes, and other tests ended threads whose ids it was using, so the mutex was abandoned under it. The other expected a tick count of at least 1 from a clock that starts at its first reading."
---

OTW runs Windows programs on its own kernel, and most of what it does is
covered by plain `cargo test` unit tests. They run in parallel threads of
one test process. Two of these tests failed now and then, and both had
the same odd signature: they passed in the full suite (more than 3000
tests) and failed only in **filtered** runs, `cargo test -- some-filter`,
where a few dozen tests run. A test that becomes less stable when fewer
tests run alongside it is relying on state shared by the whole process.
That state ends up different depending on what has run before.

## #354: thread ids that were someone else's

The test hands a mutex from process A to process B with
`DuplicateHandle`. B's only thread waits on it forever, and A releases it
after 50 ms. The wait has to end with `WAIT_OBJECT_0`, and afterwards the
mutex has to be B's, so a poll by A times out. Both checks failed now and
then:

```
assertion failed: matches!(outcome, Outcome::Signaled(0))      (#332's run, 52 tests)
assertion `left == right` failed: B's now                       (sync + display tests)
```

Two facts combine to explain this. First, a mutex shared between
processes lives in OTW's shared kernel objects (`kobj`), one table for
the whole test binary. Second, thread ids are system-wide, as on Windows
(#296). When a thread ends, OTW does what Windows does and abandons every
mutex that thread owned, in every process:

```rust
crate::win32::kobj::with(|k| k.abandon(|owner, _| owner == thread));
```

So any test that ends a thread with an id another test is using can take
a mutex away from that test. Two such ids turned up:

- **B's waiting thread was thread 2.** The test's fake memory (`Nested`)
  reports thread 2 as the current thread. That is a fine choice for a
  test that keeps to its own process, but here the waiter becomes the
  mutex's owner in the shared table. Several scheduler tests run a thread
  2 or 3 until it exits (`ThreadRun::Exited`), and each exit abandons
  "thread 2's" mutexes everywhere. If one of them ran between B's wait and
  A's poll, the mutex was free again and A's poll took it, so the check
  "B's now" failed.
- **The Qt watcher test ended thread `0x1018`.** A test from #137 plays a
  thread that duplicates its own pseudo-handle, then ends that thread to
  check that the copy is signalled. Its id was the literal `0x1018`,
  which is the sixth id the system-wide allocator (`tid::next_id`) hands
  out. In a small run, the sixth id can be process A's main thread in the
  mutex test, and ending it abandons A's mutex while B waits for it. B's
  wait then ends with `WAIT_ABANDONED` instead of `WAIT_OBJECT_0`.

```mermaid
sequenceDiagram
    participant M as mutex test
    participant K as shared kernel objects
    participant O as another test
    M->>K: A (thread 0x1018) owns the mutex; B (thread 2) waits for it
    alt the Qt test ends "0x1018" during the wait
        O->>K: thread_exited(0x1018): abandon its mutexes
        K-->>M: B's wait: WAIT_ABANDONED, not WAIT_OBJECT_0
    else a scheduler test's thread 2 exits after the wait
        M->>K: A releases; B's wait takes it (owner: thread 2)
        O->>K: thread_exited(2): abandon its mutexes
        M->>K: A polls: it is free, A takes it ("B's now" fails)
    end
```

In the full suite, hundreds of ids are handed out before these tests
start, and the scheduler tests rarely land in the window of a few
milliseconds, so both collisions are rare there. The fix is in the tests,
because OTW is right to abandon a dead thread's mutexes:

- Tests that wait on shared objects now get their waiting thread from
  the processes the test made (`alone_with(thread, ...)`, called with B's
  or A's own thread), never a literal.
- The Qt watcher test asks the allocator for its two thread ids
  (`new_thread_id`).

The tests' literal ids that remain (2, 3, 7, 9) are below `0x1000`, an
id the allocator never hands out, and the tests that use them do not
touch the shared table.

## #347: a clock that starts at its first reading

`GetLastInputInfo` returns the tick count of the last input event. The
test checked that taking an event stamps it:

```rust
ctx.shared.borrow_mut().gui.input.push_back(RawInput::Move { x: 1, y: 1 });
std::thread::sleep(Duration::from_millis(2));
take_input(&ctx);
assert!(ctx.shared.borrow().gui.last_input >= 1);
```

The tick count is milliseconds since `clock::boot()`. On bare metal that
is the kernel's start. In a hosted run it is **the first reading in the
process**, which every later reading shares (#79). The two-millisecond
sleep was meant to make the reading at least 1, but nothing reads the
clock before the sleep. When this test is the first in its process to
read the clock, `take_input`'s own reading sets the origin and gets 0:

```mermaid
timeline
    title The test alone in its process
    sleep 2 ms : the clock has not started yet
    take_input : the first reading sets the origin : ticks() = 0
    assert last_input >= 1 : fails
```

Run on its own, the old test failed every time. The test now checks what
it means: the stamp lies between a tick-count reading taken just before
the event is taken and one taken just after. That is a tighter check than
"at least 1", and it holds even when the clock starts during the test. It
also checks that taking nothing stamps nothing.

## The numbers

Each line is that many fresh runs of the test binary, each under a
two-minute timeout, on the Mac build host:

| Run | Old tests | Fixed tests |
|---|---|---|
| `last_input_is_when_input_was_taken` alone | 20 of 20 failed | 0 of 50 failed |
| the mutex test with all `win32::sync` and `display` tests | 10 of 50 failed ("B's now") | 0 of 100 failed |
| tests named `signal` (#332's filter) | 0 of 30 failed | 0 of 30 failed |

The `0x1018` collision did not recur in those 30 runs: it needs the ids
to come out in exactly that order. The failure #332's run saw (the wait
itself not `WAIT_OBJECT_0`) can only come from A's mutex being abandoned
during the wait, and no other test ends a thread that A could be running.

## What it teaches

A test that fails only when fewer tests run is relying on global state
that the other tests set up for it by accident: an id counter that has
moved far enough, a clock that is already running. When the OS being
tested has system-wide objects, such as thread ids and a kernel object
table, a test's "thread 2" is shared with every other test's "thread 2".
A test has to get its ids the way a real thread does, from the
allocator.
