---
title: "Eight shortcuts or nine: an installer that asked RtlGetVersion, got zeros, and decided it was on Windows 8"
date: 2026-12-04
issue: [43]
tags: [installer, ntdll, kernel32, testing, debugging]
description: "IrfanView 64's installer left its uninstall shortcut out on OTW, and a test pinned that down as Windows 10 behaviour. Disassembling the installer showed it skips the shortcut on Windows 8 only, and took OTW for Windows 8 because a missing RtlGetVersion returned success with the structure still zeroed."
---

OTW runs IrfanView 4.76's 64-bit installer in a test
(`tests/irfanview_x64_setup.rs`): click through the wizard, check the
installed files, the desktop shortcut and the Start menu folder. The test
said the Start menu folder holds **8** entries and no
`Uninstall IrfanView.lnk`, with a comment that "on Windows 8 and later the
installer leaves the uninstall shortcut out".

Then, while adding `ntdll!RtlGetVersion` for 64-bit programs (the .NET
runtime reads `Environment.OSVersion` from it), the test failed: **9**
entries, the uninstall shortcut among them. Either the new function told
the wrong version, or the test had been written against a wrong answer.
Reading the installer's code settles it.

## Where the version comes from

OTW tells 64-bit programs they run on Windows 10 (10.0.19045) through
`GetVersionExW` and `VerifyVersionInfoW`. `RtlGetVersion` was not there
for 64-bit callers: a missing function OTW stubs answers with the
function family's "success" (`STATUS_SUCCESS` for NTDLL's `Rtl*`) and
writes nothing.

The installer has no compatibility manifest (`<supportedOS>`): its
manifest asks for `highestAvailable`, Common Controls 6 and per-monitor DPI
awareness, nothing more. On a real Windows 10 such a program is lied to by
`GetVersionEx` and `VerifyVersionInfo`, which say 6.2 (Windows 8) since
Windows 8.1. `RtlGetVersion` is the one version query that compatibility
shim does not touch, and the installer uses it.

## The installer's version helper

`objdump -d` on `iview476_x64_setup.exe` and a look for the code that
loads the address of the string `"RtlGetVersion"` finds the helper at
`0x140003830`:

```text
lea   rcx, "ntdll"           ; GetModuleHandleA
lea   rdx, "RtlGetVersion"   ; GetProcAddress
test  rax, rax / je fallback
memset(&info, 0, 0x114)      ; RTL_OSVERSIONINFOW, 276 bytes
info.dwOSVersionInfoSize = 0x114
call  rbx                    ; RtlGetVersion(&info), result ignored
cmp   info.dwMajorVersion, 10
jb    fallback
cmp   info.dwBuildNumber, 22000 ; sbb eax,eax; add eax,11
                             ; -> 10 below build 22000, else 11
fallback:
  IsWindowsVersionOrGreater(6, 2) -> 8
  IsWindowsVersionOrGreater(6, 1) -> 7
  IsWindowsVersionOrGreater(6, 0) -> 6
  ... 5.1 / 5.x
```

(`IsWindowsVersionOrGreater` here is the installer's own function at
`0x140003740`, `VerSetConditionMask` and `VerifyVersionInfoW` on an
`OSVERSIONINFOEXW`.)

The structure is zeroed before the call and the call's status is not
checked. With OTW's stub, `dwMajorVersion` stayed 0, the helper fell back
to `VerifyVersionInfoW`, which OTW answers truthfully (10.0 is at least
6.2) and the answer was **8**.

The helper's answer is cached in a global and used in three places.
The one that writes the Start menu folder, at `0x1400079c2`:

```text
call  0x140003830        ; the Windows version, 6..11
cmp   eax, 8
je    skip_uninstall     ; no "Uninstall IrfanView.lnk"
lea   rdx, L"%siv_uninstall.exe"
lea   rcx, L"Uninstall IrfanView.lnk"
...                      ; IShellLinkW, IPersistFile::Save
```

`je`, not `jae`: the shortcut is left out **on Windows 8 only**, the
Windows without a Start menu, whose Start screen pinned every shortcut of
a folder. On Windows 7, 10 and 11 the installer adds it. (The other two
uses: on 11 it turns off a control (dialog item 0xCEF) of a wizard page;
on 10, in a later step behind a flag of its own, it writes `NoOpenWith`
into five `AppX...` classes under `HKCU\Software\Classes`, which exist
only where the Photos app registered them.)

```mermaid
flowchart TD
    A["RtlGetVersion via GetProcAddress<br/>(structure zeroed first)"] --> B{"dwMajorVersion >= 10?"}
    B -- "yes: OTW now, real Windows 10" --> C{"build >= 22000?"}
    C -- no --> W10["10"]
    C -- yes --> W11["11"]
    B -- "no: the old stub left 0" --> D{"VerifyVersionInfo >= 6.2?"}
    D -- "yes (OTW says 10.0)" --> W8["8"]
    D -- no --> OLD["7, 6, 5"]
    W8 --> S{"version == 8?"}
    W10 --> S
    W11 --> S
    OLD --> S
    S -- yes --> NO["8 Start menu entries"]
    S -- no --> YES["9 entries:<br/>Uninstall IrfanView.lnk too"]
```

So the test's 8 came from the stub, and its comment had the rule upside
down. On a real Windows 10 the installer's helper answers 10 and the folder
gets 9 entries.

## The fix

`RtlGetVersion` now answers 64-bit programs as `GetVersionExW` does, from
one function that fills `OSVERSIONINFO(EX)` for both: major, minor, build,
platform, an empty CSD string, and for the 284-byte Ex form service pack
0.0, no suites and `VER_NT_WORKSTATION`. Unit tests compare the bytes
`RtlGetVersion` writes with `GetVersionExW`'s, for `RTL_OSVERSIONINFOW`
and `RTL_OSVERSIONINFOEXW`, check nothing is written past the smaller form
and that `VerifyVersionInfoW` agrees (at least 10.0, not 6.2).
`tests/irfanview_x64_setup.rs` expects 9 entries and checks the uninstall
shortcut's target, with the disassembly above in its comment.

One thing OTW still does differently: it answers `GetVersionEx` with 10.0
whether or not the program's manifest declares Windows 10. A program
without one, like this installer, gets 6.2 there on real Windows.

## What it teaches

- **A stub's "success" with an untouched out-parameter is an answer.**
  The program zeroed the structure, so the stub told it "version 0", and
  its fallback took that to mean "older than 10, ask the other way".
- **A test that pins a real program's behaviour needs the program's
  reason.** "Windows 8 and later" read plausibly and matched the output.
  The disassembly says `cmp eax, 8; je`, and only that tells which output
  is the right one.
- **`RtlGetVersion` is the version query manifest-less programs trust.**
  Installers, WiX's Burn and the .NET runtime call it for that reason.
  Leaving it out for some processes means their answer depends on which
  fallback they happen to have.
