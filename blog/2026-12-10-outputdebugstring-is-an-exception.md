---
title: "OutputDebugString is an exception: the debug string a vectored handler sees, twice for a wide one"
date: 2026-12-10
issue: [263, 256]
tags: [kernel32, ntdll, seh, debugging]
description: "On Windows, OutputDebugString does not write anywhere first: it raises DBG_PRINTEXCEPTION_C, which the process's vectored exception handlers see before the call's own __except swallows it. Since Windows 10 OutputDebugStringW raises a wide exception first and the ANSI one after it. OTW now raises both, to the vectored handlers only, and keeps its lock-free return for processes that have none."
---

OTW runs Windows programs on its own kernel. Until now its
`OutputDebugStringA` and `W` printed the string to OTW's log when asked to
(`OTW_DEBUG_STRINGS`) and otherwise did nothing; for a 64-bit program the
call was even answered without the process's lock, because VLC makes about
2,000 of them in five seconds of video (#256). That is right for most
programs and wrong for some: on Windows a debug string is an exception, and
a program can catch it.

## What Windows does

`OutputDebugStringA` raises `DBG_PRINTEXCEPTION_C` (0x40010006) with
`RaiseException`, inside an `__try` of its own. Under a debugger, the
debugger gets it as an `OUTPUT_DEBUG_STRING_EVENT`. With none, the
exception is dispatched like any other: first the process's **vectored**
handlers (`AddVectoredExceptionHandler`), then the frame handlers from the
innermost frame out, and the innermost frame is `OutputDebugStringA`'s own,
whose filter says `EXCEPTION_EXECUTE_HANDLER`. So the program's own
`__try` blocks never see it, but its vectored handlers always do. Crash
reporters and logging libraries use exactly that to collect debug strings
without a debugger. After the `__except`, the string goes to the
`DBWIN_BUFFER` shared memory if a DbgView-like program listens, and the
call returns, with the last error as it was.

The parameters, from Wine's tests (which run on Windows 10 and check them
from a vectored handler):

| exception | parameters |
|---|---|
| `DBG_PRINTEXCEPTION_C` (0x40010006) | `[0]` length with the NUL, `[1]` the ANSI string |
| `DBG_PRINTEXCEPTION_WIDE_C` (0x4001000A) | `[0]` length with the NUL in UTF-16 units, `[1]` the wide string, `[2]` ANSI length with the NUL, `[3]` the string in the ANSI code page |

`OutputDebugStringW` used to convert and call the A function. Since
Windows 10 it raises the wide exception first, so a debugger that knows it
(`WaitForDebugEventEx`) gets Unicode, and only if that one is not handled
does it fall back to the A path, raising the ANSI exception as well. A
vectored handler that returns `EXCEPTION_CONTINUE_EXECUTION` for the wide
one ends it there:

```mermaid
sequenceDiagram
    participant P as Program
    participant K as OutputDebugStringW
    participant V as Vectored handler
    P->>K: OutputDebugStringW(L"Hello World")
    K->>V: DBG_PRINTEXCEPTION_WIDE_C (12, L"Hello World", 12, "Hello World")
    alt handler returns CONTINUE_SEARCH
        V-->>K: 0
        Note over K: own __except takes it
        K->>V: DBG_PRINTEXCEPTION_C (12, "Hello World")
        V-->>K: 0
        Note over K: own __except takes it
    else handler returns CONTINUE_EXECUTION
        V-->>K: -1
        Note over K: done, no ANSI exception
    end
    K-->>P: returns, GetLastError() unchanged
```

Wine's test table for that "new model" is four lines: A with either answer
gives `A`; W with `CONTINUE_EXECUTION` gives `W`; W with
`CONTINUE_SEARCH` gives `W` then `A`.

## In OTW

OTW has no debugger interface, so the exception never needs to go further
than the vectored handlers: the frame handlers would only reach
`OutputDebugString`'s own `__except`. The new `raise_to_vectored` builds an
`EXCEPTION_RECORD` and a `CONTEXT` for the caller (the x64, ARM64 or i386
layout, as the process has), calls each vectored handler in order with an
`EXCEPTION_POINTERS`, and stops at the first that returns -1. Both
`OutputDebugStringA` and `W` go through it, for 64- and 32-bit processes;
the ANSI copy the W exception points at is a block on the process's heap,
freed afterwards, and the last error is put back.

That leaves the cost #256 removed. Without the lock, a call cannot look at
the process's list of handlers. But it can look at a count: the process
keeps the number of vectored handlers in an atomic shared with the kernel's
lock-free path, which answers `OutputDebugString` at once while the count
is 0 and OTW is not printing strings, and otherwise lets the call go the
usual way, with the lock, where the handlers are called. VLC registers no
vectored handler, and keeps its fast path.

## Checked

DBGSTR.EXE and DBGSTR32.EXE (`scripts/guests/dbgstr.c`, run by the headless
runner) register a handler and check each line of Wine's table, the
parameters, the order, the last error and a removed handler. Unit tests
check the same against OTW's code alone, for both pointer sizes.

Writing it also showed that a 32-bit process's vectored handlers were never
called for any exception in OTW: only the 64-bit dispatcher calls them.
That is a separate gap, filed on its own.

## What it teaches

Some Win32 calls that look like output are really control flow.
`OutputDebugString` is a `RaiseException` with a handler of its own around
it, and the only code that can observe it without a debugger is a vectored
handler, so "has the process any vectored handler" is exactly the question
that decides whether the call can be skipped.
