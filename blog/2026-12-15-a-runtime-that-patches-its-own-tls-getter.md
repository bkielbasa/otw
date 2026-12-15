---
title: "A runtime that patches its own TLS getter: the 32-bit .NET CLR reads fs:[0xE10] directly, and a hosted CLR commits your stack"
date: 2026-12-15
issue: [444]
tags: [dotnet, emulation, kernel32, memory, debugging]
description: "The 32-bit .NET Framework runtime rewrites its own GetThread at startup into `mov eax, fs:[0xE10 + 4 * index]; ret`, so an OS that keeps TLS values anywhere but the TEB hands it a null Thread. Started by a native host instead of by an .exe, the same runtime also commits the calling thread's whole stack with VirtualAlloc, and fails Start when that is refused."
---

Every reimplementation of Win32 (Wine, ReactOS, an emulator, here OTW)
has to decide where `TlsGetValue` keeps its values. The documented API is
four functions: `TlsAlloc`, `TlsSetValue`, `TlsGetValue`, `TlsFree`. It is
tempting to keep the values in a table of your own, keyed by thread and
index, and answer the calls from there. That works for almost every
program. It does not work for the 32-bit .NET Framework 4 runtime,
`clr.dll`, which stops calling `TlsGetValue` a few milliseconds after it
starts and reads the thread's TEB itself.

This post is about that, and about a second assumption the same runtime
makes only when a native program hosts it: that it may commit the pages
of the thread's stack. Both turned up while getting 32-bit .NET programs
and native CLR hosts to run on OTW.

## The symptom

A 32-bit C# Hello World (`<PlatformTarget>x86</PlatformTarget>`) got as
far as `clr.dll`'s startup and then ended with the runtime's own
fail-fast:

```text
[eh] access violation reading 0x00000008 at 0x100a21fe
Description: The process was terminated due to an internal error in the
.NET Runtime at IP 100A21FE (10090000) with exit code 80131506.
```

`clr.dll` was loaded at `0x10090000`, preferred base `0x10000000`, so the
faulting instruction is at `0x100121FE` in the file:

```text
100121f7:  e8 a8 c9 ff ff   call   0x1000eba4
100121fc:  89 06            mov    %eax,(%esi)
100121fe:  8b 40 08         mov    0x8(%eax),%eax     ; eax == 0
```

and the function it called, in the file as Microsoft ships it, is two
bytes and some padding:

```text
1000eba4:  eb 1e            jmp    0x1000ebc4
1000eba6:  cc cc cc ...
1000ebc4:  33 c0            xor    %eax,%eax
1000ebc6:  c3               ret
```

A function that always returns null, called by code that dereferences its
result. That function is `GetThread()`, the runtime's "which managed
`Thread` object is this OS thread" accessor, called everywhere. The file's
version cannot be the one that runs.

## The runtime rewrites it

The API trace around the time `GetThread` stops being null shows the
pattern:

```text
VirtualProtect(1009eba2, 0x1ac, PAGE_EXECUTE_READWRITE, ...)
TlsAlloc()
FlushInstructionCache(-1, 1009eba8, 3)
FlushInstructionCache(-1, 1009eba4, 4)
TlsAlloc()
FlushInstructionCache(-1, 1009ebb8, 3)
FlushInstructionCache(-1, 1009ebb4, 4)
...
TlsSetValue(8, 0x0080b9f0)                  ; later: a Thread object
```

The code that does it (at `0x101A43B9` in the file) builds a seven-byte
template on its stack:

```text
mov  eax, 0xa164                 ; bytes 64 A1
movb [esp+0x1a], 0xc3            ; byte  C3 at the end
lea  eax, [0xe10 + ecx*4]        ; ecx = the TLS index
mov  [esp+0x16], eax             ; the disp32 in between
```

`64 A1 disp32 C3` is `mov eax, fs:[0xE10 + 4 * index]; ret`. On 32-bit
Windows `fs` points at the thread's TEB, and `TEB+0xE10` is `TlsSlots`,
the 64 TLS values every thread carries in its TEB (indices 64 and up live
in `TlsExpansionSlots`; the code has a second template for those). The
runtime replaces its own `GetThread` and a few other accessors (three
stubs here, one per index it allocates) with inline TEB reads of the indices `TlsAlloc` just gave it, so that the
hottest accessor in the runtime is one instruction with no call into
kernel32.

The patching itself is careful. It refuses a stub that is not 4-byte
aligned (`test ebx, 3`), copies the template's tail (bytes 4 to 6) first,
flushes, and only then writes the first four bytes, over the `jmp`, as one
aligned 32-bit store, and flushes again. Another thread running
`GetThread` at that moment sees either the old `jmp` or the whole new
instruction, never half of each.

```mermaid
sequenceDiagram
    participant C as clr.dll startup
    participant K as kernel32 (OS)
    participant T as TEB of this thread
    participant G as GetThread stub in clr.dll
    C->>K: TlsAlloc()
    K-->>C: index n
    C->>G: write the tail "disp hi, C3", then the head "64 A1 disp lo"
    Note over G: now: mov eax, fs:[0xE10 + 4n]; ret
    C->>K: TlsSetValue(n, pThread)
    K->>T: TlsSlots[n] = pThread (Windows)
    Note over K,T: OTW stored it in its own table only
    C->>G: GetThread()
    G->>T: read fs:[0xE10 + 4n]
    T-->>G: 0 on OTW, pThread on Windows
```

OTW kept 32-bit TLS values in the subsystem: `TlsSetValue` was a system
call that wrote a Rust map, and `TlsGetValue` read it. Nothing ever
wrote `TEB+0xE10`. The rewritten `GetThread` read a zero, and the caller
read `[0 + 8]`.

(64-bit OTW processes were fine. There the TLS functions already ran as
machine code in the process, reading and writing `gs:[0x1480 + 8 * index]`,
the x64 TEB's `TlsSlots`, because they are called too often to be system
calls. The 32-bit side had never needed it.)

## The fix, and two details that come with it

`TlsSetValue` now also writes the value into the calling thread's TEB at
`0xE10 + 4 * index` for indices below 64; the subsystem's table stays the
value of record for the rest. Two things follow from putting values in
the TEB:

- **A new thread's TEB must start with empty slots.** OTW makes a new
  32-bit thread's TEB as a copy of the first thread's and then fixes the
  fields that differ (stack bounds, self pointer, ids). With values now in
  `TlsSlots`, the copy handed every new thread the first thread's
  `Thread` object, which is worse than null. The copy now clears
  `0xE10..0xF10`.
- **A reused index must be empty everywhere.** Windows zeroes a freed
  slot in every thread. OTW remembers the TEBs of threads that set values
  and clears the slot in all of them when the index is handed out again.

## The hosted runtime commits your stack

With TLS fixed, 32-bit .NET programs ran. The next test was a native
program that hosts the runtime itself through the documented hosting API:
`CLRCreateInstance`, `ICLRMetaHost::GetRuntime`,
`ICLRRuntimeInfo::GetInterface(CLSID_CLRRuntimeHost)`,
`ICLRRuntimeHost::Start`, `ExecuteInDefaultAppDomain`. Everything up to
`Start` worked in both widths. Then:

- the 32-bit host: `ICLRRuntimeHost::Start failed: 0x80004005` (E_FAIL);
- the 64-bit host: a fail-fast with `0x800703E9`, which is
  `HRESULT_FROM_WIN32(ERROR_STACK_OVERFLOW)`, on a thread that had used
  almost none of its stack.

The traces of both end the same way, on the thread setting itself up as a
managed thread:

```text
SetThreadStackGuarantee(...)
VirtualQuery(001ff8f4)        ; where is my stack?
VirtualQuery(00101000)        ; the bottom of it
VirtualAlloc(00101000, 0xF000, MEM_COMMIT, PAGE_READWRITE)
GetLastError()
RaiseException(0xE06D7363)    ; a C++ throw inside clr.dll
```

The runtime commits the reserved part of the thread's stack, from just
above `StackLimit` plus a guard page up to the committed part, so that it
can never fault on a stack page later (it reports stack overflow itself,
from a known margin, rather than discovering it). In the run started by
`_CorExeMain` (an ordinary .NET .exe) no such `VirtualAlloc` appeared in
the trace; started by a native host, it is the first thing `Start` did on
the host's thread and on the threads it created.

On Windows this commit is unremarkable: the pages are part of the
thread's stack reservation and `MEM_COMMIT` on reserved pages succeeds.
OTW maps a thread's stack whole when it makes the thread, outside the
bookkeeping `VirtualAlloc` keeps for its own reservations, and
`VirtualQuery` describes it as Windows would (reserved, guard page,
committed). But `VirtualAlloc(MEM_COMMIT)` looked only at its own
reservations, found none at that address, and failed. The runtime turned
that into E_FAIL in one build and a stack overflow in the other.

A commit that falls inside a thread's `[StackLimit, StackBase)` now
succeeds: the pages are there. Both hosts then print

```text
runtime v4.0.30319
Hello from a native host on .NET Framework 4.0.30319.42000, 32-bit
Run returned 7
```

and the 64-bit one the same with `64-bit`.

## What to take from it

- **The TEB is ABI, not an implementation detail.** Documented functions
  are not the only readers of `TlsSlots`; a runtime may compile its own
  readers at run time. If you implement TLS for Windows programs, keep
  the values where `fs:[0xE10]` (x86) and `gs:[0x1480]` (x64) find them,
  and keep new threads' slots empty.
- **"Returns null" stubs in a binary can be placeholders for code
  written at run time.** When disassembly of a crash shows a function
  that cannot possibly be right, look for `VirtualProtect` and
  `FlushInstructionCache` calls on its address in the trace.
- **Patch code the way clr.dll does** if you ever have to: tail first,
  then an aligned 4-byte store over the head, flushing after each.
- **The same runtime behaves differently depending on who started it.**
  A runtime started by an .exe and one started through a hosting API took
  different paths through thread setup here; testing only one of them
  would have missed the stack commit entirely.
