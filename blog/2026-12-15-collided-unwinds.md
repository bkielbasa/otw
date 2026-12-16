---
title: "An exception thrown while unwinding: collided unwinds, and a catch that never returns to its caller"
date: 2026-12-15
issue: [437, 450, 451, 459]
tags: [seh, dotnet, emulation, debugging, ntdll, testing]
description: "On x64 Windows, an exception raised inside a finally while another one unwinds does not walk the dead frames again: RtlUnwindEx's helper frame sends the walk to the frame being unwound. An unwinder that skips this runs finally blocks twice. CoreCLR then resumes with its own context restore, which skips every callback level the emulator had stacked."
---

Consider an x64 Windows program with three nested functions. The innermost
raises exception E1, and the outermost has the `__except` that takes it. On
its way out, `RtlUnwindEx` calls the middle function's `__finally` (call it
A), and A raises E2. What should happen next?

To a C or C# programmer it looks harmless: a second exception from a
cleanup block replaces the first. For whoever writes the unwinder (Wine,
an emulator, a kernel that runs Windows programs, a hand-written x64
unwinder in a runtime) it is one of the less obvious corners of x64 SEH.
OTW got it wrong, and a .NET 8 program died for it.

## The symptom

A native reproducer built with llvm-mingw (`scripts/guests/collided.c`)
traced which blocks ran, one letter each. On Windows (a GitHub Actions
`windows-latest` runner used as an oracle) the first scenario printed
`rm1Am2BCX2`: raise E1, the filter says "mine", A runs, A raises E2, the
filter says "mine" again, B and C run, and the `__except` gets E2. Under
OTW, A ran again and again, and the program finally died with an
unhandled `0xE0000002`.

The `OTW_TRACE_EH` trace showed why. E2's walk started inside A, went out
through the language handler's frame, through `RtlUnwindEx`, and then went
on into the *middle* frame. That frame was in the middle of being unwound.
Its `__C_specific_handler` was called with `ScopeIndex` 0, so it treated the
frame as fresh and ran A again.

## What Windows does

`RtlUnwindEx` never calls a language handler directly. It calls it through
`RtlpExecuteHandlerForUnwind`, a tiny function with its own exception
handler. Any walk that reaches that frame (that is, any exception raised
by the handler or by a termination handler it runs) gets
`ExceptionCollidedUnwind` from it. Before answering, that handler copies
the unwind's dispatcher context into the walk's: `ControlPc`,
`EstablisherFrame`, `FunctionEntry`, `HandlerData`, `ScopeIndex`, and the
unwind's context record *as it is at that moment*.

The walk then goes on from the frame being unwound. It never visits the
frames the unwind had already left (they are dead), and it calls that
frame's handler again with the unwind's `ScopeIndex`. `__C_specific_handler`
sets that index to the next scope *before* it calls each termination
handler, so the re-visit starts after A. A second unwind also sets
`EXCEPTION_COLLIDED_UNWIND` (0x40) in the record's flags while it is at that
frame.

```mermaid
sequenceDiagram
    participant D as dispatch of E2
    participant X as RtlpExecuteHandlerForUnwind
    participant U as RtlUnwindEx (E1)
    participant M as middle frame (A, B)
    participant O as outer frame (__except)
    Note over U,M: E1 unwinds: ScopeIndex := 1, call A
    M->>D: A raises E2
    D->>X: walk reaches the helper frame
    X-->>D: ExceptionCollidedUnwind + the unwind's DISPATCHER_CONTEXT
    Note over D: skip the frames the unwind already left
    D->>M: handler again, ScopeIndex 1 (A is not run again)
    D->>O: filter: mine
    D->>U: RtlUnwindEx (E2) ... reaches the helper frame
    Note over U,M: collided: go on at the middle frame, flag 0x40
    U->>M: B runs
    U->>O: C runs, resume at __except with E2
```

OTW's dispatcher now does the same thing. Each language-handler call during
an unwind leaves a marker at the call's stack pointer: the address of the
context record it passed, the callback levels, and the dispatcher context.
When a walk crosses that call, it reads the record and goes on from there.

Two details mattered.

**The record is read when the collision happens, not when the handler is
called.** Wine's handler copies `*orig->ContextRecord` when the walk arrives.
CoreCLR writes into that record before it calls a catch funclet (it puts the
resume frame's nonvolatile registers in), so a snapshot taken earlier is
stale.

**`DISPATCHER_CONTEXT.ContextRecord` is not the same thing in both
passes.** While dispatching, it is the *caller's* context: the frame
already virtually unwound. While unwinding, it is the frame's own context.
CoreCLR's first pass depends on this (`*(pRD->pCallerContext) =
*(pDispatcherContext->ContextRecord)`). OTW had handed it the frame's own
context in both passes.

## The .NET program, and a catch that does not return

Native code was fixed at that point. A C# version of the same scenarios
(`scripts/guests/dotnet/eh`, with expected traces taken from .NET 8 on
Windows, under both the legacy and the new exception handling) still failed
one of them. The program resumed at address `0xBAD0`.

`0xBAD0` is CoreCLR's `INVALID_RESUME_ADDRESS`, the target IP it passes to
`RtlUnwindEx`. It never means to reach it. At the target frame its
personality routine calls the catch funclet itself, then resumes with
`ClrRestoreNonvolatileContext`, a few lines of its own assembly that load
the registers and jump. It does not use `RtlRestoreContext`, and it does
not return.

An emulator that runs guest callbacks (a language handler, a termination
handler) as nested calls with a sentinel return address keeps a stack of
such levels. CoreCLR jumps from deep inside them straight to the managed
code after the catch. The emulator's levels are now stale, and the next
time anything returns to the sentinel, the innermost (dead) level takes it
and "returns" into `RtlUnwindEx`'s epilogue, which ends at `0xBAD0`.

```mermaid
flowchart TD
    A["RtlUnwindEx (level 1, sp S1)"] --> B["ProcessCLRException (level 2, sp S2 < S1)"]
    B --> C["catch funclet"]
    C --> D["ClrRestoreNonvolatileContext: jump to code after the catch, sp > S2"]
    D --> E["...later returns to the sentinel"]
    E -->|before| F["level 2 takes it: back into RtlUnwindEx → 0xBAD0"]
    E -->|after| G["sp is above level 2's sp: the program left it; return from the outer level"]
```

The fix is a check OTW already had for 32-bit programs (whose C runtimes
`longjmp` out of handlers). If a callback comes back to the sentinel with a
stack pointer *above* the one it was entered with, the program has jumped
out of it, and the return belongs to an outer level. The x64 CPU loop, the
ARM64 one and the bare-metal runner now do the same.

## What it teaches

- If you implement x64 unwinding yourself, the helper frame around each
  handler call is not optional. Without it, a `finally` that throws makes
  the dispatcher run cleanup code twice, and the trouble shows up far from
  the cause.
- Copy the unwind's context record when the collision happens. Handlers
  are allowed to change it, and CoreCLR does.
- `DispatcherContext->ContextRecord` is the caller's context during
  dispatch and the frame's own context during unwind. Runtimes rely on
  the difference.
- Any system that runs guest callbacks as nested host calls must expect
  the guest to leave them by a jump (`longjmp`, a managed runtime's own
  resume). The stack pointer is the cheapest reliable test: a return with
  a stack pointer above the callback's entry stack pointer cannot belong
  to that callback.
- A Windows CI runner makes a good oracle. Each expected trace in these
  tests is what Windows printed, not what we assumed it would print. Our
  own guess for one scenario was wrong: a global that a later `__except`
  overwrote.

Not everything is done. A catch block that itself throws (WPF's startup
does this when its culture is missing) still resumes the outer method with
wrong locals (#451). A program that caught any exception also exits with
code 2 instead of 0 (#450).

## Later: a thread that never comes back (#459)

The check at the sentinel has a blind spot: it only fires if the thread
ever returns to *some* sentinel. A WPF program on OTW closed its window,
`Main` returned 0, and the process never ended. Its finalizer thread had
caught an exception while running a finalizer; CoreCLR resumed after the
catch with `ClrRestoreNonvolatileContext`, and the thread went on to its
final job at shutdown: set an event, then sleep forever. It never returned
to a sentinel again, so OTW counted it four callback levels deep for good.
On OTW's single-CPU runner, threads that wait run the others nested on the
host stack, and a thread inside a callback cannot be taken off the CPU
(its host frames are under it). The main thread, waiting for the
finalizer's event, sat under the finalizer on that stack and never ran
again.

The fix moves the test to every system call: a thread whose stack pointer
is at or above its innermost level's boundary, on its own stack (between
the `StackLimit` and `StackBase` in its thread block, so a callback on a
fiber's stack does not count), has left that level; the levels end and the
call is made again outside them. "At or above", not "above": a `longjmp`
back into the function that called `SendMessage`, followed by any call,
arrives at exactly the boundary's stack pointer, because that function
pushes its next return address into the same slot.

```mermaid
sequenceDiagram
    participant M as main thread
    participant F as finalizer thread
    participant O as emulator
    M->>O: WaitForMultipleObjects(shutdown event)
    O->>F: run it (nested on the host stack)
    F->>O: RaiseException (level 1, sp S)
    O->>F: handlers (levels 2..4)
    F->>F: catch, ClrRestoreNonvolatileContext: sp > S
    F->>O: SetEvent(shutdown event)
    Note over O: before: still "in a callback"<br/>after: sp >= S, levels 1..4 end, SetEvent made again
    F->>O: SleepEx(INFINITE)
    O-->>M: before: F cannot come off the CPU, M never runs<br/>after: F waits off the CPU, M sees its event
```
