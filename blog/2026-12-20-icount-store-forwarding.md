---
title: "A 16-bit store and a 32-bit load: why counting instructions QEMU's way made a guest loop 2.4 times slower"
date: 2026-12-20
issue: [1107]
tags: [emulation, performance, qemu, unicorn, machine-code, scheduling]
description: "Adding a deterministic instruction budget to a TCG-based emulator, copied from QEMU's -icount, slowed a tight guest loop from 1.4 s to 3.3 s. The cause was not the extra instructions but store-to-load forwarding: a 16-bit store followed by a 32-bit load of the same word. A budget word of its own brought it to 1.5 s."
---

If you emit code that keeps a counter in memory and checks it at the top
of every basic block (an instruction budget in a JIT, a fuel counter in
a WebAssembly engine, a safepoint poll), the width of your loads and
stores matters more than their number. This cost us a factor of 2.4
before we looked.

## The problem being solved

OTW's headless runner runs a Windows program's threads in turns on one
emulated CPU (Unicorn, QEMU's TCG). Threads changed places when one
waited or made an API call. A thread spinning in its own code,

```c
for (;;) InterlockedIncrement(&spins);
```

made no call, so nobody else ever ran, and a process whose main thread
waited for that counter hung. The fix is a time slice, and we wanted it
counted in guest instructions rather than host time, so that a run is
reproducible: the same program switches threads at the same
instructions every time.

## QEMU already does this

QEMU's `-icount` mode puts a budget in the low 16 bits of a 32-bit word,
`icount_decr`, whose high 16 bits are the "please exit" flag another
thread can set. Every translated block starts with:

```
count = load32 [icount_decr]
count = count - <instructions in this block>
if (count < 0) goto exit
store16 [icount_decr.low] = count
```

One load, one compare-and-branch that was there anyway for the exit
request, a subtract and a 16-bit store. The 16-bit store is deliberate:
it must not overwrite the high half, which another thread may set at
any moment.

Unicorn has the same word and the same check, without the budget. We
added the subtract and the store.

## The measurement

A guest program that counts to 10^9 in a loop of one small block:

| | time |
|---|---|
| no budget | 1.4 s |
| budget, QEMU's layout | 3.3 s |

That is 1.4 ns a round before and 3.3 ns after: 1.9 ns for a subtract
and a store, more than the whole loop took without them.

## The cause

The block is a loop, so the `store16` at the top of one iteration is
followed, a few instructions later, by the `load32` of the same word at
the top of the next. The CPU would normally satisfy that load straight
from the store buffer. It cannot here: the load is wider than the store
that covers part of it, so there is no single buffered store holding
all the bytes. The load has to wait until the store has left the store
buffer for the cache, on every iteration, in a dependency chain that
every block now sits on.

We did not read performance counters to see the stalls. The experiment
below is the evidence: one more load, the same subtract, and a store of
32 bits where there were 16, and the 1.9 ns became 0.1.

```mermaid
sequenceDiagram
    participant B as block N
    participant SB as store buffer
    participant C as L1 cache
    participant B2 as block N+1
    B->>SB: store16 icount_decr.low
    B2->>SB: load32 icount_decr ?
    SB--xB2: only 2 of the 4 bytes are here: no forwarding
    SB->>C: (store retires)
    C->>B2: load32 completes, late
    Note over B2: subtract, branch, store16 ... and again
```

QEMU's `-icount` emits the same pair of accesses.

## The fix

Give the budget a word of its own, loaded and stored whole, and fold it
into the existing check:

```
req    = load32 [icount_decr]        ; exit request, as before
budget = load32 [budget]
budget = budget - <instructions>
store32 [budget] = budget
if ((req | budget) < 0) goto exit
```

One more load than QEMU's version, and the store now happens before the
branch (the exit path adds the block's instructions back, since none of
them ran). The store and the next block's load are the same width, so
forwarding works; and nobody else writes the budget word, so there is
no race to protect a half of it from. The word sits right after
`icount_decr`, at a small fixed offset from the register the generated
code keeps the CPU state in.

| | time |
|---|---|
| no budget | 1.4 s |
| budget, QEMU's layout (16-bit store, 32-bit load) | 3.3 s |
| budget in its own 32-bit word | 1.5 s |

About 7% on the worst case we could build (a loop of one tiny block).
Engines that never get a time slice (one CPU per guest thread) do not
emit it at all.

A 32-bit budget also removed the 65,535-instruction ceiling of the
16-bit one, and with it the "refill" bookkeeping: the slice is simply
the budget.

## What it teaches

- Store-to-load forwarding needs the store to cover the load. A narrow
  store followed by a wider load of the same location is the classic
  way to defeat it, and it is easy to write when the two halves of a
  word have different owners.
- When a hot-path change costs several times what its instruction count
  suggests, look at memory dependencies before looking at the
  instructions.
- Measure the worst case on purpose. A one-block loop made a cost
  unmissable that a large program would have spread thin.
