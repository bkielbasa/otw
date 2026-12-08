---
title: "32-bit Firefox's font list and launcher: a FLOAT in ST(0), a view in another process, and an IAT that must point into NTDLL"
date: 2026-12-08
issue: [207, 208]
tags: [firefox, directwrite, ntdll, processes, calling-conventions]
description: "32-bit Firefox stopped on MOZ_CRASH(Could not initialize gfxPlatformFontList) because OTW's DirectWrite spoke only the x64 convention. Making it speak stdcall was the first of five stops; the launcher process then needed a section view mapped into its child, and an import table whose NTDLL entries really lie in NTDLL."
---

[Last time](2026-12-08-a-wow64-stub-without-wow64.md) 32-bit Firefox 161
got its sandbox broker going and then stopped five seconds in, in xul.dll:

```
[module] GetProcAddress(0xbec80000, DWriteCreateFactory) not found
guest execution failed: guest execution error: unhandled CPU interrupt 3 at 0x11fef8e5
```

The `int3` follows a store of `MOZ_CRASH(Could not initialize
gfxPlatformFontList)` to `gMozCrashReason`. Firefox on Windows has one
font list left, the DirectWrite one, and OTW's DirectWrite answered only
64-bit callers. This post follows the run from there to a 32-bit Firefox
whose launcher sets up its child's DLL blocklist and whose browser process
finishes its UI start-up (`final-ui-startup`) headless.

## Stop 1: one implementation, two calling conventions

OTW's DirectWrite (`dwrite.rs`) is a set of COM objects whose methods are
thunks into Rust: the factory, the system font collection, families,
fonts, localized strings, font faces, files, streams, rendering
parameters, glyph-run analyses, GDI interop and font fallback. It was
written for x64 code, and five things about it are x64-only:

| | x64 | i386 (32-bit Windows COM) |
|---|---|---|
| vtable entries, object's vtable pointer | 8 bytes | 4 bytes |
| who removes the arguments | caller (nothing to pop) | the method: `stdcall`, `ret 4·n` |
| a FLOAT argument | XMM register of its position | its own 4-byte stack slot |
| a FLOAT result (`GetGamma`, ...) | XMM0 | the x87 stack, ST(0) |
| a `UINT64` by value (`ReadFileFragment`) | one register | two slots, low half first |

and every structure with a pointer in it moves: `DWRITE_GLYPH_RUN` is
face, em size, count, indices, advances, offsets at 0, 8, 12, 16, 24, 32
on x64 and at 0, 4, 8, 12, 16, 20 on i386.

The 64-bit code got away with popping "10 arguments" for every method,
because an x64 callee pops nothing. A 32-bit callee that pops the wrong
number wrecks its caller's stack, so each of the 87 methods now has its
exact count from the SDK prototypes (`this` plus its arguments, plus one
more slot for each 64-bit value), and a unit test walks every entry name
to make sure none is missing.

FLOAT arguments turned out to be the easy part. The x64 code reads argument
*i*'s float from XMM register *i* (the x64 convention numbers registers by
argument position, not by type), and on i386 argument *i* is stack slot
*i*. One helper reads either, so `CreateCustomRenderingParams(gamma,
contrast, cleartype, geometry, mode, &params)` is the same code for both.

FLOAT results are harder. A system call returns in EAX; a 32-bit caller of
`IDWriteRenderingParams::GetGamma` reads ST(0). The Rust side now returns
the float's bits in EAX, and the three getters' vtable entries do not point
straight at their thunks but at seven instructions placed once per process:

```
FF 74 24 04     push dword [esp+4]   ; a copy of `this`
E8 08 00 00 00  call +8              ; the jmp below: the system call,
                                     ; which pops the copy (ret 4)
50              push eax
D9 04 24        fld  dword [esp]     ; EAX's bits onto the x87 stack
58              pop  eax
C2 04 00        ret  4               ; the caller's `this`
E9 xx xx xx xx  jmp  <the method's thunk>
```

A unit test runs it under Unicorn with a fake thunk returning 2.5 and
checks the caller's `fstp` stores 2.5 and ESP moved by 8.

```mermaid
sequenceDiagram
    participant X as xul.dll (32-bit)
    participant V as vtable entry (machine code)
    participant T as thunk (system call)
    participant R as dwrite.rs
    X->>V: push this; call [vtbl+12] (GetGamma)
    V->>T: push copy of this; call
    T->>R: DW_Params_GetGamma(this)
    R-->>T: EAX = bits of 1.8f, pop 1 slot
    T-->>V: ret 4
    Note over V: push eax / fld dword [esp] / pop eax
    V-->>X: ret 4, result in ST(0)
```

Routing was a few lines: the 32-bit dispatcher sends `dwrite.dll` to the
same `dwrite::call`, its stack slots widened (the two halves of a
`UINT64` joined), and GetProcAddress finds `DWriteCreateFactory` because
the 32-bit argument-count table now knows it.

With that, the `MOZ_CRASH` was gone and Firefox ran its event loop for the
whole five-minute run. The log said something else, though:

```
[event log] type 0x1 id 0x80070507
```

That is the launcher process (#208).

## Stop 2: a view of a section in another process

When firefox.exe starts without `-contentproc`, it is a small *launcher*:
it starts the real browser process suspended, sets up a DLL blocklist in
it from outside, and lets it run. Part of that is sharing a page of
trampolines with the child: `CreateFileMappingW(INVALID_HANDLE_VALUE, ...,
PAGE_EXECUTE_READWRITE | SEC_RESERVE, 64 KiB)`, a local view to write
into, and `MapViewOfFileNuma2(section, child, ...)` for the child's view.
OTW had no `MapViewOfFileNuma2` in KERNELBASE, and its `NtMapViewOfSection`
answered STATUS_INVALID_PARAMETER for any process but the caller.
0x80070507 is the launcher reporting exactly that.

Both now work across processes the way OTW's `VirtualAllocEx` and
`WriteProcessMemory` already did: the section handle is duplicated into
the target, and the target, which is waiting suspended in its start-up,
serves the request and maps the view itself (`remote::serve`). The two
views are backed by the same pages, so the trampolines the launcher writes
are the ones the child runs. The same functions exist in the 64-bit build
of mozglue and firefox.exe, so 64-bit Firefox's launcher takes this path
too.

## Stop 3: the launcher wants firefox.exe's IAT to point into NTDLL

The next run logged a different code, 0x8007000D (ERROR_INVALID_DATA). No
API call failed: the launcher had hooked the child's `NtMapViewOfSection`,
called `GetModuleHandleW(L"ntdll.dll")`, and then given up in its own
code. Its source file name is in the binary next to the error
(`browser\app\winlauncher\DllBlocklistInit.cpp`, line 0x7E). OTW's
`OTW_TRACE_PC` (registers printed when chosen instructions run) on the
branches of that function showed which check it was:

```
[pc] 0x40bb2b thread 4100     ; no cached thunk: take the bounds path
[pc] 0x40be20 thread 4100     ; GetIATThunksForModule("ntdll.dll", ntdll bounds) -> Nothing
[pc] 0x40beb1 thread 4100     ; LAUNCHER_ERROR_FROM_WIN32(ERROR_INVALID_DATA)
```

The launcher walks *its own* firefox.exe's import address table for
ntdll.dll and requires every entry to lie inside NTDLL's image; then it
copies those entries over the child's table, as a defence against the
child's IAT having been tampered with. On Windows the loader bound them
to NTDLL's exports. Under OTW every import is bound to a thunk outside any
image.

Since #194 a process's NTDLL image has an export table whose entries are
16-byte stubs inside the image, at the same addresses in every process.
So as each process starts, the main image's imports from ntdll.dll are now
bound to those stubs: `NtClose` goes through `mov eax, n; mov edx,
...; call edx` into its system service, `RtlAllocateHeap` through a `jmp`
to its thunk. The launcher's copy into the child is then correct too.

```mermaid
sequenceDiagram
    participant L as launcher (firefox.exe)
    participant O as OTW
    participant C as browser process (suspended)
    L->>O: CreateProcess(firefox.exe, CREATE_SUSPENDED)
    O->>C: starts, binds its NTDLL imports to NTDLL's stubs, waits
    L->>O: CreateFileMappingW(-1, PAGE_EXECUTE_READWRITE | SEC_RESERVE, 64 KiB)
    L->>O: MapViewOfFileNuma2(section, child)
    O->>C: duplicate the section, map a view (remote::serve)
    C-->>L: view at 0x20000000
    L->>C: read NTDLL's NtMapViewOfSection stub, patch it to jump to the trampoline
    L->>L: walk own IAT for ntdll.dll: all inside 0xFFF00000..0xFFF10000?
    L->>C: copy the 37 NTDLL entries into the child's IAT
    L->>O: ResumeThread(child)
```

## Stops 4 and 5: a wait to unregister, and a 16-byte structure

The launcher had one more 32-bit gap before that point: it unregisters its
wait on the child with `UnregisterWaitEx(wait, event)`, which the 32-bit
path did not have (only `UnregisterWait`), and the call stopped the
process. In a 32-bit process OTW's waits have no thread and never fire, so
unregistering one now returns at once and sets the completion event the
caller hands it, as the wait's thread would have.

The content process then stopped on an IPC assertion:

```
IPDL protocol error: Shared memory PlatformHandle is not safe to map
```

Chromium's shared memory code (which Firefox's IPC uses) checks every
section handle it receives with `NtQuerySection(SectionBasicInformation)`
and accepts it only if its attributes are exactly SEC_COMMIT. It asks with
a 16-byte buffer, the size of `SECTION_BASIC_INFORMATION` with 4-byte
pointers. OTW's NtQuerySection wanted 24 bytes, the 64-bit layout, and
failed, so no shared memory was ever "safe". The structure is now laid out
for the caller's pointer size (base, attributes, size at 0, 4, 8 in a
32-bit process; 0, 8, 16 in a 64-bit one).

## Where it is now

Headless (`otw-vm --run firefox.exe --args "-wait-for-browser -no-remote
-profile C:\profile about:blank"`, `-wait-for-browser` so the launcher stays
until the browser ends; the headless runner ends with its first process),
the launcher sets up the child's blocklist with no event log entry, and
the browser process writes a complete profile (`cookies.sqlite`,
`cert9.db`, `extensions.json`, the start-up cache) and records
`{"profile-after-change":true,"final-ui-startup":true}` in
`sessionCheckpoints.json`, running until the 400 s timeout with no error.

On bare metal (a mini2 VM, x86_64 kernel, Firefox started from the Menu)
the launcher now does its job and steps aside:

```
OTW kernel: running C:\Program Files\Mozilla Firefox\firefox.exe (32-bit, 4 modules, 18855 imports)
OTW kernel: process 0x100c starts alongside 0x1004: "C:\Program Files\Mozilla Firefox\firefox.exe"
OTW kernel: C:\Program Files\Mozilla Firefox\firefox.exe ran 39 ms, 799 system calls, 1 threads
OTW kernel: firefox.exe exited with 0
OTW kernel: process 0x10e0 starts alongside 0x100c: "...firefox.exe" -contentproc ... (GPU process)
OTW kernel: process 0x11bc starts alongside 0x100c: "...firefox.exe" -contentproc -isForBrowser ...
OTW kernel: process 0x11e4 starts alongside 0x100c: "...firefox.exe" -contentproc ...
```

The launcher exits with 0 after 39 ms, the browser process starts its GPU
process and two content processes, and none of them crashes in four
minutes. No window appears in that time, though. That is the next stop
(#236); the first suspect is a 1 GiB `MapViewOfFile` the browser process
cannot fit. (These runs also carried #192's `IsGUIThread` fix, which is not
on master yet: without it the browser process stops on that import.)

```mermaid
flowchart LR
    A["MOZ_CRASH: no<br/>gfxPlatformFontList"] -- "DirectWrite for<br/>32-bit callers (#207)" --> B["launcher: 0x80070507<br/>no view in the child"]
    B -- "NtMapViewOfSection /<br/>MapViewOfFileNuma2<br/>across processes (#208)" --> C["launcher: 0x8007000D<br/>IAT outside NTDLL"]
    C -- "bind NTDLL imports<br/>to NTDLL's stubs" --> D["UnregisterWaitEx,<br/>NtQuerySection 16 bytes"]
    D --> E["browser: final-ui-startup"]
```

## What it teaches

- "Same code for 32 and 64 bits" works for the logic and not for the edges:
  who pops the stack, where a float goes in and where it comes out, and
  how wide a pointer in a structure is. Each one has to be decided per
  method, and a table with a unit test that checks it covers every method
  is cheaper than finding the one that is wrong by a corrupted stack.
- A FLOAT result in ST(0) cannot come from a system call. Seven bytes of
  machine code in front of the call can put it there.
- Integrity checks see the loader's work. Firefox's launcher does not just
  call NTDLL, it checks that its import table *points into* NTDLL. An OS
  that binds imports to its own thunks has to bind these where Windows
  would.
- A structure's size is part of the API. `NtQuerySection` with 16 bytes is
  a correct call in a 32-bit process, and refusing it made every shared
  memory handle look unsafe.
