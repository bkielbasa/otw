---
program: pulse2536.c
issues: [2536]
prints: "(#2536) Whom PulseEvent releases: one, two or three waiters of a manual- and an auto-reset event, waits for any and for all, MsgWaitForMultipleObjectsEx with and without MWMO_WAITALL, alertable waits, a suspended waiter, a waiter in another process; SetEvent and ResetEvent right before or after the pulse; NtPulseEvent's previous state"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/pulse2536-windows.txt
---

# pulse2536: `pulse2536.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `pulse2536.c` (`cl /MT pulse2536.c user32.lib`), 64-bit and 32-bit, run by `pulse2536.yml` on branch `ci-2536`, Windows Server 2025 and 2022 in a matrix | `CASE = RESULTS \| STATES (N of 10)`: what each waiter's wait of 500 ms returned, in the order they began (258: not released), and whether the two events are set afterwards; each case ten times | `crates/otw-win32-core/src/win32/testdata/pulse2536-windows.txt`: all lines of the 64-bit Server 2025 output, without the counts |

## Runs

- 52422784561 (2026-12-29): the four builds gave the same lines, every
  case the same ten times out of ten.
- 52423598859 (2026-12-29): the same, with ten more waits for all (the
  first run had set the other event only just before the pulse).

## What it showed

- A manual-reset event's pulse releases all that wait, an auto-reset
  one's the one that has waited longest, in whichever process; the event
  is unset afterwards. With nobody waiting it is lost.
- A pulse never ends a wait for all of two or more things, though the
  others are signalled, long before or just before, however often it is
  pulsed; nothing is taken, and the next waiter gets an auto-reset
  event's pulse. (SetEvent ends the same wait. A wait "for all" of one
  object is ended.) MWMO_WAITALL's wait for one event and input is one
  for two things.
- What was signalled before the pulse has ended its waits before it: a
  wait for any of two, the other one set first, ends for that one, and
  the pulse is the next waiter's. What comes after the pulse (SetEvent,
  ResetEvent, a message, a call queued, a suspension) changes nothing.
- A suspended thread is passed over and waits on once resumed; so is an
  alertable wait with a call queued before the pulse.
- SetEvent and ResetEvent right after it release the waiters just so: all
  of a manual-reset event's, one of an auto-reset one's.
- NtPulseEvent's previous state is the event's before the call; NULL is
  fine.

Replayed by `crates/otw-win32-core/src/win32/sync/pulse_tests.rs`.
