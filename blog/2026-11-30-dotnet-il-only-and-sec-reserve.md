---
title: "Running CoreCLR: IL-only DLLs, and a 2 TiB section mapped twice"
date: 2026-11-30
issue: []
tags: [dotnet, pe-loader, memory, kernel32]
description: "What CoreCLR needs from a Windows loader and memory manager: IL-only DLLs that are mapped but never run, and a SEC_RESERVE section whose two views share memory."
---

Getting the .NET 8 runtime (CoreCLR) to run a managed program on OTW turned
up two things about the Windows loader and memory manager that most native
code never exercises. Both are good illustrations of what "Windows
compatible" quietly includes. The target was `dotnet-counters`, a Microsoft
tool built for .NET 6+, run through `dotnet.exe` 8.0.34; at the end it ran to
completion on the test runner and on bare metal in OTW's Terminal (commit
221dc2b). There was no GitHub issue for this work; the evidence below is
from the commit messages.

## 1. An assembly is a DLL that must never run

The runtime loads every assembly, including the application's own DLL, with
`LoadLibraryEx`. A typical .NET assembly is built for "any CPU": a **PE32**
file (32-bit headers) whose CLR header has `COMIMAGE_FLAGS_ILONLY`. Windows'
loader allows such a file in a 64-bit process. OTW's did not, and failed
with `ERROR_BAD_EXE_FORMAT`, which the runtime reported as an
`EEFileLoadException`.

Letting it load was not enough. OTW then treated the assembly like any DLL:
it bound its imports (an IL-only assembly imports `mscoree.dll!_CorDllMain`)
and ran its entry point, including for `DLL_THREAD_ATTACH` on new threads.
That **jumped to address 0**.

The fix (commit a5c0b8c) follows Windows: an IL-only image in a 64-bit
process is mapped, with its imports left unbound, and nothing of it is run,
not even for new threads. The runtime reads the metadata from the mapping
itself.

```mermaid
flowchart TD
    L["LoadLibraryEx(assembly.dll) in a 64-bit process"] --> Q{"PE32 with<br/>COMIMAGE_FLAGS_ILONLY?"}
    Q -- "no: a native DLL" --> N["map, bind imports, run DllMain"]
    Q -- yes --> V1["OTW at first:<br/>ERROR_BAD_EXE_FORMAT<br/>(EEFileLoadException)"]
    Q -- yes --> V2["OTW next:<br/>bind mscoree.dll!_CorDllMain,<br/>run the entry point<br/>(also DLL_THREAD_ATTACH)"]
    V2 --> Z["jump to address 0"]
    Q -- yes --> W["Windows, and OTW after a5c0b8c:<br/>map it, imports unbound,<br/>nothing of it run"]
    W --> M["the runtime reads the metadata<br/>from the mapping"]
```

The same commit fixed three other loader assumptions the host made:

- `dotnet.exe` pins `hostfxr.dll` with
  `GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN, path)`, passing a
  **full path**. OTW matched only by file name and the host gave up with
  "Failed to pin library".
- `LOAD_LIBRARY_AS_IMAGE_RESOURCE` and `LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE`
  are data loads like `LOAD_LIBRARY_AS_DATAFILE`, of either bitness.
- `mscorrc.dll`, the runtime's resource strings, is a PE32+ image linked
  above 4 GiB **without relocations**. Since it has no code (no entry point),
  OTW now loads it below 4 GiB anyway.

## 2. W^X by double mapping, and a section that was copied

CoreCLR keeps JIT-compiled code W^X without ever flipping page protections.
It creates one huge section:

```
CreateFileMappingA(..., PAGE_EXECUTE_READWRITE | SEC_RESERVE, ...)
```

2 TiB, backed by the paging file, reserved, not committed. Then, for each 64 KiB piece it needs, it
maps the piece **twice**: once at an address it reserved, to execute
(`MapViewOfFileEx`), and once anywhere, to write (`MapViewOfFile`). It
commits the pages with `VirtualAlloc(MEM_COMMIT)` inside the view. It
writes code through the RW view and runs it through the RX view. That only
works if both views are the same physical memory.

OTW implemented views of paging-file-backed sections by **copying**. What
the runtime wrote through one view never reached the code it ran through
the other.

```mermaid
flowchart LR
    subgraph RT["CoreCLR"]
        W["JIT writes code"]
        X["thread runs code"]
    end
    subgraph VIEWS["two views of one 64 KiB piece"]
        RW["RW view<br/>MapViewOfFile, anywhere"]
        RX["RX view<br/>MapViewOfFileEx, at a reserved address"]
    end
    W --> RW
    X --> RX
    subgraph BEFORE["OTW before: each view a copy"]
        C1["copy 1"]
        C2["copy 2"]
    end
    subgraph AFTER["OTW after 6f157fe"]
        P["one piece of the 2 TiB SEC_RESERVE section,<br/>created when a view first reaches it"]
    end
    RW -. before .-> C1
    RX -. before .-> C2
    RW -- after --> P
    RX -- after --> P
```

The symptom was a failed check in the runtime's write barrier:

```
0xf0f0f0f0f0f0f0f0 == *(UINT64*)m_pRegionToGenTableImmediate
```

Commit 6f157fe changed the model:

- A section made with `SEC_RESERVE` keeps its memory in 64 KiB pieces,
  created when a view first reaches them. A view maps the pieces it covers,
  so every view of a piece is the same memory.
- `CreateFileMappingA` now goes to the section implementation (it had gone
  to the file-mapping copy path).
- `VirtualAlloc(MEM_COMMIT)` and `VirtualFree(MEM_DECOMMIT)` inside such a
  view succeed; decommitted pages read as zeros again.

## 3. The guard page the runtime looks for

The same commit fixed a misleading error. When a managed exception went
unhandled, the runtime printed `Stack overflow.` instead of the exception.
Before printing, CoreCLR checks that the thread's stack still has its guard
page; OTW's `VirtualQuery` did not describe one, so the runtime concluded
the stack was spent. `VirtualQuery` now describes a 64-bit thread's stack
(bounds from its TEB) as Windows lays it out: reserved at the bottom, a
guard page, then committed.

```mermaid
flowchart TB
    T["stack base, from the TEB: high addresses"] ~~~ C
    C["committed: the stack in use, growing down"]
    G["guard page: committed, PAGE_GUARD"]
    R["reserved"]
    B["stack limit, from the TEB: low addresses"]
    C --- G --- R ~~~ B
    G:::guard
    classDef guard stroke:#c60,stroke-width:2px
```

## 4. A trait that returned (start, size) instead of (first, last)

One more bug was in OTW's bare-metal kernel itself: its `mapped()` gave
`(start, size)` pairs where the trait specified `(first, last)` ranges. As a
result `VirtualQuery` called `coreclr.dll`'s own pages free, and the
runtime's reservations near its DLL landed on top of it; CoreCLR then
failed with `E_OUTOFMEMORY`. `map_exact` also now maps only where nothing
is mapped yet, matching the test runner.

## Smaller things the runtime needed

From commit 221dc2b, a sample of the rest: processor-group APIs for one
processor in group 0; thread contexts without extended state
(`GetEnabledXStateFeatures` says x87 and SSE only); `RaiseFailFastException`
ending the process with the record's code;
`RtlInstallFunctionTableCallback`, so the JIT's code heaps are found while
dispatching and unwinding exceptions; the top-level filter called for an
unhandled exception, so the runtime prints
`Unhandled exception. System.X: message` and the stack; and NLS globalization
functions (`FindNLSStringEx`, `NormalizeString`, calendar info), which .NET
uses when there is no ICU.

A related commit (54a2a8e) fixed a host-level surprise: OTW's command prompt
is 32-bit and keeps Windows 95's environment, so a 64-bit program started
from it had no `ProgramFiles`. The .NET application host looks for the
runtime in `%ProgramFiles%\dotnet`, and `GHelper.exe`, a .NET desktop program started from the Terminal,
reported
".NET Desktop Runtime is not installed". 64-bit children now get the NT
environment variables their parent lacks.

## What it teaches

- **"Any CPU" assemblies are PE32 files in 64-bit processes.** A loader must
  accept them, and must not treat them as native DLLs: no import binding,
  no entry point.
- **Double-mapped sections are how modern JITs do W^X.** CoreCLR depends on
  two views of one `SEC_RESERVE` section sharing memory, with commits done
  per view. Copy-based section emulation breaks it in ways that surface as
  impossible assertions.
- **Runtimes read the memory map to reason about themselves.** CoreCLR's
  "Stack overflow." and `E_OUTOFMEMORY` here both came from `VirtualQuery`
  telling it something untrue about its own stack and its own DLL.
