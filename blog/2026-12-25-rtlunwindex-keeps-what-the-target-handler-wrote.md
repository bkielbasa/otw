---
title: "A C++ catch that caught itself forever: RtlUnwindEx keeps what the target frame's handler wrote"
date: 2026-12-25
issue: [2196]
tags: [seh, ntdll, emulation, debugging]
description: "On x64 Windows, the language handler of the frame an unwind ends in may change the CONTEXT it is given, and the frame resumes with those registers. LLVM's libunwind passes a C++ catch its selector that way; an RtlUnwindEx that resumes with the registers from before the call turns one catch into an endless loop."
---

GIMP 3.2.8, built with llvm-mingw, started on OTW, and after File > New
it stopped answering: its main thread ran flat out,
about 18,000 exception unwinds a second, for as long as it was left
alone. Nothing crashed and nothing was logged. This is what a C++
`catch` looks like when the unwinder hands it the wrong selector.

## The symptom

The API trace was one call repeated: `RtlUnwindEx`, from the same
return address, to the same target frame and target address, with the
same exception record. The frame was in `libgexiv2`'s
`gexiv2_metadata_try_register_xmp_namespace`, which catches what Exiv2
throws. Exiv2 threw, the unwind reached the catch's landing pad, and
the landing pad called `_Unwind_Resume`, which found the same catch
again.

A landing pad does that when it decides the exception is not for it.

## How a landing pad knows

With the Itanium C++ ABI a landing pad is entered with two values in
registers: the exception object and a *selector*, a small integer that
says which of the function's `catch` clauses matched (or that only
cleanups should run). The pad compares the selector with the type ids
it was compiled with; on no match it runs the cleanups and calls
`_Unwind_Resume`.

On x64 Windows the two registers are RAX and RDX. Programs built with
MinGW toolchains do not use Microsoft's C++ exception machinery, but
they do use the system unwinder: the personality routine is wrapped in
an ordinary SEH language handler, and the jump to the landing pad is a
call to `RtlUnwindEx(target frame, landing pad, record, exception
object, ...)`. `RtlUnwindEx` puts its `ReturnValue` argument in RAX at
the target. That leaves the selector.

`RtlUnwindEx` calls the language handler of every frame it unwinds,
and of the target frame itself, the last time with
`EXCEPTION_TARGET_UNWIND` set in the record's flags. The handler gets
a `CONTEXT`. The unwinder's handler writes the selector into that
context's `Rdx` when it is called for the target, and relies on
`RtlUnwindEx` to resume the target with the context as the handler
left it.

```mermaid
sequenceDiagram
    participant P as landing pad (catch)
    participant U as libunwind handler
    participant R as RtlUnwindEx
    U->>R: RtlUnwindEx(frame, pad, record, exception object)
    R->>U: handler(record | TARGET_UNWIND, frame, CONTEXT)
    U-->>R: CONTEXT.Rdx = selector, ContinueSearch
    alt resumes with the CONTEXT the handler wrote (Windows)
        R->>P: Rax = exception object, Rdx = selector
        P->>P: selector matches: run the catch body
    else resumes with the registers from before the call
        R->>P: Rax = exception object, Rdx = stale
        P->>U: no match: _Unwind_Resume
        U->>R: RtlUnwindEx(same frame, same pad, ...)
    end
```

OTW's `RtlUnwindEx` wrote the frame's registers into a context record,
called the handler with it, and then resumed with its own copy of the
registers. Whatever the handler wrote was dropped. The MSVC-built
programs OTW runs had never needed it.

## Asking Windows

The documentation does not say whether the target's handler may change
the context, so a small program asked: a function made at run time and
registered with `RtlAddFunctionTable`, with its own language handler,
calls `RtlUnwindEx` to its own frame and a label, `ReturnValue` 0x1234.
At `EXCEPTION_TARGET_UNWIND` the handler writes nothing (mode 0), `Rdx`
(1), `Rdx` and `Rax` (2), or `Rbx` (3). At the label the function
returns `Rbx` if set, else `Rdx`. Windows Server 2022 and 2025 printed
the same:

```text
mode 1: F returned 0x5e1ec7, rax at L 0x1234, handler calls 1, flags 0x22
mode 2: F returned 0x5e1ec7, rax at L 0x1234, handler calls 1, flags 0x22
mode 3: F returned 0xb0b, rax at L 0x1234, handler calls 1, flags 0x22
```

| The handler writes | The target resumes with |
| --- | --- |
| a volatile register (`Rdx`) | the handler's value |
| a nonvolatile register (`Rbx`) | the handler's value |
| `Rax` | `RtlUnwindEx`'s `ReturnValue`, not the handler's value |

The handler is called once for the target, with flags 0x22
(`EXCEPTION_UNWINDING | EXCEPTION_TARGET_UNWIND`).

## The fix

One assignment: after the target frame's handler returns, the walk
reads the registers back from the context record it gave the handler,
and `ReturnValue` goes into RAX afterwards as before. The three modes
above are replayed as unit tests against the kept output.

## What it teaches

- For an emulator or a reimplementation of the x64 unwinder: the
  `CONTEXT` passed to a language handler during an unwind is an in/out
  parameter for the target frame. Testing with MSVC-built programs
  will not show it; anything built with libunwind or libgcc on Windows
  depends on it for every `catch`.
- A wrong selector does not crash. With a single catch clause the pad
  rethrows into itself, and the program spins without an error. An
  endless stream of identical `RtlUnwindEx` calls to one target is the
  signature.
- When a register "cannot" hold the value the code reads from it, look
  for who else was allowed to write it. Here it was a callback's
  argument that looked like an input.
