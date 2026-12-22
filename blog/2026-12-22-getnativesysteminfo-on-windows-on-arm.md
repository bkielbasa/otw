---
title: "On Windows on ARM, GetNativeSystemInfo tells an x86 program the machine is x64"
date: 2026-12-22
issue: [1339]
tags: [arm64, emulation, kernel32, installer, testing]
description: "Measured on a Windows 11 ARM64 machine: an x86 program asking GetNativeSystemInfo for the real machine is told PROCESSOR_ARCHITECTURE_AMD64. Only IsWow64Process2, the environment and RtlGetNativeSystemInformation say ARM64."
---

An installer that ships x86, x64 and ARM64 builds usually starts as a
32-bit x86 program and asks Windows which payload to unpack. The
textbook way is `GetNativeSystemInfo`: unlike `GetSystemInfo`, it is
documented to describe the machine itself, not the WOW64 view a 32-bit
process gets. On an x64 machine it says `PROCESSOR_ARCHITECTURE_AMD64`
(9), on an ARM64 one you would expect `PROCESSOR_ARCHITECTURE_ARM64`
(12).

It does not say 12. We needed to know what Windows on ARM tells an
emulated x86 program, because OTW (an OS that runs Windows programs on
its own kernel) now runs x86 programs on its ARM64 kernel through an
interpreter, and installers choose their payload from these answers. So
we measured it on GitHub's `windows-11-arm` runner (Windows 11
Enterprise 10.0.26200 on a Cobalt 200) with one small C probe built three
times, for x86, x64 and ARM64.

## What each program was told

| Asked | x86 program | x64 program | ARM64 program |
| --- | --- | --- | --- |
| `GetSystemInfo` architecture | 0 (x86) | 9 (x64) | 12 (ARM64) |
| `GetNativeSystemInfo` architecture | **9 (x64)** | 9 (x64) | 12 (ARM64) |
| processor type, level, revision | 586, 15, 0x040A | 8664, 21, 0x0001 | 0, 3460, 0x0001 |
| `IsWow64Process` | TRUE | FALSE | FALSE |
| `IsWow64Process2` (process, native) | 0x014C, **0xAA64** | 0, **0xAA64** | 0, 0xAA64 |
| `PROCESSOR_ARCHITECTURE` | x86 | AMD64 | ARM64 |
| `PROCESSOR_ARCHITEW6432` | **ARM64** | (unset) | (unset) |
| `RtlGetNativeSystemInformation(SystemProcessorInformation)` | **12**, level 3460 | | 12 |
| CPUID vendor, signature | `Virtual CPU `, 0xF4A | `AuthenticAMD`, 0x600F01 | |

`GetNativeSystemInfo` in an x86 process on ARM64 describes the emulated
world: the x86 code runs on an x64 machine as far as it is concerned,
with the emulated processor's family 15, model 4, stepping 10 as level
and revision. Even the CPUID vendor string is not Intel's or AMD's, but
`Virtual CPU `, with a brand string `Virtual CPU @ 3.19GHz` right-aligned
in its 47 characters.

```mermaid
sequenceDiagram
    participant I as x86 installer
    participant W as WOW64 + x86 emulation
    participant K as ARM64 Windows
    I->>W: GetNativeSystemInfo()
    W-->>I: wProcessorArchitecture = 9 (AMD64)
    Note over I: "x64 machine": unpacks the x64 build,<br/>which then runs emulated too
    I->>W: IsWow64Process2(process)
    W->>K: the real machine
    K-->>I: process 0x014C, native 0xAA64 (ARM64)
    Note over I: unpacks the ARM64 build
```

So an installer that trusts `GetNativeSystemInfo` installs its x64 build
on an ARM64 machine. That still works (Windows 11 emulates x64 too), it
is just slower than the native build the installer carried along. The
answers that see through the emulation are `IsWow64Process2`'s native
machine, `PROCESSOR_ARCHITEW6432` in the
environment, and `RtlGetNativeSystemInformation`.
`NtQuerySystemInformation(SystemProcessorInformation)` from the x86
program answers like `GetSystemInfo`: x86, level 15, and no feature bits.

## The rest of the emulated world

A few more answers that surprised us:

- `IsProcessorFeaturePresent` in the x86 program lists SSE3, SSSE3 and
  SSE4.1/4.2 (as its CPUID does) but not `PF_FASTFAIL_AVAILABLE`, which
  every x64 Windows reports. `KUSER_SHARED_DATA.ProcessorFeatures`,
  read directly from the same x86 program, holds the ARM64 machine's
  features instead, so the two disagree.
- `GetMachineTypeAttributes` says x86 runs in user mode inside WOW64 (5),
  x64 in user mode only (1, emulated, no WOW64), ARM64 in user and
  kernel mode (3). `IsWow64GuestMachineSupported` is true only for x86:
  x64 emulation is not WOW64.
- `C:\Windows\SysWOW64\cmd.exe` is an x86 program. An x86 program that
  runs `cmd.exe /c echo %PROCESSOR_ARCHITECTURE% %PROCESSOR_ARCHITEW6432%`
  gets SysWOW64's, emulated, printing `x86 ARM64`.
- An x64 program's environment is passed on unchanged: its child,
  System32's ARM64 `cmd.exe`, printed `AMD64`.
- Every process has `ProgramFiles(Arm)`, `C:\Program Files (Arm)`.

## What it teaches

To find the machine from a 32-bit program, ask `IsWow64Process2` for
the native machine and fall back to `GetNativeSystemInfo` only where
`IsWow64Process2` does not exist (Windows versions older than Windows
on ARM64 itself, so the machine cannot be one there). Treat "x64" from `GetNativeSystemInfo`
as "x64 or something that emulates it". And when you reimplement an
emulation layer, measure it rather than reason it out: on its ARM64
kernel OTW told x86 programs an x64 native machine from
`IsWow64Process2` and `PROCESSOR_ARCHITEW6432` (where Windows says
ARM64) and a Pentium-class processor (where Windows says family 15).
It now answers as the table says, with the interpreter's CPUID saying
`Virtual CPU ` and family 15 too.
