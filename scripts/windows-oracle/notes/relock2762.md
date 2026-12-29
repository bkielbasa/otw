---
program: relock2762.c
issues: [2762]
prints: "how often a mutex made of an interlocked word and an auto-reset event is given back and taken again by its holder before a thread waiting for it has it, by how long it is free, on free and busy processors, with and without the waiter's priority boost, and the time from SetEvent to the waiter's return"
kept_as: []
---

# relock2762

| Program | Prints | Kept as |
| --- | --- | --- |
| `relock2762.c` (`cl /O2 /MT relock2762.c`, x64), run by `relock2762.yml` on a branch of its own | `SETTING gap G = MEDIAN MOST LOST, woken MEDIAN MOST us`: 15 rounds; the holder has the lock for 5 ms, gives it back, takes it again G microseconds later; how many times until the waiter had it (given up after 400), and the microseconds from SetEvent to the waiter's return. `free`: the other processors have nothing to do; `busy`: a thread of the same priority spins on each. `boost`: the waiter's priority boost is on, as it is for every thread | the lines below |

Run: 52565660842, Windows Server 2025 and 2022, x64, 4 processors;
branch `ci-2762` (deleted). The lines that decided OTW's design, as
printed:

Windows Server 2025:

```
free boost gap 0 = 87 400 1, woken 15 61 us
free boost gap 5 = 14 30 0, woken 14 172 us
free boost gap 10 = 1 1 0, woken 15 95 us
free boost gap 20 = 1 1 0, woken 24 74 us
busy boost gap 0 = 1 7 0, woken 4 436 us
busy boost gap 5 = 1 4 0, woken 9 346 us
busy boost gap 20 = 1 1 0, woken 24 47 us
busy noboost gap 5 = 400 400 14, woken 16545 33380 us
busy noboost gap 20 = 400 400 8, woken 16477 35749 us
```

Windows Server 2022:

```
free boost gap 0 = 139 400 1, woken 27 351 us
free boost gap 5 = 68 400 1, woken 26 355 us
free boost gap 10 = 2 37 0, woken 26 290 us
free boost gap 20 = 1 2 0, woken 24 182 us
busy boost gap 0 = 1 7 0, woken 4 390 us
busy boost gap 5 = 1 7 0, woken 8 324 us
busy boost gap 20 = 1 1 0, woken 22 45 us
busy noboost gap 5 = 400 400 15, woken 107516 203119 us
busy noboost gap 20 = 400 400 14, woken 106421 203589 us
```

What it shows:

- Nobody hands the lock over: with the other processors free, a holder
  that takes it again at once keeps it for tens of turns. A lock free for
  10 to 20 microseconds is enough for the waiter, which runs about that
  long after SetEvent.
- With every processor busy the waiter has the lock after the first time
  it is given back, even with no gap: its boost puts it on a processor
  before the holder goes on. Without the boost it mostly never gets it.

OTW wakes a thread in 100 microseconds or more and has no boost, so the
thread that sets such an event lets the thread it released go first
(`crates/otw-win32-core/src/win32/sync/turn.rs`, `turn_tests.rs`).
