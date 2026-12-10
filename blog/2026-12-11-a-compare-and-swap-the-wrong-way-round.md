---
title: "A compare-and-swap the wrong way round: Unicorn's atomics under MSVC"
date: 2026-12-11
issue: [295, 331]
tags: [unicorn, emulation, concurrency, locking, testing, debugging]
description: "OTW's tests passed on Linux and macOS and lost a third of a guest's locked increments on a Windows CI runner. Unicorn's MSVC-only code swapped the operands of every compare-and-swap and did every atomic in 32 bits; fixing that exposed a truncated pointer that aborted the test process."
---

OTW runs Windows programs on its own kernel, and on a developer's machine
it can also run them in a test runner built on
[Unicorn](https://www.unicorn-engine.org/), the CPU emulator cut out of
QEMU. The test suite runs on Linux, macOS and, since #295, Windows hosts in
GitHub Actions. Getting the Windows host green took four rounds. The first
three were plumbing:

- MSVC has no `__ATOMIC_SEQ_CST`, which OTW's earlier fix to Unicorn's
  `xchg` (see [XCHG is always atomic, except in Unicorn](2026-11-26-unicorn-xchg-not-atomic.md))
  used.
- A few calls are Unix-only (`mmap`, an inode number, `lockf`).
- A bare `bash` on Windows finds `System32\bash.exe`, which is WSL, before
  Git's bash. Rust's `Command` searches System32 before `PATH`, and the CI
  image has no Linux installed: "Windows Subsystem for Linux has no
  installed distributions".

The fourth was a real bug, and only Windows could show it.

## The symptom

`locked_increments_on_parallel_cpus_are_not_lost` runs a small 64-bit
program whose four threads each take a one-byte lock 20 000 times: `lock
cmpxchg` to take it, `xchg` to drop it, the same shape as Rust's standard
mutex. Each thread runs on a CPU of its own, so Unicorn translates locked
instructions into host atomics. The program's exit code is the counter.

| host | exit code |
|---|---|
| Linux x86_64, Linux ARM64, macOS ARM64, macOS x86_64 | 80000 |
| Windows x86_64 (MSVC build of Unicorn) | 53291 |

A third of the increments were lost, so two threads were inside the lock
at once.

## The cause

Unicorn builds with GCC/Clang on Unix and with MSVC on Windows, and its
QEMU has an `#ifdef _MSC_VER` branch for the atomics. The guest's
`lock cmpxchg` becomes `helper_atomic_cmpxchgl_le`, which on MSVC was:

```c
ret = atomic_cmpxchg__nocheck((long *)haddr, cmpv, newv);
/* include/qemu/atomic.h, MSVC: */
#define atomic_cmpxchg(ptr, old, new) ((InterlockedCompareExchange(ptr, old, new)))
```

`InterlockedCompareExchange` takes `(Destination, Exchange, Comparand)`:
the new value comes second. The macro passed the expected value there.
And every size went through `(long *)`, 32 bits, so a one-byte lock was
compared and written as four bytes.

```mermaid
sequenceDiagram
    participant A as CPU 1 (lock cmpxchg [lock], 0 → 1)
    participant M as lock byte
    participant B as CPU 2 (lock cmpxchg [lock], 0 → 1)
    Note over M: lock = 0 (free)
    A->>M: InterlockedCompareExchange(p, 0, 1): compare with 1, store 0
    M-->>A: found 0 ≠ 1, no store; returns 0
    Note over A: returned 0 = expected 0: "I took it"
    B->>M: the same call
    M-->>B: returns 0
    Note over B: "I took it" too: both in the lock
```

Because the call returned the old value, and the old value was the one the
guest expected, both CPUs believed they had won. The add/and/or/xor helpers
had the second problem without the first: `InterlockedAdd` on a `long *`
whatever the guest's operand size.

## The fix

OTW's `qemu/include/qemu/otw-atomic.h` already had size-exact `otw_casN`
and `otw_xchgN` (`_InterlockedCompareExchange8/16/…/64` with the operands
in the right order). Now `cmpxchg` uses them on every compiler, and on MSVC
the read-modify-write helpers are compare-and-swap loops of the element's
own size:

```c
cmp = otw_load4(haddr);
for (;;) {
    new = OTW_OP_fetch_add(cmp, val);
    seen = otw_cas4(haddr, cmp, new);
    if (seen == cmp) break;
    cmp = seen;
}
```

## The bug the fix uncovered

The next CI run got further and then the whole unit-test process died
half a second in with `0xC0000409` (a fast-fail abort), next to
`another_threads_stop_ends_a_busy_loop`.

The same swapped `InterlockedCompareExchange` had been used to claim a
translated block's jump slot (`tb->jmp_dest[n]`, compared with NULL). With
the operands reversed it never stored anything, so the slot stayed NULL
and nothing ever read it. Fixing that compare-and-swap filled the slot,
and two more MSVC branches came to life: `atomic_or_fetch` and
`atomic_and` on the slot, both `Interlocked*` on a `long *`. Unlinking a
block read back the low 32 bits of a pointer, and QEMU's
`g_assert(ptr_locked == 1 && …)` aborted the process.

```mermaid
stateDiagram-v2
    [*] --> Swapped: before
    Swapped: CAS reversed → jmp_dest stays NULL
    Swapped --> Harmless: or/and on NULL never matter
    [*] --> Fixed: after the CAS fix
    Fixed: jmp_dest holds a 64-bit pointer
    Fixed --> Truncated: 32-bit InterlockedOr/And
    Truncated --> Abort: g_assert fails (0xC0000409)
    Fixed --> Whole: _InterlockedOr64/_InterlockedAnd64
    Whole --> [*]
```

The slot is now marked and cleared with `_InterlockedOr64` and
`_InterlockedAnd64`.

## What it teaches

- Two bugs can hide each other. The reversed compare-and-swap made the
  32-bit or/and harmless; fixing one alone turned a silent race into a
  crash.
- A test that counts is worth more than one that only finishes: the lost
  increments were visible as a number, 53 291 instead of 80 000.
- Compiler-specific branches in a vendored dependency are code nobody runs
  until a new host does. Every OTW change to Unicorn is listed in
  `vendor/unicorn-engine-sys/OTW.md`.

The ARM64 guest tests are still off on Windows hosts: their build and an
App Center run need more work there (#331). Windows ARM64 itself waits on
Unicorn's x86-only MSVC build (#297).
