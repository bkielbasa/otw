---
title: "Which CPU am I, for two cycles: counting held locks, rdtscp and rdpid"
date: 2026-12-11
issue: [367, 349, 102]
tags: [performance, locking, kernel, qemu, profiling]
description: "Counting the locks each task holds made every kernel lock and unlock ask which CPU it runs on. Measured in a VM, that turned a 10-cycle lock into a 128-cycle one, up to 7 million times a second while Firefox starts. rdtscp was the cost, not the counting: rdpid reads the same register in under 2 cycles."
---

The bare-metal OTW kernel can end one program whose call cannot get the
memory it needs, instead of stopping the whole machine
([ending one program without unwinding](2026-12-11-ending-one-program-without-unwinding.md),
#349). It may do so only if the task serving that call holds no
kernel-wide lock, so every task counts the locks it holds: each
`SpinLock` and each of the library's `Mutex`es adds one when it is taken
and takes one away when it is given up.

```rust
pub fn note_lock(taken: bool) {
    let task = CURRENT[cpu()].load(Ordering::Relaxed);
    if !task.is_null() {
        let locks = unsafe { &mut (*task).locks };
        *locks = if taken { locks.wrapping_add(1) } else { locks.wrapping_sub(1) };
    }
}
```

An increment, a decrement, and a question: *which CPU am I on?* That
question was what made system calls slow once before
([the hand-off was cheap](2026-12-03-the-hand-off-was-cheap.md), #102):
reading the local APIC's id under KVM is a VM exit, a microsecond or two.
The answer then was to keep each CPU's index in `IA32_TSC_AUX` and read it
with `rdtscp`, which a hypervisor lets the guest run. #367 asked what
asking it on every lock now costs.

## Measuring it inside the kernel

A timing of Firefox's first start (the lock-heavy one: it imports ~1,800
certificates into a fresh profile) varies more from run to run than a few
per cent: four runs of the same three minutes had the busiest process
lock held 3-24 us a time and the kernel at 0.1-63% of the samples,
depending on which phase each ten-second report caught. A difference of a
few per cent drowns in that. So the measurement went into the kernel
itself, in two halves: what one call costs, and how often it is made.

A test build ran, on a task of its own, five seconds after boot, each of
these 2,000,000 times, seven times over, keeping the fastest round (`rdtsc`
around each loop, the kernel's other CPUs idle; QEMU/KVM, 4 vCPUs,
`-cpu host` on mini2's Zen 3):

| cycles per operation | before #349 | after #349 (`rdtscp`) | after, `rdpid` |
|---|---|---|---|
| `SpinLock` lock + unlock, counted | 7.7 | 128.1 | 35.2 |
| the same lock, not counted (the heap's) | 9.3 | 9.6 | 10.8 |
| library `Mutex` lock + unlock | 9.4 | 130.9 | 34.5 |
| `note_lock` taken + given up | 0 | 106.0 | 32.8 |
| `cpu_index()` | 56.3 | 52.6 | 3.9 |
| `rdtscp` alone | 54.7 | 51.3 | 50.7 |
| `rdpid` alone | | | 1.6 |

A lock that cost ten cycles cost 128. Of the 118 added, 106 are
`note_lock`, and of those, two `cpu_index()` calls are ~105: the counting
itself is nothing, finding the counter was everything. `rdtscp` waits for
the instructions before it and reads the time-stamp counter, which a
hypervisor offsets for the guest; the processor number in TSC_AUX comes
along for free, but the counter is the price.

The second build counted the calls (a per-CPU counter, read every ten
seconds) through the same Firefox start:

```
[m367] note_lock calls: 767658 in 10001 ms       (desktop, idle)
[m367] note_lock calls: 37818990 in 10001 ms     (Firefox starting)
[m367] note_lock calls: 73114817 in 10001 ms     (certificate import)
[m367] note_lock calls: 53102312 in 10001 ms
[m367] note_lock calls: 4875086 in 10002 ms      (Firefox idle)
```

At the busiest, 7.3 million calls a second at ~53 cycles each is 390
million cycles a second: an eighth of one 3.2 GHz CPU spent asking which
CPU it is, on top of the same question asked by everything that looks for
the running task (the lock's owner, the thread id, the TEB).

```mermaid
flowchart LR
    A["7.3 M note_lock / s<br/>(Firefox's import)"] --> B["x 53 cycles<br/>(rdtscp under KVM)"]
    B --> C["~390 M cycles/s<br/>~12% of one CPU"]
    A --> D["x 16 cycles<br/>(rdpid)"]
    D --> E["~120 M cycles/s<br/>~4% of one CPU"]
```

## rdpid

`rdpid` (CPUID leaf 7, ECX bit 22; Intel since Ice Lake, AMD since Zen 2)
reads TSC_AUX and nothing else. The kernel already writes each CPU's index
there for `rdtscp`, so it is a different instruction for the same
register: 1.6 cycles in the guest, against 51. `cpu_index()` went from
52.6 cycles to 3.9, a counted lock from 128 to 35, and everything else that
looks for the running task got cheaper with it. Where the CPU has no
`rdpid` the kernel uses `rdtscp` as before, and where it has neither, the
APIC id.

The choice is a function of four CPUID values
(`baremetal/src/arch/x86_64/index_source.rs`), so the host tests it:
`rdpid` when both are there, `rdtscp` without `rdpid` (or without leaf 7),
the APIC id without `rdtscp` (TSC_AUX is written only where `rdtscp` says
the register exists).

A counted lock is still 25 cycles dearer than one that is not; at the
busiest that is ~4% of one CPU of four. Getting it to nothing would need
the running task without any per-CPU lookup (a register holding it, which
on x86_64 means `swapgs` on every entry, as GS holds the program's TEB),
which was not worth it at that size. The ARM64 kernel keeps its index in
`TPIDR_EL1`, one `mrs`, and needed nothing.

## What it teaches

"It runs without a VM exit" is not "it is cheap". `rdtscp` was chosen to
avoid a microsecond, and it did; at 50 cycles it was still the largest
part of a lock once a lock started asking for it. A cost per call times
calls per second, both measured where the code runs, answers "does it
matter?" when an end-to-end timing is too noisy to: here, an eighth of a
CPU that no Firefox timing could have shown.
