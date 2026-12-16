---
title: "A debug print that crashed .NET: why an emulated API must raise its exceptions from inside itself"
date: 2026-12-16
issue: [58]
tags: [dotnet, seh, kernel32, emulation, debugging]
description: "ILSpy's first Trace.WriteLine ended it with an SEHException under OTW. OutputDebugString raises an exception to the process's vectored handlers, and OTW reported it as raised at the caller's address, which was managed code. CoreCLR's vectored handler decides by that address whether an exception is managed code's own, so it threw it into the program."
---

An API that is "just a function call" sometimes is not. `OutputDebugString`
is the classic case: on Windows it raises an exception
(`DBG_PRINTEXCEPTION_C`, or `DBG_PRINTEXCEPTION_WIDE_C` for the wide
version) so that an attached debugger can print the string, and catches it
again itself when no debugger takes it. Any code that re-implements
Windows' APIs (an emulator, a compatibility layer, a sandbox's broker) has
to decide what that exception looks like to the program. This post is about
one detail of that decision, the address it is raised at, and how getting it
wrong turned a debug print into a crash of a .NET program.

## The symptom

OTW runs unmodified Windows programs on its own kernel and reimplements the
Win32 API in Rust. While getting ILSpy 9.1 (a .NET 8 WPF program) to start
under OTW's headless runner, the program died during start-up with its own
"Sorry, we crashed" dialog: an `SEHException` ("External component has
thrown an exception") thrown out of `OutputDebugString`, called from
`System.Diagnostics.Trace.WriteLine`. OTW's exception trace showed the
exception the runtime had been handed: code `0x4001000A`
(`DBG_PRINTEXCEPTION_WIDE_C`), with the context's instruction pointer in
the JIT-compiled P/Invoke stub in front of `OutputDebugStringW`.

Nothing was wrong with the message. `Trace.WriteLine` ends in a P/Invoke of
`OutputDebugStringW`, and that call had thrown.

## What OutputDebugString does

On current Windows `OutputDebugStringW` is, in outline:

```c
__try {
    ULONG_PTR args[4] = { length, (ULONG_PTR)wide, length, (ULONG_PTR)ansi };
    RaiseException(DBG_PRINTEXCEPTION_WIDE_C, 0, 4, args);
} __except (EXCEPTION_EXECUTE_HANDLER) {
    /* no debugger took it: pass it on the old way (DBWIN buffer) */
}
```

Before the `__except` frame sees the exception, the process's **vectored
exception handlers** do. A debugger takes the exception before any of
them; without one, every vectored handler is asked, and each is expected to
answer `EXCEPTION_CONTINUE_SEARCH` for an exception that is not its business,
after which the function's own `__except` swallows it.

OTW does the same: when a program has registered vectored handlers,
`OutputDebugString` builds an `EXCEPTION_RECORD` and a `CONTEXT` and calls
them; whatever they answer, the call then returns normally. What it put in
the record's `ExceptionAddress` and the context's instruction pointer was
the obvious choice for code that runs outside the program: the caller's
return address.

## Who is asking

CoreCLR registers a vectored handler at start-up. Its first question about
any exception is where it happened: is the context's instruction pointer in
code the runtime generated (JIT-compiled methods, IL stubs)? If it is, the
exception is a fault in managed code, and the runtime turns it into a managed
exception thrown at that point: an access violation becomes a
`NullReferenceException` or an `AccessViolationException`, and an exception
code the runtime does not know becomes an `SEHException`.

The caller of `OutputDebugStringW` here is the P/Invoke stub that the JIT
made for `Interop.Kernel32.OutputDebugString`. So the context OTW handed over
said: *exception 0x4001000A, raised in managed code, in the marshalling stub
of `OutputDebugString`*. CoreCLR believed it and threw.

```mermaid
sequenceDiagram
    participant M as Trace.WriteLine (managed)
    participant S as P/Invoke stub (JIT code)
    participant K as OutputDebugStringW
    participant V as CoreCLR's vectored handler
    M->>S: OutputDebugString(message)
    S->>K: call
    Note over K: raises DBG_PRINTEXCEPTION_WIDE_C
    rect rgb(235, 245, 235)
    Note over K,V: Windows: context IP inside KERNELBASE
    K->>V: exception at KERNELBASE!RaiseException
    V-->>K: not managed code: CONTINUE_SEARCH
    Note over K: its own __except swallows it
    K-->>S: returns
    end
    rect rgb(250, 235, 235)
    Note over K,V: OTW before the fix: context IP = return address
    K->>V: exception at the stub's return address
    V->>V: IP is in JIT code: a managed fault
    V-->>M: SEHException thrown into the program
    end
```

The difference is a single register value. On Windows the exception is
raised from `RaiseException` inside KERNELBASE, so the instruction pointer
the handler sees is in a system DLL and the runtime leaves it alone.

## The fix

OTW's KERNEL32 functions have guest-visible entry points (small thunks the
program calls through its import table). The exception is now reported as
raised *inside* `OutputDebugString`: the record's address and the context's
instruction pointer are the function's own thunk, and the stack pointer is
left at the return address, exactly what a leaf function that has just been
entered looks like. A stack walk from that context unwinds one return
address into the caller, so the frame chain is still right; the runtime's
"is this managed code?" check now answers no. The same is done for 32-bit
processes (EIP and ESP in the i386 `CONTEXT`). A unit test pins it down: it
calls `OutputDebugStringW` with a vectored handler registered and checks
that the address in the record and the IP in the context are the
function's, not the caller's.

ILSpy got past its first `Trace.WriteLine` and on to the next missing piece
(`BCryptHash`, for the name of its single-instance mutex).

## What it teaches

- **Where an exception is raised is part of its meaning.** A runtime that
  installs a vectored handler, as CoreCLR does, classifies exceptions by the
  faulting address before anything else. An exception that appears to come
  from generated code is assumed to be that code's own.
- **A function's own `__try`/`__except` does not protect it from vectored
  handlers.** They run first. An API that raises "harmless" exceptions
  relies on every vectored handler in the process recognising them as not
  its business, and the only thing those handlers have to go on is the
  record and the context.
- **When you emulate such an API, raise from inside it.** Give the record
  an address in the API's own code (any address the program cannot mistake
  for its own will do), and a context that unwinds cleanly to the caller. The
  caller's return address is the one choice that is always wrong: by
  definition it is in the program.
