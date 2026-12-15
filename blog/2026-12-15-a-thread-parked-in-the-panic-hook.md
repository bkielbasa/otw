---
title: "A thread parked in the panic hook: why a Rust test binary printed `test result: ok` and then ran for 25 hours"
date: 2026-12-15
issue: [453, 365]
tags: [rust, testing, concurrency, locking, debugging]
description: "Std runs the panic hook with its hook lock read-held, and libtest takes the hook as the run ends. A hook that never returns hangs the test binary after its last test; and a test that re-runs itself in a child process, gated on an environment variable, can quietly cut the whole run short instead."
---

A Rust unit-test binary on a build machine had been running for 25 hours
when someone noticed. All its tests had long finished. This post is about
the lock that kept it alive, how the stack samples were matched to the code
that actually ran, and the "run this test in a process of its own" pattern
that guards against it, which has a failure mode of its own.

## The setting

OTW runs Windows programs; on its headless test runner several programs run
as threads of one host process. When OTW's code serving one program's call
panics, the runner ends only that program: a **panic hook** checks whether
the panicking thread serves such a call and holds nothing others need, and
if so marks the program ended and **never returns**: the thread sleeps
forever, everything on its stack given up with it. (Unwinding is not an
option there: the call is served inside a C callback that no panic may
cross.)

The unit test for that does exactly what the runner does: it installs the
hook, starts a thread that pretends to serve a call, panics in it, and
checks that the program ended and the thread neither returned nor unwound.

## The symptom

`sample` (macOS) of the stuck test binary showed three threads of interest:

- the main thread in `test::test_main_inner` → `std::panicking::take_hook`,
  waiting for a write lock;
- a thread of the panic test: `panic_bounds_check` → `rust_panic_with_hook`
  → OTW's hook → `give_up` → `stop_for_good`, sleeping;
- a thread of another test of the same module, blocked as well.

## The lock

Std keeps the panic hook behind a `RwLock`. When a thread panics, std takes
that lock **for reading** and calls the hook while holding it, so that
`set_hook` cannot free the hook under a running call. `set_hook` and
`take_hook` take it **for writing**. Many threads may panic at once; nobody
may replace the hook while one of them is inside it.

libtest's main thread calls `take_hook` as the run ends (the sample shows it
there). A hook that never returns therefore
holds a reader forever, and the harness's final `take_hook` waits for ever,
after every test has reported `ok`.

```mermaid
sequenceDiagram
    participant M as libtest main thread
    participant T as test thread
    participant W as worker thread (serves a "call")
    participant H as std's hook RwLock
    T->>H: set_hook(OTW hook) (write, released)
    T->>W: spawn
    W->>W: index out of range: panic
    W->>H: read lock (held while the hook runs)
    W->>W: OTW hook: end the program, sleep forever
    T-->>M: test ok
    Note over M: all tests reported, "test result: ok"
    M->>H: take_hook() (write lock)
    Note over M,H: waits for W's read lock: never released
```

A hook that parks a thread is unusual, but the same deadlock follows from a
hook that blocks on anything: a mutex another panicking thread holds, a
channel, a log sink that waits for a full pipe to drain. The rule: *a panic
hook must return, or the process must end without anyone touching the hook
again.*

## How the test was meant to avoid it

The test was written to run in a process of its own: in the test run it
re-runs its own binary as `--exact contain::host::tests::<name>
--test-threads=1` with `OTW_TEST_CONTAIN_OWN_PROCESS=1` set, waits up to 60
seconds for it, and checks the child printed a pass line. In the child (the
variable set) the body runs and ends the process with `process::exit(0)`
before libtest ever reaches `take_hook`.

So how did the body run in the parent, whose args the sample showed as
`--test-threads=4`, no `--exact`?

## Which code was that?

The sample named lines: the sleep at `host.rs:211`, the call to it at
`host.rs:205`, the other test's thread at `host.rs:443`. On the current code
those lines are a comment, a blank line and something else entirely. The
build machine reuses one checkout per job name; its `git reflog` lists every
commit it was moved to, with times. The binary had been running for 25 hours,
so it was built from the checkout made around then: a snapshot of an earlier
version of the branch that added the panic test, **before** the
"own process" fix. Its `host.rs` has `stop_for_good()` at line 205, the
`sleep` at 211 and the other test's allocation at 443, exactly as sampled.
The checkout had been moved on a dozen times since; the binary on disk was
from none of them.

Rebuilt from that commit, the module's tests reproduce it every time:

```
test result: ok. 5 passed; 0 failed; ... finished in 0.06s
run 1 rc=124 secs=120      (killed by `timeout 120`)
run 2 rc=124 secs=120
run 3 rc=124 secs=120
```

Current master, looped 400 times (four copies at once, to load the machine)
plus 150 whole-library runs alongside, on each of two machines, never hung.
The hang had been fixed later in the same branch, before it was merged; the
machine had simply been testing a snapshot from the middle of that work.

Lesson one: when a sample's line numbers don't match the source, believe the
line numbers. Find which tree the binary came from before theorising about
races.

## The pattern's own trap

The fix that was already in place gated the body on one environment
variable. Set it for the whole run (a leftover export in a shell, a CI job
that passes the environment through) and the body runs in the parent:

```
$ OTW_TEST_CONTAIN_OWN_PROCESS=1 cargo test -p otw-kernel --lib -- --test-threads=4
running 191 tests
...                                   (39 tests report ok)
$ echo $?
0
```

No hang this time, which is worse: the body ends with `process::exit(0)`, so
the run stops after 39 of 191 tests, prints no `test result` line, and
exits **successfully**. A CI that only checks the exit code sees green.

What the child is can be told from more than one variable: the variable now
carries the **name** of the test, and the body runs only if libtest was
also asked for exactly that test (`--exact` and that one filter). The parent
always re-runs the child with all three, so the child's own environment wins
over any leftover. Two more guards:

- the hook can't be set in the test run's process at all: in test builds,
  `install_panic_hook` asserts it is in such a child (checked before its
  `Once`, which a panic would poison); the other test that set the hook in
  the parent now runs in a child too, so a regression in its verdict fails
  the test instead of parking a thread in the hook;
- the parent reads the child's stdout and stderr on threads of their own, so
  a child that prints more than a pipe holds cannot block on its writes
  until the 60-second deadline kills it.

```mermaid
flowchart TD
    A[test body starts] --> B{OWN_PROCESS == this test's name<br/>and args are --exact this test?}
    B -- yes: the child --> C[install hook, run body] --> D["print pass line, process::exit(0)"]
    B -- no: the test run --> E[spawn self: --exact name, OWN_PROCESS=name]
    E --> F{child ended within 60 s?}
    F -- no --> G[kill it, fail the test]
    F -- yes --> H{exit 0 and pass line printed?}
    H -- yes --> I[test passes]
    H -- no --> J[fail with the child's output]
```

## What to take away

- Std calls the panic hook with its hook lock read-held; `set_hook` and
  `take_hook` need it for writing, and libtest takes the hook as its run
  ends. A hook that does not return hangs the binary after its last test.
- A test that must leave a process in a state the harness can't survive
  belongs in a child process with a deadline, and it should end that process
  itself (`process::exit`) before the harness's own cleanup.
- Gate "am I the child?" on something the parent sets per child (the test's
  name plus its own args), not on a variable that can leak into the whole
  run. A child-only `process::exit(0)` that runs in the parent turns a test
  suite into a silent early success.
- When stack samples name lines that don't match, the binary is not built
  from the tree you are reading; a reused build folder's reflog tells you
  which tree it was.
