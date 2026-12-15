---
title: "The pointers RtlVirtualUnwind forgot: how a .NET catch came back with another frame's registers"
date: 2026-12-15
issue: [450, 451]
tags: [seh, dotnet, ntdll, emulation, debugging]
description: "RtlVirtualUnwind's last argument, KNONVOLATILE_CONTEXT_POINTERS, looks optional. CoreCLR's catch resume reads the nonvolatile registers back through it. An unwinder that ignores it leaves .NET methods running after a catch with the registers of the frame that threw: wrong locals, and a Main that exits with 2."
---

`RtlVirtualUnwind` undoes one stack frame: given a function's unwind data
and a CONTEXT inside it, it rewrites the CONTEXT to what the caller had.
Its last parameter is easy to overlook:

```c
PEXCEPTION_ROUTINE RtlVirtualUnwind(
    DWORD HandlerType, DWORD64 ImageBase, DWORD64 ControlPc,
    PRUNTIME_FUNCTION FunctionEntry, PCONTEXT ContextRecord,
    PVOID *HandlerData, PDWORD64 EstablisherFrame,
    PKNONVOLATILE_CONTEXT_POINTERS ContextPointers);   // optional
```

`ContextPointers` is filled with *where* each nonvolatile register was
found: for every `push rbx` or `mov [rsp+30h], rdi` in the prolog it is
undoing, the stack address the value was read from. Registers the frame
did not save are left alone. Most callers pass NULL, so an unwinder written
from the documentation can get far without it: OTW's did, through C++,
SEH, MFC and a good part of .NET. Then two .NET 8 bugs turned out to be
this one parameter.

## Two symptoms, far apart

- A console program whose `Main` returns 0 exited with **2**, but only if
  some method in it had caught an exception (#450). No exception: 0.
- A catch block that throws a new exception, caught one method further
  out (the shape of WPF's startup), went on in the outer method with the
  wrong value in a local (#451):

```csharp
static string SevenMiddle() {
    string found = null;
    try { found = SevenInner(); }           // SevenInner's catch throws
    catch (InvalidOperationException) { found = "fallback"; }
    return found;                           // not "fallback" under OTW
}
```

Windows prints `rx1X2k` for that scenario; OTW printed `rx1X2?`. The catch
ran (the `X2`), it stored `"fallback"`, and the method then read something
else.

## Where CoreCLR gets the registers it resumes with

In .NET 8's (default, "legacy") exception handling on Windows x64, the
second pass is the OS's `RtlUnwindEx`. When it reaches the frame with the
catch, CoreCLR's personality routine calls the catch funclet, gets back the
address to continue at, and then does not return to `RtlUnwindEx`: it
patches the context and jumps there itself
(`ProcessCLRException` → `CallCatchHandler` → `FixNonvolatileRegisters`
→ `ClrRestoreNonvolatileContext`).

`FixNonvolatileRegisters` is the interesting part. The CONTEXT the OS
handed the personality routine for the target frame is not trusted for the
callee-saved registers: the catch funclet, and the frames between the
throw and the catch, may have moved things. So CoreCLR walks the stack
again from its own most recent explicit frame (the one `IL_Throw` set up)
up to the target, with its own stack walker, and for each managed frame it
calls `RtlVirtualUnwind(..., pCurrentContextPointers)`. At the end it copies
`*pCurrentContextPointers->Rbx`, `->Rbp`, `->Rsi`, ... into the context it
resumes with:

```cpp
#define UPDATEREG(reg) \
    if (pRegDisplay->pCurrentContextPointers->reg != NULL) \
        pContextRecord->reg = *pRegDisplay->pCurrentContextPointers->reg;
UPDATEREG(Rbx); UPDATEREG(Rbp); UPDATEREG(Rsi); UPDATEREG(Rdi);
UPDATEREG(R12); UPDATEREG(R13); UPDATEREG(R14); UPDATEREG(R15);
```

The pointers start out pointing into the explicit frame's saved registers
(what the throwing code had). Each managed frame that saved a register is
supposed to move that pointer to its own save slot, so that at the target
frame every pointer names the slot that holds *the target's* value. With
an unwinder that never writes `ContextPointers`, no pointer moves:

```mermaid
sequenceDiagram
    participant C as CoreCLR (FixNonvolatileRegisters)
    participant U as RtlVirtualUnwind
    participant S as stack
    Note over C: pointers -> IL_Throw frame's saved rbx, rbp, rsi...
    C->>U: unwind Throw1 (pointers)
    U->>S: read rbp at [rsp+..]
    U-->>C: caller's context; Windows: pointers.Rbp = that slot
    C->>U: unwind SevenInner (pointers)
    U-->>C: Windows: pointers.Rbp = SevenInner's slot
    Note over C: reached SevenMiddle (SP matches)
    C->>C: context.Rbp = *pointers.Rbp
    Note over C: Windows: SevenMiddle's rbp<br/>OTW before: the thrower's rbp
    C->>C: ClrRestoreNonvolatileContext(context)
```

So the method after the catch ran with the frame pointer and callee-saved
registers of the code that threw. `return found` reads `[rbp-x]`, and rbp
belonged to another frame: hence `?`. In the console program, the method
with the catch returned into `Main` with the callee-saved registers `Main`
keeps its locals in replaced by the thrower's. `Main` returns either 0 or
`100 * firstFailed + failed`; 2 cannot come out of that arithmetic with
consistent locals, and the host faithfully reported it. The exit code 2 came straight from the program; nothing in
hostfxr or the runtime's shutdown was involved.

## How it was found

The first suspects were the obvious ones for a catch-inside-a-catch: which
context record OTW's collided unwind continues from, and which
`DISPATCHER_CONTEXT.ContextRecord` CoreCLR sees. But the console program's
exit code pointed elsewhere: its only catch was an ordinary one, with no
collision at all, and it still came back wrong. What both have in common
is the resume after a catch. Reading CoreCLR's second pass
(`ProcessCLRException` in `exceptionhandling.cpp`) showed that the context
it resumes with is rebuilt after the walk, from pointers, and OTW's
`RtlVirtualUnwind` dropped its eighth argument on the floor.

An A/B run settled it: the same build with and without writing the
pointers (an environment switch for the experiment):

| | `zero` (one catch) | `seven` (catch that throws) |
|---|---|---|
| pointers ignored | report right, exit code **2** | `rx1X2?` |
| pointers written | exit code 0 | `rx1X2k` |

With tracing on, CoreCLR's calls show up as `RtlVirtualUnwind` with a
pointers block from one place in coreclr.dll, each JIT-compiled frame
saving just `rbp` (`saved: [.., Some(1fe940), ..]`).

## The fix

`RtlVirtualUnwind` now records, as it undoes each prolog operation, the
address it read: `UWOP_PUSH_NONVOL` (the stack slot before the pop),
`UWOP_SAVE_NONVOL[_FAR]` (frame base + offset), `UWOP_SAVE_XMM128[_FAR]`
(into the `Xmm` half of the structure), and the `pop`s of an epilog the
instruction pointer is in. It writes only those entries and leaves the
others as the caller set them: CoreCLR relies on that, since a frame that
did not save `r12` must not disturb where `r12` was last found. ARM64 gets
the same (`KNONVOLATILE_CONTEXT_POINTERS_ARM64`: X19..X28, Fp, Lr, D8..D15).

## What it teaches

- "Optional" output parameters of unwinding APIs are part of the contract
  for runtimes that do their own stack walking. CoreCLR, and anything else
  that resumes into a frame without going through `RtlRestoreContext` on
  the OS's own context, gets its registers from `ContextPointers`, not
  from the unwound CONTEXT values.
- Leaving untouched entries alone matters as much as filling the touched
  ones: the structure accumulates across many calls.
- A wrong callee-saved register shows up far from its cause. Here, one
  symptom was a wrong local after a catch; the other was a process exit
  code, two frames and one `return` later.
