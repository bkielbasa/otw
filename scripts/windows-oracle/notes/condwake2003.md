---
program: condwake2003.c
issues: [2003]
prints: "(#2003) Which thread WakeConditionVariable wakes when the waker sleeps on the same variable next, with SRW locks and critical sections, and whether a wake nobody waits for is kept (also WakeByAddressSingle's)."
kept_as: []
---

# condwake2003: `condwake2003.c`

`cl /nologo /W3 condwake2003.c synchronization.lib` for x64 and x86,
workflow `condwake2003.yml`, Server 2025 and Server 2022 in a matrix, from
the throwaway branch `ci-2003`.

At the end of a brush stroke GIMP 3's first thread wakes its paint thread
and, the lock still held, sleeps on the same condition variable itself.

## Runs

- 52406059083 (2026-12-29): all four printed the same, each case 100 times
  out of 100. The few lines are told here and pinned by
  `sync/wake_order_tests.rs`.

## What it showed

- A single wake is for a thread asleep when it is made: the waker that
  sleeps next is never woken by it (its sleep times out), the other always.
- Two wakes of one sleeper wake that one; the second is lost.
- Two wakes of two sleepers wake both.
- A wake nobody waits for is not kept, of a condition variable or an
  address.
