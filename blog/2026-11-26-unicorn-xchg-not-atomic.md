---
title: "XCHG is always atomic, except in Unicorn: lost wake-ups in a multi-CPU emulator"
date: 2026-11-26
issue: []
tags: [emulation, unicorn, qemu, concurrency, testing]
---

OTW runs Windows programs natively on its own bare-metal kernel, but for
tests and debugging it also has a headless runner on Linux that executes
the same Win32 code with programs on an emulated CPU, using the Unicorn
engine (a library built from QEMU's TCG). When the runner learned to give
each thread of a 64-bit program a CPU and a host thread of its own (opt-in
at first, `OTW_PARALLEL_THREADS=1`), several Unicorn instances started
executing threads of one guest process at once over shared host memory.

That is not something Unicorn is normally used for, and it found a bug in
it. There was no GitHub issue for this one; the evidence is the commit
(0098e89) and the notes OTW keeps on its vendored copy of Unicorn
(`vendor/unicorn-engine-sys/OTW.md`).

## The symptom

Locks built on `xchg` lost wake-ups: with threads on several emulated CPUs,
a waiting thread could miss the release that should have woken it.

## Background: locked instructions in TCG

On x86, `xchg` with a memory operand is **always** atomic; it has an
implicit `LOCK`. Spin locks and many lock-free algorithms rely on that: a
thread does `xchg [lock], 1` and checks whether the old value was 0.

QEMU's TCG translates guest atomics into calls to helpers in
`accel/tcg/atomic_template.h`. In normal QEMU, with several vCPUs running in
parallel, those helpers use host atomics. Unicorn runs one CPU per engine
and does not expect two engines to share memory. OTW's first change to its
vendored Unicorn (with the parallel-threads commit) made `curr_cflags()`
return `CF_PARALLEL` so that locked instructions such as `lock cmpxchg` and
`lock xadd` are translated to host atomics.

But in Unicorn's copy of the template, the exchange helper itself was a
plain load and a plain store:

```c
ret = *haddr;
*haddr = val;
```

Two emulated CPUs could both read 0 and both write 1, and both believe they
had taken the lock. Or one CPU's store could be lost under another's: a
release written by one thread overwritten by a stale exchange on another,
which is exactly a lost wake-up.

The read-modify-write helpers built from a macro in the same file (used,
per OTW's notes, for the min/max operations) had the same problem: a plain
load, compute, plain store.

## The fix

Use host atomics, as upstream QEMU does for parallel vCPUs:

```c
/* OTW: atomically (Unicorn had a plain load and store here). */
ret = __atomic_exchange_n(haddr, (DATA_TYPE)val, __ATOMIC_SEQ_CST);
```

and for the read-modify-write helpers a real compare-and-swap loop:

```c
/* OTW: compare-and-swap (Unicorn had a plain load and store). */
cmp = __atomic_load_n(haddr, __ATOMIC_RELAXED);
do {
    old = cmp; new = FN(old, val);
} while (!__atomic_compare_exchange_n(haddr, &cmp, new, false,
             __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST));
```

The byte-swapped variant of `xchg` (for the opposite-endian case) got the
same treatment. The same commit also added a 64-bit threading test program,
`THREADS64.EXE`, and its test `tests/threads64_vm.rs`, and fixed a smaller
race in OTW's own runner: worker threads are now counted from the moment
they are started (an atomic `live_workers`), not from when their CPU exists,
so "are other threads running?" no longer answers "no" in between.

## Other emulator patches worth knowing about

The same notes file records the other changes OTW made to Unicorn so that
it could run a browser for minutes at a time. One is worth mentioning here
because it is equally hard to find: API calls in OTW can run guest code
(callbacks, other threads) nested inside a code hook. If that nested code
fills Unicorn's translation buffer, the buffer is flushed and refilled, and
the hook's helper returned into the overwritten translation it had been
called from. The host process ran garbage and died with SIGSEGV or SIGILL
after minutes of Firefox, or at once with a small buffer (commit 62ed935).
The helper now notices a flush made during its callbacks and goes back to
the CPU loop instead.

## What it teaches

- **An emulator's "atomic" path is only as atomic as its least-used
  helper.** `lock cmpxchg` was handled, but the implicitly locked `xchg`
  went through a different helper that had never needed to be atomic in a
  single-CPU embedding.
- **Implicit locking is easy to miss.** `xchg` with memory has no `LOCK`
  prefix in the bytes, which is precisely why it is easy to overlook when
  auditing for atomicity.
- **Reusing an emulator outside its design envelope means owning its
  bugs.** OTW vendors Unicorn and documents every change in one file, so
  the next person debugging a lost wake-up knows where the emulator's
  guarantees came from.
