---
title: "The lock inside eprintln!: giving up a thread that was halfway through a log line"
date: 2026-12-14
issue: [372, 371, 366, 364]
tags: [runner, memory, locking, processes, testing]
description: "The headless runner gives up a host thread whose call cannot have a block it needs, but only if the thread holds no lock. Std's eprintln! formats while it holds standard error's lock, which nothing counted: a block refused inside a Display left every other thread that printed waiting for ever. Format first, then lock."
---

Two posts ago, OTW learned to end only one program when a block of memory
its call needs cannot be had
([#349](2026-12-11-ending-one-program-without-unwinding.md)). Neither the
bare-metal kernel nor the headless runner can unwind out of a failed
allocation, so they *give up* the thread serving the call: it is switched
away from (on bare metal) or put to sleep for good (on the runner), with
every frame on its stack left as it was. That is safe only while the thread
holds nothing anyone else will need. So both count the locks each thread
holds, and a thread holding one is never given up; the whole run stops
instead.

On the runner the count lives in `otw-platform`: every `Mutex` and
`RwLock` the library uses is std's, wrapped so that a hold is counted in a
thread-local ([#366](2026-12-11-freeing-what-a-given-up-program-held.md)).
Issue #372 is about a lock the wrappers never see.

## A lock std takes for you

`eprintln!("{}", x)` looks like one call. In std it expands to
`_eprint(format_args!(...))`, and that ends in `print_to`:

```rust
// std/src/io/stdio.rs (shape of it)
fn print_to<T: Write>(args: fmt::Arguments<'_>, global_s: fn() -> T, label: &str) {
    if print_to_buffer_if_capture_used(args) {   // a test's captured output:
        return;                                   //   Mutex<Vec<u8>>, locked, then write_fmt
    }
    if let Err(e) = global_s().write_fmt(args) { // Stderr::write_fmt: lock, then format
        panic!("failed printing to {label}: {e}");
    }
}
```

`Stderr::write_fmt` takes stderr's `ReentrantLock` and *then* runs the
formatting machinery, which calls each argument's `Display::fmt` with the
lock held. That is how std keeps a line whole when two threads print at
once. Under `cargo test` the capture buffer's `Mutex` takes its place, with
the same ordering. Neither lock is one of the library's, so neither shows up
in `locks_held()`.

So if a `Display` asks for a block while it formats (a program's name read
in full, a buffer turned into text) and the runner refuses that block, the
verdict sees a nested process's call, no fallible request and zero locks
held, and it gives the thread up. The thread falls asleep for good with
stderr's lock held. The next thread to print anything (and the runner logs
a lot) waits on that lock for ever:

```mermaid
sequenceDiagram
    participant A as thread serving the child's call
    participant E as std's stderr lock
    participant H as HostHeap (verdict)
    participant B as any other thread
    A->>E: eprintln!: lock
    A->>A: Display::fmt asks for 2 GiB
    A->>H: refused
    H->>H: nested call, 0 locks counted: end the program
    H->>A: sleep for good (stderr still locked)
    B->>E: eprintln!: lock
    Note over B,E: waits for ever
```

## Reproducing it

The kernel's unit tests run on `TestHeap`, which refuses any block over
1 GiB as the bare-metal heap would, and calls the runner's refusal hook
once a nested process is registered. That is enough for the whole failure
in one test, without a guest program:

```rust
struct Huge;
impl Display for Huge {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let block: Vec<u8> = Vec::with_capacity(2 << 30); // refused
        black_box(&block);
        f.write_str("huge")
    }
}

// on a thread serving a nested process's call:
eprintln!("[test] the program says: {}", Huge);
// then, on another thread, within 10 s:
eprintln!("[test] another thread prints after it");
```

With std's `eprintln!` (run with `--nocapture`, so the lock is stderr's
own), the output shows exactly where the thread stopped:

```
[test] the program says: [process] process 0x36600000 is ended: out of memory in KERNEL32.dll!OutputDebugStringA: a block of 2048 MiB could not be had
panicked at crates/otw-kernel/src/contain/host.rs:329:13:
a thread waits for the log's lock the given-up thread holds
test result: FAILED. 0 passed; 1 failed; ... finished in 10.07s
```

The first line is torn. `[test] the program says: ` had already been
written under the lock when `Huge` asked for its block. The verdict's own
"is ended" line got through only because stderr's lock is re-entrant and
the same thread already held it. Then that thread went to sleep for good,
and the second thread's line never came: the test failed at its 10-second
limit. (Under the test harness's default capture the lock is a plain
`Mutex`, not re-entrant, so the giving-up thread would have deadlocked on
its own line.)

## The fix: format first, then lock

The library already reaches std through `otw-platform` (every module says
`use crate::platform as std`), and every crate imports the platform's
macros with `#[macro_use] extern crate otw_platform`. On bare metal those
macros were already the platform's own. A `#[macro_use]` import shadows
the macros of the std prelude without an ambiguity error (checked with a
throwaway two-crate project first), so the platform now exports
`eprintln!`, `eprint!`, `println!` and `print!` with std too:

```rust
pub fn _print_err(args: fmt::Arguments<'_>) {
    let text = formatted(args);                // String: blocks asked for here, no lock held
    written(|| ::std::eprint!("{text}"));      // std's lock, writing bytes only; counted as held
}
```

The line is formatted into a `String` first, with nothing held: a block
refused there gives the thread up with nothing to leave behind. Only then
does std lock the stream, to write bytes that need no allocation (stderr is
unbuffered; stdout's line buffer was made when it was first used). For the
length of that write the hold is counted, so a refusal in there (a test's
capture buffer growing) makes the verdict say "a lock other programs need
is held" and stop the run rather than give the thread up. Std's
`print_to` still does the writing, so test output capture works as before.
The cost is one `String` per log line, next to a system call per line.

## The same week: a wait that went back to sleep (#371)

On bare metal, when a process is given up its sleeping threads are woken
(`wake_process`), so they come back to take the process's lock, find it
abandoned and stop; the last one to stop frees the process's memory
([#364](2026-12-11-freeing-what-a-given-up-program-held.md)). A wake is
only a hint, though. The platform's `Condvar::wait_while` checks its
condition again and, finding it unchanged, sleeps again. A thread in such a
wait with no time limit, waiting for something only the given-up thread
would have done, never reaches the lock, never counts as stopped, and the
memory stays taken.

Now the kernel looks after every wait: a task of a given-up process back
from a wait, holding none of the kernel's locks, stops right there
(`contain::stops_after_wake`, under the same rules as giving a thread up).
One case needed care: `parallel::run` sleeps while helper tasks work on a
job that lives on its stack. Stopping it there would let the stack be
freed under the helpers. A posted job now counts as a lock held, which
also stops the kernel from giving that thread up mid-job when a block is
refused.

## What it teaches

- "Holds no lock" means every lock, including the ones the standard
  library takes inside a macro. A count of your own locks is only as good
  as your coverage of who locks on your behalf.
- Where a lock can't be counted, move the work that can fail out from
  under it. Formatting is the part of printing that allocates; writing is
  not.
- A wake-up is a hint. Code that must act on "your process is gone" has to
  check after the wait, not count on the waiter's loop to notice.
- Memory that others are working on is a lock too, even when no `Mutex`
  guards it: count it like one.
