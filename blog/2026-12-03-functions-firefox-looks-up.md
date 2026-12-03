---
title: "98 GetProcAddress misses: the functions a program only asks about, and why \"just return NULL\" was not enough"
date: 2026-12-03
issue: [108]
tags: [firefox, kernel32, memory, sandbox, testing]
description: "Firefox looks up 19 Windows 8 and 10 functions at start and quietly falls back when they are missing. Adding them was a lesson in the difference between a function that is absent and one that is present but wrong: Firefox's hooking engine stops searching for memory the moment VirtualAlloc2 exists."
---

OTW is an operating system that runs unmodified Windows programs on its own
kernel by reimplementing the Win32 API. A missing *import* is loud: the
program's import table names the function, and OTW either binds it or
records a stub for it. A missing function that a program looks up with
`GetProcAddress` is quiet. The program asks, gets NULL, and takes another
path. Nothing breaks, nothing is logged unless you ask, and the program
behaves a little differently from how it does on Windows.

This post covers the quiet ones Firefox asks about, and why adding them
took more care than the size of each function suggested.

## The symptom: nothing, unless you trace it

With `OTW_TRACE_MODULES=1`, OTW logs every `GetProcAddress` that finds
nothing. A 240-second headless run of Firefox 161 in OTW's test runner
(`otw-vm --run`, the same Win32 layer the bare-metal kernel uses) logged 98
misses across 19 functions, and a baseline run before the fix showed the same:

```
 11 GetProcAddress(0xfff10000, GetCurrentPackageId) not found
  9 GetProcAddress(0xfff10000, VirtualAlloc2) not found
  9 GetProcAddress(0xfff10000, SetProcessDEPPolicy) not found
  9 GetProcAddress(0xfff10000, QueryInterruptTime) not found
  9 GetProcAddress(0xfff10000, GetCurrentThreadStackLimits) not found
  9 GetProcAddress(0xfff10000, BaseThreadInitThunk) not found
  9 GetProcAddress(0xbff30000, D3DKMTQueryStatistics) not found
  9 GetProcAddress(0xbfd00000, CoIncrementMTAUsage) not found
  7 GetProcAddress(0xfff10000, ApiSetQueryApiSetPresence) not found
  4 GetProcAddress(0xfff10000, GetCurrentPackageFamilyName) not found
  2 ... PrefetchVirtualMemory, IsUserCetAvailableInEnvironment,
        GetPointerInfo, GetPointerPenInfo
  1 ... SetProcessInformation, IsWindowArranged, getnameinfo,
        SetInputScopes, DllGetActivationFactory
```

Nine is the number of Firefox processes in that run (parent, content,
GPU, utility and so on), so most lookups happen once per process at
start. `0xfff10000` is KERNEL32's image in a 64-bit OTW process,
`0xbff30000` GDI32, `0xbfd00000` OLE32.

Each of these has a fallback in Firefox's source. Some fallbacks are
harmless: without `QueryInterruptTime` Firefox reads the interrupt time
some other way. Others change behaviour. Without `GetCurrentPackageId`,
Firefox cannot tell whether it runs as an MSIX package and takes the
unpackaged path, which happens to be the right answer, but for the wrong
reason. Without `BaseThreadInitThunk`, its DLL blocklist installs no
protection against threads injected through `LoadLibrary`.

## The obvious fix, and why it would have broken something

The tempting fix is to add 19 functions that "succeed" or "fail" in some
plausible way. One of them shows why that is dangerous.

Here is roughly what Firefox's function interceptor (`MMPolicies.h` in
mozglue) does when it needs memory for a trampoline within ±2 GiB of the
function it hooks:

```c++
static const StaticDynamicallyLinkedFunctionPtr<decltype(&::VirtualAlloc2)>
    pVirtualAlloc2(L"kernelbase.dll", "VirtualAlloc2");
if (!pVirtualAlloc2) {
  return Nothing();            // caller falls back to FindRegion()
}
// NB: MEM_ADDRESS_REQUIREMENTS::HighestEndingAddress is *inclusive*
MEM_ADDRESS_REQUIREMENTS memReq = {aRangeMin, aRangeMaxExcl - 1};
...
return Some(pVirtualAlloc2(aProcess, nullptr, aSize, MEM_RESERVE,
                           PAGE_NOACCESS, &memParam, 1));
```

The return type is `Maybe<PVOID>`. `Nothing()` means the function is not
there, so the caller searches for free memory itself with `VirtualQuery`.
`Some(nullptr)` means the function is there and said no, and the caller
gives up. Whether the function exists is part of the contract:

```mermaid
flowchart TD
    A["Interceptor needs trampoline space<br/>within ±2 GiB of the hooked code"] --> B{"GetProcAddress(kernelbase,<br/>&quot;VirtualAlloc2&quot;)"}
    B -- NULL --> C["Nothing():<br/>search with VirtualQuery itself"]
    C --> OK["trampoline placed, hook set"]
    B -- found --> D["VirtualAlloc2(MEM_RESERVE,<br/>MemExtendedParameterAddressRequirements)"]
    D -- address --> OK
    D -- NULL --> FAIL["Some(NULL): no search,<br/>hook not set"]
    style FAIL fill:#f8d7da,stroke:#a33
    style C fill:#fff3cd,stroke:#a80
```

Before the fix, OTW was on the yellow path: no `VirtualAlloc2`, so Firefox
searched itself and its hooks worked. A `VirtualAlloc2` that ignored its
extended parameters, or failed on them, would have moved OTW to the red
path, and hooks that worked before would have stopped working. So an absent
function is better than one that is present but wrong.

## Doing VirtualAlloc2 properly

`MEM_EXTENDED_PARAMETER` is 16 bytes: a type in the low 8 bits of the first
quadword, then a value or pointer. The type that matters is
`MemExtendedParameterAddressRequirements`, which points to
`{LowestStartingAddress, HighestEndingAddress, Alignment}`. The
validation follows Windows (and Wine's NtAllocateVirtualMemoryEx, which
documents the rules): the alignment is 0 or a power of two of at least the
64 KiB granularity, the lowest address is granularity-aligned, the highest
address is the last byte of a page and above the lowest, each type appears
at most once, and a base address and non-zero requirements together are
`ERROR_INVALID_PARAMETER`.

The search walks the address space as `VirtualQuery` describes it,
skipping runs that are in use and trying a reservation at each free aligned
address:

```mermaid
sequenceDiagram
    participant F as Firefox interceptor
    participant V as VirtualAlloc2 (OTW)
    participant Q as address space
    F->>V: 64 KiB, MEM_RESERVE, [0x100000, 0x7ffcffff]
    loop from the lowest aligned address
        V->>Q: VirtualQuery(candidate)
        alt used run
            Q-->>V: base, size, MEM_COMMIT
            Note over V: candidate = end of the run, aligned up
        else free
            V->>Q: VirtualAlloc(candidate, MEM_RESERVE)
            Q-->>V: 0x200000
        end
    end
    V-->>F: 0x200000
```

When the target is another process (the launcher process hooks its child's
NTDLL), the same search runs through OTW's cross-process requests: a query
and a reservation asked of the other process. With `OTW_TRACE_VMEM=1`, a
run after the fix shows one reservation per process, each satisfied:

```
8 [vmem] VirtualAlloc2 0x10000 in [0x100000, 0x7ffcffff] align 0x0 -> Ok(200000)
```

Placeholders (`MEM_RESERVE_PLACEHOLDER`, `MEM_REPLACE_PLACEHOLDER`) are
something OTW's memory manager does not have. Asking for one fails with
`ERROR_NOT_SUPPORTED` rather than handing back an ordinary reservation that
`VirtualFree(MEM_PRESERVE_PLACEHOLDER)` could not split later.

## BaseThreadInitThunk has to be code

`BaseThreadInitThunk(isInitialThread, start, parameter)` is where every
Windows thread begins after `RtlUserThreadStart`. It calls `start(parameter)`
and passes the result to `ExitThread`. It is undocumented, but Firefox's
DLL blocklist detours it: the patched version refuses threads whose start
address is `LoadLibraryA/W`, a classic injection technique.

A detour rewrites the first instructions of the target. Most functions
OTW hands out through `GetProcAddress` are 4-byte thunks into the
subsystem (`int 0x80; ret` on bare metal), and patching 13 bytes there
would overwrite the neighbouring functions' thunks. Firefox's disassembler
refuses such bytes, so the hook would fail safely, but it would still fail.
So `BaseThreadInitThunk` is machine code, built like the other functions
OTW runs inside the program:

```
48 83 EC 28     sub  rsp, 28h        ; shadow space, stack aligned for the call
49 8B C8        mov  rcx, r8         ; the parameter
48 8B C2        mov  rax, rdx        ; the routine
FF D0           call rax
8B C8           mov  ecx, eax        ; its result...
E9 xx xx xx xx  jmp  <system call>   ; ...to ExitThread
```

Its first 14 bytes are plain register moves, which a detour patcher can
relocate. A unit test runs it under Unicorn: the routine sees its parameter
and a 16-byte-aligned stack, and the system call gets its return value.

OTW's own threads do not start through this function yet, so the
blocklist's hook is installed but never called. That is the remaining gap.

## The others, briefly

| Function | What OTW answers, and why |
|---|---|
| `GetCurrentPackageId`, `…FamilyName`, `…Path`, `…Info` | `APPMODEL_ERROR_NO_PACKAGE` (15700): no program runs as a packaged app |
| `ApiSetQueryApiSetPresence(Ex)` | `STATUS_SUCCESS`, present when the loader would load the set. It returns NTSTATUS, although Firefox's sandbox declares it `BOOL` |
| `SetProcessDEPPolicy` | `FALSE`, `ERROR_NOT_SUPPORTED`: "supported for 32-bit processes only", since a 64-bit process always has DEP |
| `IsUserCetAvailableInEnvironment` | `FALSE`: no user-mode shadow stacks |
| `QueryInterruptTime` | 100 ns units since the machine started |
| `PrefetchVirtualMemory` | `TRUE` after checking its arguments: OTW maps memory whole, so there is nothing to read in ahead |
| `GetCurrentThreadStackLimits` | `DeallocationStack` (or `StackLimit`) and `StackBase` from the TEB |
| `Set/GetProcessInformation` | memory priority, power throttling (EcoQoS), leap seconds and memory exhaustion are validated and kept per process (Firefox throttles its background children). Machine type and protection level can be read |
| `D3DKMTQueryStatistics` | for DXGI's software adapter (its LUID): no segments, no nodes, nothing used |
| `CoIncrementMTAUsage` | a cookie, counted |
| `GetPointerInfo` and related | `ERROR_INVALID_PARAMETER`: OTW sends no `WM_POINTER`, so no pointer id is valid |
| `IsWindowArranged` | `FALSE`: no snapping |
| `MiniDumpWriteDump` | a real minidump: system, process, thread, module, exception and user streams |
| `getnameinfo` | numeric hosts (loopback gives the computer's name), well-known services, `NI_*` flags |
| `SetInputScopes` | kept per window |
| `DllGetActivationFactory` | the WinRT classes OTW has, otherwise `CLASS_E_CLASSNOTAVAILABLE` |

## Pinned

Each behaviour has a unit test of OTW's code alone: the address search
against a fake address space, extended-parameter validation, the dump's
stream layout, the thunk under an emulated CPU. The real-program test that
runs Firefox for 150 seconds (`tests/firefox_start.rs`, `make test-real`)
now also turns on `OTW_TRACE_MODULES` and fails if any of these 19 names
shows up as "not found" again.

## What it teaches

- **Look at the lookups as well as the imports.** A program's import table
  is only part of the API it uses. `GetProcAddress` misses are invisible by
  default, and every one is a branch the program takes that it does not
  take on Windows.
- **For an optional function, existing is part of the answer.** Programs
  probe with `GetProcAddress` and pick a strategy from the result. A stub
  that exists and fails can be worse than no function at all, as with
  `VirtualAlloc2` and Firefox's interceptor.
- **Hookable functions must look like functions.** Security software
  detours APIs. If an API is commonly hooked, give it a real prologue,
  not a trampoline slot.
