---
title: "A signal is a filter: how signal(SIGSEGV) works on Windows, and why dividing by zero is not SIGFPE"
date: 2026-12-11
issue: [332]
tags: [seh, msvcrt, kernel32, testing]
description: "Windows has no signals, yet signal(SIGSEGV, handler) catches access violations: the C runtime's __except round main looks the exception up in a table and calls the handler. OTW's C runtime kept the handlers and never looked. The table also explains a classic surprise: an integer division by zero is not in it, so it never raises SIGFPE."
---

OTW runs Windows programs on its own kernel. The previous post,
[The filter behind the C runtime](2026-12-10-the-filter-behind-the-c-runtime.md),
was about the `__except` that MSVC's start-up code puts round `main`, and
its filter `_XcptFilter`. That post made `_XcptFilter` pass the exception
on to `UnhandledExceptionFilter`, so a program's crash reporter gets
called. But that is only the second half of what `_XcptFilter` does. The
first half is how ISO C's `signal()` works on an operating system that has
no signals.

## Signals that are exceptions

Windows has no `SIGSEGV`. A bad pointer gives a **structured exception**,
`STATUS_ACCESS_VIOLATION` (0xC0000005). A C program can still write

```c
signal(SIGSEGV, on_segv);
```

and see `on_segv` run when it dereferences a bad pointer. The C runtime
makes this work with a table and the frame it already has round `main`:

```mermaid
sequenceDiagram
    participant P as program
    participant D as dispatcher (NTDLL / OTW)
    participant F as CRT __except round main
    participant X as _XcptFilter
    participant H as on_segv (signal handler)
    participant U as UnhandledExceptionFilter
    P->>D: access violation (0xC0000005)
    D->>F: frame handler
    F->>X: filter(code, pointers)
    X->>X: table: 0xC0000005 is SIGSEGV, handler set?
    alt a handler
        X->>X: reset SIGSEGV to SIG_DFL, *__pxcptinfoptrs() = pointers
        X->>H: on_segv(SIGSEGV)
        H-->>X: returns
        X-->>F: EXCEPTION_CONTINUE_EXECUTION
        F-->>D: go on at the context, as the handler left it
    else SIG_IGN
        X-->>F: EXCEPTION_CONTINUE_EXECUTION
    else SIG_DFL, or no signal for the code
        X->>U: UnhandledExceptionFilter(pointers)
        U-->>X: the top-level filter's answer
        X-->>F: the same
    end
```

The handler gets only the signal number. To see *which* exception it is
handling (the faulting address, the registers) it reads
`*__pxcptinfoptrs()`, a per-thread variable that points at the
`EXCEPTION_POINTERS` while the handler runs. A handler can change the
`CONTEXT` there, and the program goes on with the changed registers,
because the filter answers `EXCEPTION_CONTINUE_EXECUTION`.

OTW's C runtime had kept the handlers since #153 (Python sets SIGINT's).
But nothing ever looked them up. `_XcptFilter` went straight to
`UnhandledExceptionFilter`, so a program that caught SIGSEGV with
`signal()` was terminated anyway. `raise()` was worse: it ended the
process whatever handler was set.

## The table

The C runtime's exception-action table (`_XcptActTab` in the old CRT
sources; Wine's `msvcrt_exception_filter` in `dlls/msvcrt/except.c` has
the same entries) maps exception codes to signals:

| Exception | Code | Signal | SIGFPE handler's 2nd argument |
|---|---|---|---|
| Access violation | 0xC0000005 | SIGSEGV | |
| Illegal instruction | 0xC000001D | SIGILL | |
| Privileged instruction | 0xC0000096 | SIGILL | |
| Float denormal operand | 0xC000008D | SIGFPE | `_FPE_DENORMAL` 0x82 |
| Float divide by zero | 0xC000008E | SIGFPE | `_FPE_ZERODIVIDE` 0x83 |
| Float inexact result | 0xC000008F | SIGFPE | `_FPE_INEXACT` 0x86 |
| Float invalid operation | 0xC0000090 | SIGFPE | `_FPE_INVALID` 0x81 |
| Float overflow | 0xC0000091 | SIGFPE | `_FPE_OVERFLOW` 0x84 |
| Float stack check | 0xC0000092 | SIGFPE | `_FPE_STACKOVERFLOW` 0x8A |
| Float underflow | 0xC0000093 | SIGFPE | `_FPE_UNDERFLOW` 0x85 |
| SSE multiple faults / traps | 0xC00002B4 / B5 | SIGFPE | `_FPE_MULTIPLE_FAULTS` / `_TRAPS` |
| **Integer divide by zero** | **0xC0000094** | **none** | |
| **Integer overflow** | **0xC0000095** | **none** | |

Notice the two rows in bold. On Linux, `1 / 0` in integers raises SIGFPE.
On Windows it does not. Integer division is not in the table, so
`_XcptFilter` does not call a SIGFPE handler for it and goes on to
`UnhandledExceptionFilter`. Code ported from Unix that installs a SIGFPE
handler to catch integer division by zero never sees it called on
Windows. The issue this work came from (#332) assumed it would be, and
neither Wine's table nor Microsoft's has the entry. OTW follows them.

## Per thread, and reset before the call

Three more details matter if a program uses this more than once:

- **The handler is reset to `SIG_DFL` before the call.** A SIGSEGV
  handler that returns without fixing anything sends the program back to
  the same faulting instruction. That instruction faults again, and this
  time there is no handler, so the second fault ends the process instead
  of looping forever. A program that wants to keep catching has to call
  `signal()` again from inside its handler. `SIG_IGN` is not reset: the
  filter just answers "continue".
- **The exception signals belong to each thread.** In MSVCRT and the
  UCRT, a thread's first `signal(SIGSEGV | SIGILL | SIGFPE, ...)` gives
  it a private copy of the table. One thread's handler does not catch
  another thread's access violations. SIGINT, SIGBREAK, SIGABRT and
  SIGTERM stay shared by the whole process. Wine keeps them all in one
  global array. OTW does what the Microsoft runtimes do: a table per
  thread for the three exception signals, cleared when the thread ends.
- **`raise()` is a direct call, not an exception.** `raise(SIGSEGV)`
  calls the handler with `*__pxcptinfoptrs()` set to NULL, because there
  is no exception. `raise(SIGFPE)` passes `_FPE_EXPLICITGEN` (0x8C).
  `raise(SIGABRT)` leaves the pointer alone. Wine's `tests/signal.c` pins
  these down. With `SIG_DFL` the process ends with exit code 3.

Each of the two C runtimes does one thing differently. MSVCRT's
`_XcptFilter` answers with `UnhandledExceptionFilter` when there is no
handler. The UCRT's version, `_seh_filter_exe` (the filter of
`__scrt_common_main_seh`), answers `EXCEPTION_CONTINUE_SEARCH` instead.
The dispatcher then reaches the top-level filter itself. Before this
change, OTW's `_seh_filter_exe` returned 0 without looking at the table.

## The check

OTW's DBGSTR test guest (a freestanding C program built 32-bit and 64-bit
by clang, with no C library of its own) now imports `signal`, `raise`,
`__pxcptinfoptrs` and `_XcptFilter` from msvcrt.dll. It copies the CRT's
frame:

```c
__try {
    result = load((volatile int *)8);     /* access violation */
} __except (_XcptFilter(GetExceptionInformation()->ExceptionRecord->ExceptionCode,
                        GetExceptionInformation())) {
    result = -2;
}
```

Its SIGSEGV handler finds the exception through `*__pxcptinfoptrs()` and
points ECX/RCX (the faulting load's base register) at a good `int`. The
load runs again and gives 42. The guest also checks that SIGSEGV was
reset to `SIG_DFL`, and that `*__pxcptinfoptrs()` is NULL again. An
integer division by zero with a SIGFPE handler set goes to the top-level
filter and never to the handler. The `raise` cases are Wine's.

The unit tests in `src/win32/ucrt/runtime.rs` pin down each row of the
table, both widths of MSVCRT, the per-thread split, the
`_seh_filter_exe` difference and `abort()` calling SIGABRT's handler.
They need no guest.

## What it teaches

On Windows, `signal()` is a library feature built on top of SEH.
`_XcptFilter` is the whole bridge between the two: a lookup table, a
per-thread pointer to the exception, and an `EXCEPTION_CONTINUE_EXECUTION`.
Anything left out of the table, integer division included, never becomes
a signal, whatever POSIX habits say.
