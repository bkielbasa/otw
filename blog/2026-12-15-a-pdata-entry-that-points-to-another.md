---
title: "A .pdata entry that points to another: how a cold block made MSVC's stack-cookie check fail fast"
date: 2026-12-15
issue: [443]
tags: [seh, dotnet, ntdll, pe-loader, emulation, debugging]
description: "On x64 Windows a RUNTIME_FUNCTION whose UnwindData has bit 0 set is not unwind data: it points to the entry of the function the block was split from. RtlLookupFunctionEntry follows it. An unwinder that does not hands the C++ frame handler the wrong UNWIND_INFO, and __GSHandlerCheck fails fast with 0xC0000409 the first time an exception leaves a cold block."
---

x64 Windows finds how to unwind a function through the image's exception
directory, `.pdata`: a sorted array of `RUNTIME_FUNCTION { BeginAddress,
EndAddress, UnwindData }`, all RVAs. `UnwindData` points to an
`UNWIND_INFO`: the prolog's codes, the frame register, and, for a
function with a handler, the handler's RVA and its data. Every
`UNWIND_INFO` is 4-byte aligned. So bit 0 of `UnwindData` is free, and
Windows uses it.

Compilers that optimise with profiles (MSVC's PGO, `/LTCG`) move the
rarely run blocks of a function away from it, into a cold section. Such
a block is not a function: it has no prolog, it runs on its function's
frame. It still needs a `.pdata` entry, or a stack walk from inside it
would fail. Its entry's `UnwindData` is the RVA of the *function's*
`RUNTIME_FUNCTION`, with bit 0 set (`RUNTIME_FUNCTION_INDIRECTION`).
`RtlLookupFunctionEntry` follows that link and returns the function's
entry. Wine's `find_function_info` does the same. An unwinder that
returns the block's own entry is wrong in a way nothing reports until an
exception goes through a block like that.

## The symptom

A WinForms program built for the .NET Framework 4.8 ran on OTW, an OS
that reimplements the Win32 API and runs Microsoft's own `clr.dll`. It
ended before its form came up:

```
[eh64] RaiseException 0xe06d7363 from VCRUNTIME140_CLR0400.dll+0x44f2
[eh64]   C++ exception: .PEAVEEMessageException@@, ...
[eh64] frame 0x1fbb70 at 0x401feb66 (clr.dll): handler 0x401fd37c
[eh] unhandled exception 0xc0000409 at 0x401fd3b4
```

The C++ exception was expected. Just before it, the framework had asked
`bcrypt.dll` for `BCryptGetFipsAlgorithmMode`, which OTW did not have
yet. `clr.dll` turns the missing export into an `EEMessageException`,
and the framework catches it as an `EntryPointNotFoundException`. The
exception never got to that catch. `0xC0000409` is
`STATUS_STACK_BUFFER_OVERRUN`, the fail-fast code a `/GS` stack cookie
check raises. The program had not overrun anything, but the check still
failed. It was not in the function that threw either: it was in the
frame handler OTW called for that frame.

## Following the address

The handler is `clr.dll+0x1ed37c`. Disassembled:

```
1801ed395: mov  0x38(%r9),%rbx        ; DispatcherContext->HandlerData
...
1801ed3ab: lea  0x4(%rbx),%r8         ; the GS data, after the FuncInfo RVA
1801ed3af: call 0x1801a4ad0           ; __GSHandlerCheckCommon
1801ed3b4: ...                        ; <- the "exception address"
```

This is `__GSHandlerCheck_EH`, the handler MSVC gives a function that has
both C++ `try` blocks and a stack cookie. Before it handles the C++
exception it checks the frame's cookie. `__report_gsfailure` reports the
return address of the check, so `0x...3b4` is where the check was called
from. The check itself (`0x1801a4ad0`):

```
1801a4aef: mov   (%rax,%r10,1),%rdx  ; the cookie, at EstablisherFrame + offset
1801a4af3: mov   0x10(%rbx),%rax     ; DispatcherContext->FunctionEntry
1801a4af7: mov   0x8(%rax),%ecx      ;   ->UnwindData
1801a4afa: add   0x8(%rbx),%rcx      ; + DispatcherContext->ImageBase
1801a4afe: testb $0xf,0x3(%rcx)      ; UNWIND_INFO.FrameRegister?
1801a4b02: jne   ...                 ;   yes: XOR with frame + FrameOffset*16
1801a4b08: xor   %rdx,%r9            ; cookie ^ EstablisherFrame
1801a4b0f: jmp   __security_check_cookie
```

The function stored its cookie XORed with its frame base. The check
recomputes that base. If the function has a frame register, the base is
`EstablisherFrame + FrameOffset * 16` from the function's `UNWIND_INFO`.
It does not read that from the image itself: it reads
`DispatcherContext->FunctionEntry`. That is whatever the dispatcher got
from `RtlLookupFunctionEntry`.

## The function entry

The faulting frame was at `clr.dll+0x1eeb66`. Its `.pdata` entry, dumped
with a few lines of Python:

```
func 1eeaaa-1eeb68
 unwind@a84509   <- odd: not an UNWIND_INFO
indirect -> 390058-390184
 unwind@8aab60 ver 1 flags 4 (chained) prolog 0 codes 0
  chained 4334c-43454
   unwind@878710 ver 1 flags 3 prolog 60 codes 11
     push rbp/rsi/rdi..., sub rsp 0x310, saves rbx/rsi/rdi
    handler 1ed37c data: FuncInfo 0x8ee0c0, GS cookie at +0x300
```

`0x1eeaaa-0x1eeb68` is a cold block of the function at `0x4334c`. Its
`UnwindData`, `0xa84509`, is odd: it points to the `RUNTIME_FUNCTION` at
`0xa84508`, the function's entry. That entry's unwind data is chained to
the main body's, which has the handler and the cookie.

```mermaid
flowchart LR
    pc["pc = clr+0x1eeb66<br/>(cold block)"] --> e1["RUNTIME_FUNCTION<br/>1eeaaa-1eeb68<br/>UnwindData = 0xa84509 (bit 0)"]
    e1 -- "bit 0: points to an entry" --> e2["RUNTIME_FUNCTION<br/>390058-390184<br/>UnwindData = 0x8aab60"]
    e2 --> u1["UNWIND_INFO (chained)<br/>no codes"]
    u1 -- chain --> u2["UNWIND_INFO of 4334c<br/>prolog, frame size<br/>handler __GSHandlerCheck_EH"]
    e1 -. "read as UNWIND_INFO by mistake" .-> bad["bytes at 0xa84509<br/>FrameRegister = 4, FrameOffset = 8"]
```

OTW's `RtlVirtualUnwind` already knew about bit 0: given the block's
entry, it took the unwind data from the entry it pointed to, so the
walk itself came out right and found the right handler. But its
`RtlLookupFunctionEntry` returned the block's own entry, and that is
the entry the dispatcher put in `DispatcherContext->FunctionEntry`.
`__GSHandlerCheckCommon` then read `0xa84509` as an `UNWIND_INFO`. Byte
3 there is `0x84`: frame register 4, offset 8. The function has no frame
register, but the check now thought it did, XORed the cookie with
`frame + 0x80`, and called `__fastfail`.

```mermaid
sequenceDiagram
    participant T as clr.dll (cold block)
    participant D as exception dispatcher
    participant L as RtlLookupFunctionEntry
    participant H as __GSHandlerCheck_EH
    participant C as __GSHandlerCheckCommon
    T->>D: RaiseException(0xE06D7363)
    D->>L: pc in 1eeaaa-1eeb68
    L-->>D: the block's entry (should be the function's)
    D->>H: (record, frame, context, DispatcherContext)
    H->>C: cookie check
    C->>C: UNWIND_INFO = base + FunctionEntry->UnwindData = 0xa84509
    C->>C: FrameRegister 4? cookie ^ (frame + 0x80)
    C-->>T: __fastfail: 0xC0000409
```

## What Windows does

The runner's `clr.dll` on GitHub's `windows-latest` (a newer build) has no
such blocks, and nor do its `ntdll.dll` and `kernelbase.dll`. So the check
on real Windows used a table of its own: two entries added with
`RtlAddFunctionTable`, the second (`0x200-0x240`) with `UnwindData =
0x1000 | 1` pointing at the first:

```
added: piece 0x200-0x240 -> the function's entry (begin 100, base the table's)
added: unwound from the piece's entry at +2: rip 0 rsp +8 frame +0
```

`RtlLookupFunctionEntry` gives the function's entry, for added tables as
for images. `RtlVirtualUnwind` does *not* follow bit 0 when it is given
the block's entry directly. It reads the odd address as unwind data
(here no codes, so it pops a return address like a leaf). The contract
is that you hand `RtlVirtualUnwind` what `RtlLookupFunctionEntry`
returned. OTW now does both as Windows does. The lookup follows the
link, and the unwind takes the entry as given.

## The fix and what it unblocked

The change is a few lines in the lookup: after the binary search, while
`UnwindData & 1`, go to `ImageBase + (UnwindData & ~1)`. Wine loops as
well; a bounded loop keeps a corrupt table from hanging the walk. The
unit test builds an image whose `.pdata` has a block pointing at its
function, raises an exception inside the block, and checks that
`DispatcherContext->FunctionEntry` is the function's entry.

With it, the `EntryPointNotFoundException` was caught where the framework
expects it. Three small APIs later (`BCryptGetFipsAlgorithmMode`,
`CryptGetDefaultProviderW`, GDI+'s `GdipCreateHalftonePalette`), the form
came up, took typing and Enter, and closed on Alt+F4.

## What it teaches

- **Bit 0 of `RUNTIME_FUNCTION.UnwindData` is a pointer tag.** Anything
  that answers `RtlLookupFunctionEntry` must follow it: an emulator, a
  debugger's unwinder, a crash reporter, a Rust or C++ unwinding library
  that reads `.pdata` itself. Programs built with PGO and `/LTCG` are full
  of these entries: this `clr.dll` has them, the runner's newer one has
  none.
- **The walk can be right and the handler still wrong.** OTW's unwinder
  handled the tag in `RtlVirtualUnwind`, so every frame was found and
  every register restored. Only the handler saw the bad entry, because
  MSVC's GS check reads `DispatcherContext->FunctionEntry` itself to find
  the frame register.
- **`0xC0000409` at a frame handler is not an overrun.** The address
  `__report_gsfailure` reports is the return address of the check. If
  that is inside a language handler, look at what the dispatcher gave the
  handler (`EstablisherFrame`, `FunctionEntry`, `ImageBase`) before you
  look for a buffer.
- **Ask Windows when the binary you have can't show it.** The behaviour
  had to be checked on a table built by hand with `RtlAddFunctionTable`,
  because the system DLLs on the test machine had no such entries. That
  check also showed that `RtlVirtualUnwind` does not follow the tag,
  which OTW had been doing.

The `SecurityException` this program hit first ("Unable to retrieve
security descriptor for this frame", in `WindowsIdentity.Impersonate`)
came from a different gap in the same unwinder, fixed shortly before:
see [the pointers RtlVirtualUnwind
forgot](2026-12-15-the-pointers-rtlvirtualunwind-forgot.md).
