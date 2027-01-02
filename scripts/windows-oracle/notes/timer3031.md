---
program: timer3031.c
issues: [3031, 3039]
prints: "The threads timer-queue timers, thread-pool timers and registered waits call back on: how many for one after another, what a callback leaves for the next, how long they stay, the process's end with only them left; the order of timers due together, periods shorter than the callback, changing and deleting timers that wait, run and have fired, from inside the callback too"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/timer3031-windows.txt
---

# timer3031: `timer3031.c`

`cl /nologo /W3 /MT timer3031.c ole32.lib user32.lib advapi32.lib`, x86 and
x64, Server 2025 and 2022, workflow `timer3031.yml` on the throwaway branch
`ci-3031`. Each round (`timer3031 ROUND`) has a process of its own.

## Runs

- 52718177526 (2026-12-30): every round ended. The kept lines are its, the
  parts of them that all four machines printed alike.

## What Windows does

- **One after another.** 20 one-shot timers, each made once the last was
  deleted, call back on one thread, with every WT_ flag (two threads with
  WT_EXECUTELONGFUNCTION), and so do 20 thread-pool timers and 20 waits.
  WT_EXECUTEINTIMERTHREAD has a thread of its own for all its timers. 20
  timers that only wait have no threads.
- **What stays on the thread**: TLS values, priority and priority boost,
  name, locale, error mode, rounding control, the COM apartment, the message
  queue, a mutex it owns. **What does not**: the last error is 0 and an
  impersonation is over.
- **Unused** the threads end together after 29 to 30 s.
- **The process's end.** The first thread's ExitThread(5) with only the
  pool's threads left ends the process at once, with code 5.
- **Due together.** Timers of the same due time call back in the reverse of
  the order they were made (20 times of 20, one after the other). Timers due
  10 ms apart come in the order they are due (17 to 20 of 20).
- **Late.** A period of 20 ms with a callback of 100 ms: five to seven
  callbacks at once, about 40 or 50 calls in a second; in the timer thread
  one at a time, 9 or 10. A thread-pool timer: seven at once.
- **Change** on a one-shot timer that fired is TRUE and does nothing, with
  a period too.
- **Delete** of one that waits or has fired: TRUE, an event given is set. Of
  one whose callback is under way: with NULL and with an event FALSE with
  ERROR_IO_PENDING, the event set when the callback has returned; from
  inside the callback the same. With INVALID_HANDLE_VALUE from inside the
  callback it waits for itself and never comes back. DeleteTimerQueueEx
  with NULL and with an event is FALSE with ERROR_IO_PENDING too while a
  callback runs.

## Not as OTW does it

`DeleteTimerQueueTimer` with `INVALID_HANDLE_VALUE` from inside the
callback returns `TRUE` rather than waiting for itself forever.

## Tests

`crates/otw-win32-core/src/win32/workers/kept_tests.rs`,
`crates/otw-win32-core/src/win32/workers/timers_tests.rs`.
