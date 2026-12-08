---
title: "Three release asserts before the first window: a CPU with no features, a stack 256 bytes short, and a view that went to the wrong module"
date: 2026-12-08
issue: [172, 194]
tags: [firefox, unicorn, emulation, kernel32, debugging]
description: "Once its allocator worked, 32-bit Firefox stopped three times at an int3 in xul.dll. Each MOZ_RELEASE_ASSERT named its own cause: a CPUID hook whose answer a 32-bit engine threw away, a TIB StackBase at the first ESP instead of the stack's end, and MapViewOfFileEx sent to a module that did not know the section."
---

With 32-bit Firefox's allocator getting its chunks (see
[VirtualAlloc at the address you asked for](2026-12-08-virtualalloc-at-the-address-you-asked-for.md)),
the headless run got much further: xul.dll, Firefox's 90 MB main library,
loaded and its `DllMain` returned TRUE. Then the run ended with

```
guest execution failed: guest execution error: unhandled CPU interrupt 3 at 0x1185a872
```

An `int3` in release Firefox is almost always `MOZ_CRASH` or
`MOZ_RELEASE_ASSERT`. They store a pointer to the message in a global
(`gMozCrashReason`) just before the `int3`, so the disassembly right
before the faulting address names the cause:

```
109ba866:  mov    0x188e3350,%eax          ; &gMozCrashReason
109ba86b:  movl   $0x1878f747,(%eax)       ; the message
109ba871:  int3
```

Turning the address back into xul.dll's preferred base (it was loaded at
0x10EA0000, linked for 0x10000000) and reading the string at 0x1878F747
from the file is a three-line Python script. Doing that three times
found three different bugs.

```mermaid
flowchart LR
    A["xul.dll DllMain ok"] --> B["int3: CMOVcc instruction<br/>is not recognized by this CPU"]
    B -- "CPUID answered in EAX..EDX" --> C["int3: stack size check<br/>(StackBase - AllocationBase)"]
    C -- "StackBase = stack end" --> D["int3: mHandle.IsValid() &&<br/>mMapping.IsValid()"]
    D -- "MapViewOfFileEx to ipc" --> E["event loop, 3 windows,<br/>612k API calls"]
    E --> F["broker thread: NULL call<br/>(no NTDLL exports, #194)"]
```

## 1. "CMOVcc instruction is not recognized by this CPU"

```
MOZ_RELEASE_ASSERT(flagsEdx & CMOVBit) (CMOVcc instruction is not recognized by this CPU.)
```

xul.dll checks CPUID leaf 1 before anything else. CMOV has been in every
x86 CPU since the Pentium Pro, so the CPU OTW emulates certainly has it.
What it reported was something else.

Under the Unicorn back end OTW hooks `CPUID`: it hides SSE4.2, because
the emulator's `PCMPESTRI` gets some searches wrong and C++ runtimes use it
only when CPUID says it is there. The hook asks a scratch 64-bit engine
for the real answer, clears one bit and writes the four values back with
`uc_reg_write(RAX..RDX)`, then tells Unicorn to skip the instruction.

On a 32-bit engine, Unicorn treats a write to `RAX` as a no-op. It
prints a warning that was already in every 32-bit trace:

```
WARNING: Your register accessing on id 41 is deprecated and will get
UC_ERR_ARG in the future release (2.2.0) because the accessing is either
no-op or not defined.
```

So a 32-bit program executing `CPUID` got its own inputs back: EAX still
1, ECX still 0, EDX whatever it was before, here 0. That means no feature
bits at all: no CMOV, no SSE2, no TSC. Older 32-bit programs never
noticed, because they don't check, or they fall back to plain x87 code
when SSE is missing. Firefox asserts. A unit test that runs `mov eax, 1;
xor ecx, ecx; cpuid` on a 32-bit engine with the hook failed with
`edx 0x0`, and now passes: the hook writes `EAX..EDX` in a 32-bit engine.

## 2. The stack that was 256 bytes short of a megabyte

The next assert came right after a `VirtualQuery` of the current stack
pointer:

```
mov  %fs:0x18,%eax        ; the TEB
mov  0x4(%eax),%esi       ; NT_TIB.StackBase
call VirtualQuery(esp)    ; MEMORY_BASIC_INFORMATION
sub  AllocationBase,%esi  ; the stack's size
cmp  $0xfffff,%esi
jbe  crash                ; must be at least 1 MiB
```

The query answered `AllocationBase = 0x100000`, the bottom of the 32-bit
main thread's 1 MiB stack (that answer was itself new: 32-bit `VirtualQuery`
now describes a thread's stack from its TEB, as 64-bit processes already
did). But the TIB's `StackBase` was 0x1FFF00: OTW had set it to the
thread's *first ESP*, `STACK_TOP`, which sits 0x100 bytes below the end
of the stack. On Windows `StackBase` is the stack's high end. Firefox
computed 0xFFF00 and stopped. Now the first thread's `StackBase` is
`STACK_BASE + STACK_SIZE`; threads created later already had it right.

| | StackBase | AllocationBase | size Firefox computes |
|---|---|---|---|
| before | 0x001FFF00 (first ESP) | 0x00100000 | 0xFFF00, assert |
| after | 0x00200000 (stack end) | 0x00100000 | 0x100000, ok |

## 3. A view that went to the wrong module

```
MOZ_RELEASE_ASSERT(mHandle.IsValid() && mMapping.IsValid())
```

This is Firefox's shared memory: `CreateFileMappingW(INVALID_HANDLE_VALUE,
..., 4 bytes)`, then `MapViewOfFileEx(section, FILE_MAP_READ|WRITE, 0, 0,
4, NULL)`. The IPC trace showed the section being created and then closed,
with nothing mapped in between:

```
[ipc 1] CreateFileMapping 0x4 None = 0xa00014
api kernel32.dll!MapViewOfFileEx args=[00a00014, 6, 0, 0, 4, 0]
[ipc 1] CloseHandle 0xa00014
```

OTW has two section implementations: `ipc`, with sections shared between
processes (written for 64-bit Firefox's multi-process IPC), and `xp`, an
older single-process one. A 32-bit `CreateFileMappingW` of the paging file
and `MapViewOfFile` already went to `ipc`. `MapViewOfFileEx` didn't: a
handler in `misc` had it, written when only `xp` existed, and turned it
into `xp`'s `MapViewOfFile`, which has never heard of handle 0xA00014.
`MapViewOfFileEx` now goes to `ipc` first, like `MapViewOfFile`. The unit
test for it calls through the same entry point the CPU back end uses; a
first version called a lower-level dispatcher, passed with or without the
fix, and so tested nothing.

## Where it stops now

With the three fixes, 32-bit Firefox runs its event loop headless: 612,000
API calls, `PeekMessageW`, three windows created. Then a thread of
firefox.exe, the sandbox broker getting ready to start a content process,
calls through a NULL pointer. It had looked up `NtAllocateVirtualMemory`,
`NtCreateFile` and others in NTDLL's export table itself. A 32-bit
process's NTDLL image now has headers but no exports yet (64-bit ones have
both). That is #194.

## What it teaches

- Read the warnings you have learned to ignore. The Unicorn
  register-access warning was in every 32-bit trace. It was saying
  exactly that the CPUID answer was being dropped.
- Release asserts are documentation. `MOZ_RELEASE_ASSERT` leaves its
  message one instruction before the `int3`, so finding the cause takes a
  disassembler and a string lookup, not a debugger.
- Test through the real entry point. A dispatcher one level below the one
  the CPU calls can skip the routing that has the bug.
