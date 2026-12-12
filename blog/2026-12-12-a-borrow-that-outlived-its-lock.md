---
title: "A borrow that outlived its lock: Rust's tail-expression temporaries and a desktop that looked at Firefox"
date: 2026-12-12
issue: [387]
tags: [kernel, concurrency, locking, firefox, debugging, testing]
description: "Once in about ten Firefox runs, OTW's kernel stopped with \"RefCell already borrowed\" at the first line of a program's system call. Nothing in the program's own code held the borrow: the desktop did. One closure ended in an expression that borrowed the program's state, and Rust drops such a borrow after the closure's lock guard."
---

OTW runs Windows programs on its own kernel. Each Windows process has
its Win32 state (windows, handles, heaps and so on) in one
`RefCell<SharedState>`. A `RefCell` is not thread-safe, so the
process also has a lock, the *subsystem lock* (`kernel::lock::BigLock`).
A thread takes it on its way into a system call and gives it back when it
returns to program code. The desktop, which runs as a kernel task of its
own, takes the same lock whenever it looks at a program (its windows, its
input queue). It takes it *urgently*, ahead of the program's own threads.

## The symptom

While Firefox started its GPU process on a 4-CPU VM, the kernel stopped:

```
OTW kernel: process 0x1134 starts alongside 0x1004: "C:\ff\firefox.exe" -contentproc ...
Crash Annotation GraphicsCriticalError: |[G0][GFX1-]: Failed to get D3D11VideoDevice: 0x80004002
OTW kernel: stopped: panicked at src/win32/procs/mod.rs:426:37:
RefCell already borrowed (in OTW_DYNAMIC!slot993)
```

Line 426 is the first statement of `procs::tick`. That function is the
first thing every system call does (`ApiContext::call_subsystem`): it
counts the call with `ctx.shared.borrow_mut()`. "Already borrowed"
means some other `Ref` of the process's state was alive at the very start
of a call, before the call itself had borrowed anything. It happened once
in about ten runs of the same setup.

## Ruling out the usual suspects

The panic says that someone held a borrow. Usually that someone is the
same thread, one frame further out, or another thread of the same process
that let the lock go too early. These were checked first, from the code:

- **Callbacks with a borrow held.** The subsystem calls program code
  (window procedures, exception handlers, DllMain) in the middle of a
  call. If it did so while holding a `Ref`, the program's nested call
  would fail in `tick`. A scan of every `call_guest*` site, and every
  call passed the program's memory, for a live `shared.borrow()` guard
  found one such case. `DefSubclassProc` for a window with no
  subclasses held its lookup's borrow across `DefWindowProc`, whose own
  `borrow_mut` failed every time. That is a real bug, fixed with this
  one, but it fails on every such call and does not involve `tick`.
- **Waits with a borrow held.** `lock::unlocked` gives the lock up
  around a sleep. It only logs if the state is in use at that point.
  None of its callers hold a borrow.
- **Work done without the lock.** Lockless calls (clocks, the C runtime's
  heap) only touch the thread's stack and the heap's own mutex. Draws done
  off the lock (`slow::rendering`) check `try_borrow_mut()` first.
  `terminated()` refuses to look at the state without the lock.
- **The scheduler and the SSE kernel.** A task queued twice would give
  two CPUs the same thread id, and the lock is re-entrant by thread id.
  Registers clobbered across a switch or an interrupt would break any
  invariant. The scheduler only queues a task once it is off its stack.
  The interrupt stubs save the full XSAVE state. The asm entry points are
  `extern "sysv64"`, so the Win64-ABI kernel saves xmm6-15 around them.

All of these looked at the process's own threads. The desktop also
borrows that state.

## The root cause

When a program takes the foreground (its window is activated), the
desktop moves it to the front of its list. To find it, it asks each
running program for its pid:

```rust
let Some(at) = list.iter().position(|r| {
    let Some(_hold) = look(&r.lock, Look::Other) else { return false };
    unsafe { &*r.shared }.borrow().pid == fg.pid
}) else { return };
```

The closure looks right: take the lock, read one field, return. But its
last line is a *tail expression*, and it creates a temporary `Ref`.
Before the 2024 edition, Rust drops the temporaries of a block's tail
expression **after** the block's own variables. This is the rule behind
the well-known E0597 note "a temporary with access to the borrow is
created here ... and the temporary is dropped ... after `x` is dropped".
So `_hold` (a local variable) is dropped first, which gives the lock up,
and only then the `Ref`. The compiler did not object because the `Ref`
borrows through a raw pointer, not through `_hold`.

The desktop does this for every program in front of the one that took
the foreground, and Firefox's GPU process was one of them. That process
was starting at the time, with a dozen threads making calls. Some of
them spin for the lock (for 40 µs, before they sleep) while the urgent
desktop holds it:

```mermaid
sequenceDiagram
    participant D as Desktop task (CPU 0)
    participant L as GPU process lock
    participant T as GPU process thread (CPU 2)
    participant S as RefCell<SharedState>
    T->>L: acquire (spins: the desktop holds it)
    D->>S: borrow() (flag = 1)
    Note over D: closure's tail expression: pid == fg.pid
    D->>L: _hold dropped: release, wake the waiter
    L-->>T: taken
    Note over D: interrupt / vCPU preempted
    T->>S: procs::tick: borrow_mut()
    S-->>T: flag is 1: panic "RefCell already borrowed"
    D->>S: Ref dropped (flag = 0), too late
```

On a normal run the desktop drops the `Ref` a few instructions after
`release()` returns. The thread that wakes up for the lock still has to
come back from `acquire`, restore its call state and dispatch its call
before it reaches `tick`. To lose that race, the desktop has to be
delayed in that gap: by a timer interrupt, or by the host taking away the
VM's virtual CPU. That is rare, so the crash came about once in ten
runs.

The same window caused a quieter bug as well. A thread that gets the
lock back restores its own last error and thread id
(`keep_call_state`'s `restore`). That restore does
`try_borrow_mut()` and does nothing if the state is borrowed, so the
thread could have gone on with another thread's last error.

## The fix

The guard and the borrow now come together, in that order, from
`Hold::look_at` (and `look_at_mut`):

```rust
pub struct Looked<'a, T> {
    state: std::cell::Ref<'a, T>,   // dropped first
    _hold: Hold,                    // then the lock
}
```

Struct fields are dropped in declaration order. However a `Looked` is
used (bound to a variable, used as a temporary in a tail expression, or
returned), the borrow is given back before the lock. The desktop's
helpers `look_state` and `look_state_mut` return these, and every place
where the desktop looks at a program now uses them. Before, each place
had written `let Some(_hold) = look(..); let shared = ...borrow();` by
hand. The foreground lookup became:

```rust
look_state(r, Look::Other).is_some_and(|shared| shared.pid == fg.pid)
```

The log-off path (`ending.rs`) used `let _hold = look(..)`, an `Option`,
and borrowed even when it was `None` (the program had been given up).
It now skips such a program.

As a backstop, a `Hold` that gives back the last hold of a lock checks
the process's in-use test first. If the state is still borrowed at that
point, the kernel logs
`[lock] a hold given back while the process state is in use` once. A
borrow that outlives its lock now shows up in the log the first time it
happens, instead of in a crash one run in ten.

## Pinning it

The unit tests in `kernel::lock` use a lock with an in-use check over a
`RefCell<u32>`, as the kernel's runner sets one up:

- `a_borrow_in_a_blocks_last_expression_outlives_a_hold_written_out`
  writes the old pattern out and checks that the hold went back with the
  state still borrowed. With the borrow in a statement instead, it did
  not. This test pins the language rule. A move to the 2024 edition would
  flip it, and that is worth knowing.
- `a_state_looked_at_is_given_back_before_the_lock` uses `look_at` as a
  temporary, as a closure's tail expression and mutably, and checks that
  the state was free each time the lock went.
- `the_thread_that_takes_the_lock_next_finds_the_state_free` has a
  second thread wait for the lock while the desktop looks. Once that
  thread has the lock, it borrows the state at once, as `procs::tick`
  does.
- `a_process_given_up_is_not_looked_at` checks that a given-up program
  gives `None` and stays unborrowed.

## What it teaches

A lock guard and a borrow of the data it protects are two separate
values, and Rust drops them in an order you do not write down. In a
block's tail expression, temporaries go after the variables. The borrow
checker catches this when the borrow goes through the guard (as with a
`MutexGuard`). It cannot catch it when the guard and the data are only
linked by convention, as with a raw pointer to a `RefCell` and a lock
kept beside it. When the protection is a convention, give it a type: one
value that holds both, with its fields in the right order.
