---
title: "mov cl, 13h; jmp CommonUnimpStub: how Windows 95 stubbed the NT-only API"
date: 2026-12-15
issue: [388]
tags: [kernel32, advapi32, emulation, installer, debugging]
description: "Windows 95's ADVAPI32 exports the NT-only security functions, and every one of them is three instructions that jump to an ordinal-only KERNEL32 export with a byte in CL saying how many arguments to pop and what to return. An emulator that dispatches API calls by their stack arguments has to give that one export a register convention of its own."
---

Windows 95 and 98 export far more of the Win32 API than they implement.
`LogonUserW`, `ObjectOpenAuditAlarmW`, `AddAuditAccessAce` and the rest of
the NT security API are all there in ADVAPI32's export table, so that a
program built for NT loads on Windows 9x and finds out at run time, from a
`FALSE` and `GetLastError() == ERROR_CALL_NOT_IMPLEMENTED`, that the call
did nothing. How those exports are built turns out to matter to anyone who
runs Windows 9x DLLs outside Windows 9x: an emulator, a loader, a binary
translator.

## The symptom

OTW runs Internet Explorer 5's offline installer under its headless runner
(`tests/ie5_setup.rs`). The installer copies a Windows 95 ADVAPI32.DLL of its
own (from `SETUPW95.CAB`), and Protected Storage, `pstores.exe`, which loads
it, ended at once:

```
[process] pstores.exe (process 0x1094) failed: guest execution error: unimplemented import KERNEL32.dll!#17
```

Nothing in the setup package imports KERNEL32 ordinal 17 by name; there is
no name. Scanning every PE file of the package for ordinal imports of
KERNEL32 found exactly one importer of #17:

```
all/SETUPW95.CAB/advapi32.dll KERNEL32.dll 17
```

## What ordinal 17 is

The IAT slot of #17 is used by a single instruction, `jmp *0xbfedb0f0`, at
`0xbfed1356`, and twenty places jump there. Each of them looks the same:

```
bfed1fe4:  xor    %eax,%eax
bfed1fe6:  mov    $0xe3,%cl
bfed1fe8:  jmp    0xbfed1356        ; jmp [KERNEL32!#17]
bfed2011:  xor    %eax,%eax
bfed2013:  mov    $0x11,%cl
bfed2015:  jmp    0xbfed1356
```

Ordinal 17 of the Windows 95 KERNEL32 is `CommonUnimpStub` (Wine's KERNEL32
has it too, as a register function).
It is not `stdcall` in any real sense: it reads its parameters from
registers. The byte in CL packs two fields:

| bits of CL | meaning |
|---|---|
| 0-3 | how many 4-byte arguments the stubbed function takes, so how many to pop |
| 4-7 | what to return: 15 → -1, 14 → 0x78 (`ERROR_CALL_NOT_IMPLEMENTED`), 13 → 0x32 (`ERROR_NOT_SUPPORTED`), 1 → 1, anything else → 0 |

So `mov cl, 0xE3` is a function of three arguments that returns the error
code 120 (for functions that return a Win32 error code rather than `BOOL`),
`mov cl, 0x11` one of one argument that returns `TRUE`, and `LogonUserW` is
`mov cl, 06h`: six arguments, `FALSE`. OTW also sets the last
error to `ERROR_CALL_NOT_IMPLEMENTED`, what programs check after an NT-only
call fails on Windows 9x. One shared routine, a byte of
metadata per export: a compact way to ship a whole API surface as
placeholders.

```mermaid
sequenceDiagram
    participant P as pstores.exe
    participant A as ADVAPI32 (Win95)
    participant K as KERNEL32 #17
    P->>A: call LogonUserW(6 args)
    Note over A: xor eax, eax<br/>mov cl, 06h<br/>jmp [KERNEL32!#17]
    A->>K: (return address and 6 args still on the stack)
    Note over K: pop 6 args (CL & 0Fh)<br/>EAX = table[CL >> 4]
    K-->>P: ret, EAX = 0
```

## Why an emulator trips on it

OTW, like most Win32 reimplementations, implements API functions in its own
code: the program's import slot points at a thunk, and the thunk's handler
reads the arguments off the guest stack and pops them, `stdcall`, by a
per-function argument count. That model has no room for a function whose
argument count lives in CL. Giving #17 any fixed count would leave the stack
wrong for every stub but one.

## The fix

The function became a few bytes of guest code, placed in the process like
OTW's other machine-code exports (`BaseThreadInitThunk`, `_EH_prolog`), that
turns the register convention into an ordinary `stdcall` call of one
argument and jumps to the system call:

```
movzx ecx, cl
pop   edx                  ; the caller's return address
mov   eax, ecx
and   ecx, 0Fh
lea   esp, [esp + ecx*4]   ; drop the stubbed function's arguments
push  eax                  ; CL: the system call's one argument
push  edx                  ; return straight to the caller
jmp   KERNEL32!#17's system call
```

The system call picks the value from the high nibble and sets the last
error. The import is bound to this code when a program is loaded, when a DLL
is loaded later, and by `GetProcAddress(kernel32, MAKEINTRESOURCE(17))`. A
Unicorn unit test runs the bytes with `CL = 0x13` and three arguments on the
stack and checks that the system call sees `0x13` as its argument with the
caller's return address above it and the three arguments gone.

## What it teaches

- An export table is not an implementation list. Windows 9x exported the NT
  API as stubs; a program's import of a function proves nothing about
  whether the system it ran on did anything with it.
- Ordinal-only private exports carry private conventions. KERNEL32's low
  ordinals (VxDCall0-8 at 1-9, `CommonUnimpStub` at 17, `GetProcessDword` at
  18) are called by Windows 9x system DLLs with conventions documented
  nowhere but in the callers' code; when a real DLL from that era runs
  against a reimplemented KERNEL32, disassembling its call sites is the
  documentation.
- A dispatcher built around "count the stack arguments" needs an escape
  hatch for register conventions. A few bytes of guest code that rewrite the
  call into the common shape kept the dispatcher unchanged.
