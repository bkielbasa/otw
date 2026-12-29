---
program: satisfied2632.c
issues: [2632]
prints: "(#2632) Who ends a wait, and when: events, semaphores, mutexes and waitable timers signalled and at once unset, taken by the same thread or signalled again, with waiters for any and for all, alertable, with messages, suspended, in another process; a thread's and a process's end; the order of the waits"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/satisfied2632-windows.txt
---

# satisfied2632: `satisfied2632.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `satisfied2632.c` (`cl /MT satisfied2632.c user32.lib`), 64-bit and 32-bit, run by `satisfied2632.yml` on branch `ci-2632`, Windows Server 2025 and 2022 in a matrix | `CASE = RESULTS \| STATES (N of 10)`: what each waiter's wait of 500 ms returned, in the order they began (258: not released), what the signalling thread's own calls returned, and whether the two objects are signalled afterwards; each case ten times, a line for each answer | `crates/otw-win32-core/src/win32/testdata/satisfied2632-windows.txt`: the lines all four builds gave ten times out of ten, without the counts |

## Runs

- 52436257379 (2026-12-29): the four builds agree on 49 of the 52 cases,
  every time. The other three are waits for all, see below.

## What it showed

- The call that signals an object ends the waits for it, and takes what
  they take, before it returns: the thread that gave up a semaphore's
  count, a mutex or an auto-reset event does not get it back while another
  waits, and what it does next (ResetEvent, CancelWaitableTimer, a new
  time) changes nothing. An auto-reset event set twice releases two.
- The waits are gone through in the order they began, in whichever
  process. A wait for any of several ends for the object signalled first,
  not for the one with the lowest index, and leaves the others.
- A wait for all of two is not ended so. Set both and unset both at once
  and it mostly waits on (`all_set_reset`: 37 of 40 rounds); the thread
  that signalled can take the objects back (`all_auto_take`), and a wait
  for one of them that began later has it first (`all_waits_first_takes`).
  Its thread is only woken and looks for itself, so who is first varies:
  `semaphore_all_take` went to either in about half the rounds,
  `mutex_all_take` to the signalling thread in 37 of 40.
- A suspended thread is passed over, and so is an alertable wait with a
  call queued. Resumed, a thread takes what is signalled then, and
  otherwise waits behind those that wait already (`resumed_order`).
  Suspended after its wait was ended, it has its result.
- A waitable timer that came due has ended its waits, whatever it is set
  to afterwards.

Replayed by `crates/otw-win32-core/src/win32/sync/settle_tests.rs`.
