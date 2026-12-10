---
title: "A callback called at the low half of its address, and the mirror that hid it"
date: 2026-12-10
issue: [271, 280]
tags: [memory, seh, emulation, testing]
description: "OTW called a 64-bit program's exception handlers, APC routines, wave and console callbacks at the low 32 bits of their addresses. It mostly worked, because OTW mirrors high memory at its low half. Outside that mirror it jumped somewhere else."
---

OTW's subsystem calls back into the programs it runs all the time: an
exception handler or filter while it dispatches an exception, a timer's
APC routine in an alertable wait, a `waveOut` callback, a console
control handler, the `Read` method of a program's `IStream`. Every one
of those calls went through one function of OTW's memory interface,
`GuestMemory::call_guest_wide(func: u32, args: &[u64])`. Its arguments
were 64 bits wide. The address of the function it called was 32.

So each caller cut the address down: `handler as u32`,
`callback as u32`, `(base + scope.handler as u64) as u32`. #261 found
this while moving the C runtime's `qsort` and `bsearch` comparators to a
new `call_guest_at(func: u64, ..)`. #271 is the rest of them.

## Why it mostly worked

A 64-bit program on OTW has most of its code below 4 GiB anyway. A DLL
linked for `0x1_8000_0000` (the MSVC default for x64 DLLs) has base
relocations, and the loader places it low. Two kinds of code stay high:

- An EXE linked above 4 GiB without relocations. It is mapped at its
  preferred base *and* at the low 32 bits of it: the same physical pages
  twice.
- A reservation of 4 GiB or more, or one asked for at an address above
  4 GiB. SpiderMonkey reserves 2 GiB for Firefox's JIT code that way. Its
  first 64 MiB are mirrored at the low half of its address, so that OTW
  can read guest memory through 32-bit pointers.

Cutting the address of a function in either one gave the address of the
same bytes in the mirror. The call ran the right instructions, at the
wrong address.

```mermaid
flowchart LR
    subgraph high["above 4 GiB"]
        H["0x1_2345_6780<br/>handler"]
        F["0x1_2745_0000<br/>past the 64 MiB mirror"]
    end
    subgraph low["below 4 GiB"]
        M["0x2345_6780<br/>mirror: same pages"]
        X["0x2745_0000<br/>not mirrored:<br/>unmapped, or someone else's"]
    end
    H -- "as u32" --> M
    F -- "as u32" --> X
```

That was the trap. Code that runs from the mirror and refers to itself
by RIP-relative addressing finds the mirror's copy of its data, which is
the same data, so a short handler or a `jmp [rip+x]` thunk works. It
breaks when:

- the function lies past the mirrored window (JIT code more than 64 MiB
  into SpiderMonkey's reservation),
- the mirror could not be made (the low range was taken when the
  reservation was made at a fixed address),
- the code compares its own return address or RIP with its real range,
  as an unwinder or a JIT's stack walker does.

In the first two cases the call goes to memory that is unmapped, or that
belongs to something else entirely.

## The fix

Every caller now hands over the whole address:

| Family | Where the address came from |
| --- | --- |
| Exception handlers and `__C_specific_handler` scopes | unwind data, `base + RVA` |
| Vectored handlers, the top-level filter | `AddVectoredExceptionHandler`, `SetUnhandledExceptionFilter` |
| Function-table callbacks | `RtlInstallFunctionTableCallback` |
| Consolidation callbacks | `RtlUnwindEx`'s `STATUS_UNWIND_CONSOLIDATE` record |
| APC routines | `SetWaitableTimer` |
| Wait callbacks | `RegisterWaitForSingleObject` |
| Run-once functions | `RtlRunOnceExecuteOnce` |
| Wave and DirectSound callbacks | `waveOutOpen`, `DirectSoundEnumerate` |
| Console control handlers, SIGINT | `SetConsoleCtrlHandler`, `signal` |
| COM methods | vtables of the program's `IStream`, Direct2D sink, DirectWrite source, WebBrowser site |
| NLS enumerations, IP Helper notifications | `EnumTimeFormatsEx`, `NotifyIpInterfaceChange` |

Two of them also *stored* the address in 32 bits.
`SetUnhandledExceptionFilter` went through OTW's generic path for 64-bit
calls, which narrows every argument it has no 64-bit form for, and kept
the filter in a `u32`. It now has a 64-bit form and a `u64` slot (a
32-bit program's call is unchanged). `RegisterWaitForSingleObject` wrote
the callback into the wait thread's block as a zero-extended `u32`. The
thread's x64 code calls `[rbx + 0x10]`, all 8 bytes, so a whole address
there is all it takes.

The Unicorn ARM64 runner could not call code above 4 GiB at all: its
`emulate` took a 32-bit start address, and a resumed thread's PC was
read back as `u32`. Both are 64-bit now. The bare-metal kernel and the
x86 emulator already called the whole address.

## Tests

Every family has a unit test with a callback at `0x1_2345_6780`, an
address whose low half is a valid address of its own. A recording
memory checks that the call went there and not to `0x2345_6780`.

The wait thread gets a stronger check: its x64 stub runs under Unicorn
with code mapped at both `0x1_2345_6000` and `0x2345_6000`, and a hook
on each. Only the first is hit.

32-bit programs take the same paths with addresses that fit in 32 bits.
Their existing tests pass unchanged.

## What it teaches

- **A mirror can hide a bug.** OTW's high-memory alias was made so that
  32-bit pointers into high memory still work for *data*. It also made
  32-bit pointers to *code* work most of the time, which meant nothing
  failed until a function lay outside the mirror.
- **Make the type carry the width.** `call_guest_wide` had 64-bit
  arguments and a 32-bit target, and every caller had to remember to
  cut. A function that takes the whole address makes the cut visible as
  a cast that someone has to write.
- **Look at where values are stored, not only where they are used.** Two
  callers were already passing a `u64` when the value they got had been
  narrowed further up: one in a `u32` field, one by the generic 64-bit
  call path.

What is left is that generic path. Window procedures, hooks, timers,
`EnumWindows`-style callbacks, `CreateThread`'s start address and
thread-pool work items of a 64-bit program still go through 32-bit
plumbing. #280 tracks them.
