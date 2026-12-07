---
title: "Two DLLs at one base, and the two answers that made Firefox's installer pick 32-bit"
date: 2026-12-07
issue: [146, 153]
tags: [pe-loader, firefox, installer, kernel32, debugging]
description: "On bare metal the Firefox that Mozilla's stub installer put on disk would not load: \"guest image bases overlap for mozglue.dll and msvcp140.dll\". It was not a bare-metal bug. The stub had installed 32-bit Firefox, because OTW's shared user page did not say x64 and GlobalMemoryStatusEx said exactly 2 GiB; and OTW's loader had never rebased a 32-bit DLL whose base was taken."
---

Firefox's stub installer runs to the end on OTW's bare-metal kernel: it
downloads the full installer over TLS, checks its Authenticode signature,
and the full installer unpacks Firefox into
`C:\Users\tester\AppData\Local\Mozilla Firefox`. Then nothing it installed
would start:

```
process 0x1064 failed: cannot load ...\default-browser-agent.exe: module loader failed:
    guest image bases overlap for msvcp140.dll and vcruntime140.dll
process 0x1068 failed: cannot load ...\firefox.exe: module loader failed:
    guest image bases overlap for mozglue.dll and msvcp140.dll
```

The same test in the headless runner (OTW's Win32 layer on Unicorn, the
stub fed the full installer by a local proxy) installed a Firefox that
loaded fine. So the issue was filed as "specific to the bare-metal load
path".

## Same code, different files

Both paths call the same function to start a program
(`Vm::from_drive` → `Image::load` → `loader::load`), with the same PE
parser. There was no bare-metal branch to find. What differed could only
be the files.

The headless test answers whatever the stub asks for with the
96,488,024-byte `Firefox Setup.exe` on disk, the 64-bit build. But the
earlier write-up of the TLS work had the stub's actual request on record:

```
GET /?os=win&lang=en-US&product=firefox-latest
```

`os=win` is the 32-bit build (`os=win64` would be the other). In the VM, with
real internet, the stub got exactly what it asked for: about 85 MB, the
32-bit installer. Fetching that installer and reading the headers settled
it:

| file                        | machine | image base   | size of image | relocations |
|-----------------------------|---------|--------------|---------------|-------------|
| firefox.exe                 | i386    | `0x00400000` | `0xFA000`     | yes |
| mozglue.dll                 | i386    | `0x10000000` | `0xAB000`     | yes |
| msvcp140.dll                | i386    | `0x10000000` | `0x96000`     | yes |
| vcruntime140.dll            | i386    | `0x10000000` | `0x1D000`     | yes |
| default-browser-agent.exe   | i386    | `0x00400000` | `0xB000`      | yes |
| xul.dll                     | i386    | `0x10000000` | `0x9B6F000`   | yes |

`0x10000000` is the MSVC linker's default base for a 32-bit DLL. Every
one of Firefox's DLLs keeps it, and relies on the loader to move all but
one.

Running that 32-bit `firefox.exe` in the headless runner reproduced the
"bare-metal" error exactly, word for word:

```
companion DLL: mozglue.dll
companion DLL: msvcp140.dll
companion DLL: vcruntime140.dll
failed to build VM: module loader failed: guest image bases overlap for mozglue.dll and msvcp140.dll
```

## Three bugs

**The loader never moved a 32-bit DLL at start.** When a process starts,
OTW's loader maps the program and the DLLs it imports into one image
before any code runs. 64-bit DLLs linked above 4 GiB already got special
treatment: they cannot live where they were linked (OTW keeps a process's
system view in 32-bit addresses), so they were all given `0x10000000` when
parsed and then laid out one after another and relocated. 32-bit DLLs were
mapped where they asked to be, and two that asked for the same place were
an error. Windows instead rebases the second one, as long as it has a
relocation table. `LoadLibrary` at run time already did (it asks the
process's address space for a free range); only start-up did not, and
the programs tried so far happened not to have two DLLs at one base.

Why did the stub ask for 32-bit on a 64-bit OS with a 3 GiB VM? Mozilla's
`stub.nsh` decides in `GetArchToInstall`:

```nsis
${IfNot} ${IsNativeAMD64}
  Return                                  ; x86
${EndIf}
System::Call "Kernel32::GlobalMemoryStatusEx(p r1)"
System::Call "*$1(i, i, l.r2, l, l, l, l, l, l)"   ; ullTotalPhys
${If} $2 L<= ${RAM_NEEDED_FOR_64BIT}               ; 0x80000000
  Return                                  ; x86
${EndIf}
StrCpy $ArchToInstall ${ARCH_AMD64}
```

Both tests failed on OTW.

**The shared user page did not name the machine.** `IsNativeAMD64` comes
from NSIS's `x64.nsh`. A 32-bit installer first asks
`IsWow64Process2(GetCurrentProcess(), &process, &native)`; OTW does not
offer that function to 32-bit programs, so `GetProcAddress` fails and NSIS
falls back to reading KUSER_SHARED_DATA directly:

```nsis
System::Call '*0x7FFE002E(&i2.s)'   ; ImageNumberHigh
```

On Windows x64 the page at `0x7FFE0000` has `ImageNumberLow` and
`ImageNumberHigh` (offsets `0x2C`, `0x2E`) set to `0x8664`. OTW maps that
page into every process (installers read the Windows version from it) but
filled only the version fields, so NSIS read `0` and the machine was not
AMD64. A filtered API trace of the stub in the headless runner shows the
gap: `IsWow64Process` is called 17 times, `GlobalMemoryStatusEx` three
times, `IsWow64Process2` and `GetNativeSystemInfo` never.

**OTW told every program the machine had exactly 2 GiB.** Even with the
machine named, 64-bit Firefox goes only to machines with *strictly more*
than 2 GiB. OTW's `GlobalMemoryStatusEx` filled in a constant
`ullTotalPhys` of `2 << 30`, exactly `0x80000000`, so `L<=` held.

```mermaid
sequenceDiagram
    participant S as Stub installer (32-bit)
    participant K as OTW kernel32
    participant M as download.mozilla.org
    participant L as OTW loader
    S->>K: GetProcAddress(IsWow64Process2)
    K-->>S: NULL (not for 32-bit programs)
    S->>K: read word at 0x7FFE002E
    K-->>S: 0 (ImageNumberHigh never set)
    Note over S: IsNativeAMD64 false → x86
    S->>K: (with it fixed) GlobalMemoryStatusEx
    K-->>S: ullTotalPhys = 0x80000000 (constant)
    Note over S: 0x80000000 L<= RAM_NEEDED_FOR_64BIT → x86
    S->>M: GET /?os=win&...
    M-->>S: 32-bit full installer (85 MB)
    S->>S: install to AppData\Local\Mozilla Firefox
    S->>L: start firefox.exe -first-startup
    L->>L: mozglue.dll at 0x10000000
    L--xS: msvcp140.dll also wants 0x10000000: "bases overlap"
```

## The fixes

KUSER_SHARED_DATA now carries the machine in `ImageNumberLow` and
`ImageNumberHigh`: `0x8664`, or `0xAA64` in ARM64 processes and under the
ARM64 kernel.

`GlobalMemoryStatusEx` now reports the machine's real memory: the bare-metal
kernel knows how much it has (the headless runner reads
`/proc/meminfo`), with the old 2 GiB answer only when it cannot tell. With
both fixes the traced stub asks for
`https://download.mozilla.org/?os=win64&lang=en-US&product=firefox-latest`.

The start-up loader now chooses all bases in one place, `loader::place`,
a pure function over (base, size, movable) triples that is easy to test
without any PE file:

1. The program and every image without relocations keep their bases. Two
   of those that overlap still fail the start, as on Windows.
2. Each DLL that can move, in import order, takes its own base if it is
   free; otherwise the first 64 KiB-aligned place above the image in its
   way, repeated until it fits below the DllMain sentinel page.
3. Mapping a moved 32-bit DLL applies its `HIGHLOW` fixups for the move
   and writes the new base into its optional header, as Windows' loader
   leaves it (code that reads its own `ImageBase` sees where it is).

For 32-bit Firefox that gives:

```mermaid
flowchart LR
    subgraph before["Before: all asked for 0x10000000"]
      A1["mozglue.dll<br/>0x10000000–0x100AB000"]
      B1["msvcp140.dll<br/>0x10000000–0x10096000"]
      C1["vcruntime140.dll<br/>0x10000000–0x1001D000"]
    end
    subgraph after["After: place()"]
      A2["mozglue.dll<br/>0x10000000"]
      B2["msvcp140.dll<br/>0x100B0000 (relocated +0xB0000)"]
      C2["vcruntime140.dll<br/>0x10150000 (relocated +0x150000)"]
    end
    before --> after
```

Unit tests pin the layout: three DLLs at `0x10000000` after a program at
`0x400000` land at `0x10000000`, `0x100B0000`, `0x10150000`; images that
cannot move keep their bases and a movable one goes around them, wherever
it is listed; two fixed images that overlap fail; a DLL with no room left
below the limit fails. One test loads two 32-bit DLLs with the same base
through `loader::load` and checks the second one's fixups and header
moved by `0x10000`; another does the same for two 64-bit DLLs linked at
`0x1_8000_0000`.

## What the VM showed

With the fix, the same 32-bit Firefox copied onto a test image loads on
bare metal:

```
running C:\Mozilla Firefox\firefox.exe (32-bit, 4 modules, 18837 imports) after 77 ms of loading
firefox.exe failed: api-ms-win-crt-runtime-l1-1-0.dll!_initialize_onexit_table failed
```

It loads, and then stops at its first C runtime call: OTW has never run a
32-bit program built on the universal C runtime (`api-ms-win-crt-*`); its
UCRT is wired up for 64-bit programs only. That is #153.

With the two fixes to what the stub is told, the stub installer started
from the Run dialog in a fresh VM (real internet, UAC prompt answered)
brings the 64-bit build, and everything it installs starts:

```
running ...\Mozilla Firefox\default-browser-agent.exe (64-bit, 4 modules, 18492 imports)
...\default-browser-agent.exe ran 1597 ms, 304 system calls, 1 threads
running ...\Mozilla Firefox\firefox.exe (64-bit, 5 modules, 18860 imports)      --backgroundtask install
...\firefox.exe ran 1391 ms, 7219 system calls, 22 threads
process 0x1144 starts alongside 0x101c: "...\Mozilla Firefox\firefox.exe" -first-startup
process 0x11bc starts alongside 0x1144: "...\firefox.exe" -contentproc ...
FirefoxInstaller.exe exited with 0
```

Two and a half minutes after the download began, the screen shows Firefox's
"Welcome to Firefox" window with its onboarding page behind it, a
taskbar button for it, in the user's own profile.

## What it teaches

* "It only fails on bare metal" is a hypothesis about the code path. Check
  the inputs first: here the two runs never loaded the same files.
* A test double that answers every request with the same file hides what
  the program asked for. The proxy in the headless test served the 64-bit
  installer to a request for the 32-bit one.
* A fallback path is still a path. NSIS reads a raw address when an API
  is missing; a system that maps the page has to fill the fields people
  read, not only the ones it thought of.
* A constant in an API answer is a decision someone else's program will
  make for you. `2 << 30` looked like a harmless round number; Mozilla's
  threshold is that exact number, compared with `<=`.
* Default DLL bases collide by design. A loader that maps 32-bit DLLs where
  they were linked works until the first program with two DLLs built with
  the linker's defaults.
