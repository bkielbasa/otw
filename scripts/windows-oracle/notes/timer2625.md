---
program: timer2625.c
issues: [2625]
prints: "What DispatchMessage takes of an exception raised in a timer's procedure: a fault, a debug break, a stack overflow, a C++ exception, one raised in an __except block, a filter or a __finally, in an inner timer's or a sent message's procedure, a longjmp out of it; which handlers are asked, in order, with and without the suppression; Set- and GetUserObjectInformation of index 7"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/timer2625-x64-windows.txt
  - crates/otw-win32-core/src/win32/testdata/timer2625-x86-windows.txt
---

# timer2625: `timer2625.c`

`cl /nologo /W3 /MT /TP /EHsc timer2625.c` for x86 and for x64
(`ilammy/msvc-dev-cmd`), workflow `timer2625.yml`, Server 2025 and Server
2022 in a matrix, from the throwaway branch `ci-2625`. Each case is a
process of its own; the workflow prints `exit CASE=CODE` after it. It goes
on from `msg2392.c`'s section `timers`.

## Runs

- 52429584269 (2026-12-29): did not compile.
- 52429961839 (2026-12-29): the cases sent a WM_TIMER for which no timer
  had been set. DispatchMessage then answers 0 and does not call the
  procedure; only `queued`, `window`, `ordinary` and `uoi` measured what
  they were for.
- 52430331459 (2026-12-29): with the timers set. The same on both systems.
  Between the widths: RaiseException's flags have 0x80 on x64, `cxx` and
  the Get calls (below).

## What it showed

- Taken by DispatchMessage, which answers 0 with the last error as it was:
  RaiseException's (noncontinuable too), an access violation, a division
  by zero, an illegal instruction, DebugBreak and int 3, a stack overflow
  and a C++ exception. The vectored handlers are asked, then the
  procedure's frames unwound. The filter round DispatchMessage, the
  continue handlers and the top-level filter are not asked. The second one
  goes as the first.
- A second stack overflow ends the process with 0xC0000005: the guard page
  is not put back. (A noexcept function's terminate() ends it too,
  0xC0000409, and a filter that raises again and again uses up the stack,
  0xC0000005.)
- One raised in the procedure's `__except` block or in its `__finally`
  while the first one unwinds is taken too, and the outer `__finally` runs
  once. One raised in a window procedure the timer's sent a message to is
  taken at the timer's DispatchMessage. A timer's procedure that dispatches
  another timer's: the inner DispatchMessage takes the inner one's.
- What the procedure handles itself never gets there; `longjmp` out of it
  runs its `__finally` and goes on where it jumped.
- `cxx`, x86: the destructor of the frame that threw is not run (built with
  /EHsc), the procedure's `__finally` is; the program's own `__except` runs
  both. So the 32-bit unwind has a record that is not the C++ exception's.
  On x64 both run.
- With the suppression off: the filter round DispatchMessage, then the
  `__finally`; with none there, the top-level filter, and the process ends
  with the exception's code.
- A window's message dispatched (`window`): its procedure's exception is
  never taken, whatever the suppression.
- An exception in ordinary code after one was taken ends the process with
  its code (`ordinary`).
- SetUserObjectInformation (A and W) of index 7: only for GetCurrentProcess's
  own handle and a length of 4, else FALSE with ERROR_INVALID_PARAMETER (a
  handle OpenProcess gave, a thread, an event, a window station, a desktop,
  none). Any value but 0 turns it on again. No buffer: an access violation
  in the call.
- GetUserObjectInformation of index 7 fails: x64 with a length needed of 0
  and ERROR_INVALID_FUNCTION for the process, ERROR_INVALID_PARAMETER for a
  window station or a desktop; x86 leaves both as they were.

## Not replayed

- `cxx`'s destructors: the program's own C++ frame handler decides from the
  record; OTW gives it STATUS_UNWIND's (32-bit) or the exception's (64-bit).
- `handled`, `continued`, `in_except`, `in_filter`, `cxx_caught`,
  `cxx_noexcept`, `overflow_twice`: nothing of DispatchMessage's.
- `no_timer`: OTW calls the procedure of any WM_TIMER (#2638).
- No buffer: OTW answers FALSE with ERROR_NOACCESS.
