---
title: "Windows 8 for programs that never said 10: GetVersionEx, VerifyVersionInfo and the manifest's supportedOS"
date: 2026-12-05
issue: [131, 43]
tags: [kernel32, ntdll, installer, testing]
description: "Since Windows 8.1, GetVersionEx and VerifyVersionInfo tell a program 6.2 unless its manifest declares Windows 10 (or 8.1); only RtlGetVersion tells the truth. OTW now reads the manifest's supportedOS entries and answers the same way, and the installers it runs show which side of that line each one is on."
---

OTW told every 64-bit program, and every 32-bit program that needs NT,
that it runs on Windows 10 (10.0.19045), whichever function asked:
`GetVersion`, `GetVersionEx`, `VerifyVersionInfo` or `ntdll!RtlGetVersion`.
Windows does not. Since Windows 8.1 the first three are a compatibility
shim: they tell a program the newest Windows its manifest says it supports,
and a program that says nothing is told Windows 8.

That came up in #43, where IrfanView 64's installer turned out to ask
`RtlGetVersion` first precisely because it has no compatibility manifest
(see [the post on that](2026-12-04-a-version-check-that-meant-windows-8.md)).
OTW answered its fallback, `VerifyVersionInfo`, with the truth, where
Windows would have said 6.2.

## What Windows does

The manifest's compatibility section lists GUIDs, one per Windows version
the program was tested on:

| `<supportedOS Id=...>` | Windows |
|---|---|
| `{e2011457-1546-43c5-a5fe-008deee3d3f0}` | Vista |
| `{35138b9a-5d96-4fbd-8e2d-a2440225f93a}` | 7 |
| `{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}` | 8 |
| `{1f676c76-80e1-4239-95bb-83d0f6d0da78}` | 8.1 |
| `{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}` | 10 and 11 |

On Windows 8.1 and later, `GetVersion(Ex)` and `VerifyVersionInfo` answer
as follows; `RtlGetVersion` and `KUSER_SHARED_DATA` always give the real
version:

```mermaid
flowchart TD
    Q["GetVersionEx / VerifyVersionInfo"] --> M{"newest supportedOS<br/>in the exe's manifest"}
    M -- "Windows 10 GUID" --> T["10.0.19045<br/>(the real version)"]
    M -- "8.1 GUID" --> E1["6.3.9600"]
    M -- "8, 7, Vista, or none" --> E["6.2.9200<br/>(Windows 8)"]
    R["RtlGetVersion"] --> T
```

It is the process's executable that counts, not the DLL asking: a DLL
loaded into a manifest-less program gets 6.2 too.

## Which programs are on which side

`grep -ao 'supportedOS[^>]*'` over the installers OTW's real-program tests
run:

| Program | Newest supportedOS | GetVersionEx tells it |
|---|---|---|
| Firefox's installer, stub installer, firefox.exe | 10 | 10.0 |
| Notepad++ 8.9.9.1 installer | 10 | 10.0 |
| NotepadNext 0.14 installer | 10 | 10.0 |
| VLC 3.0.24 installer | 10 | 10.0 |
| VC++ redistributable (WiX Burn) | 10 | 10.0 |
| IrfanView 4.76 installer, 32- and 64-bit | none | 6.2 |
| IE5 setup | (Windows 95 program) | 4.0.950 |

IrfanView's installers are the only ones the change touches, and they are
also the ones that explain why the shim matters: their version helper asks
`RtlGetVersion` first and falls back to `VerifyVersionInfo(>= 6.2)`
(the disassembly is in the #43 post). With `RtlGetVersion` telling 10.0 the
fallback is not reached, the helper answers 10, and the Start menu folder
gets its ninth entry, `Uninstall IrfanView.lnk`, as on a real Windows 10.

## The change

- `kernel::resources::supported_os(manifest)` reads the `<supportedOS>`
  elements of the program's `RT_MANIFEST` #1, the same way the execution
  level is read for UAC: comments left out, any namespace prefix
  (Firefox writes `ms_compatibility:supportedOS`), GUIDs in any case, with
  or without braces, unknown GUIDs ignored.
- At load, the newest one goes into the process's state.
- `unicode::compat_version` lowers the version for `GetVersion`,
  `GetVersionEx(A/W)` and `VerifyVersionInfo(A/W)`: 6.3.9600 with 8.1 the
  newest, 6.2.9200 with anything older or nothing, the real version with
  Windows 10. A program told Windows 95 is still told 4.0.950.
- `RtlGetVersion` keeps `os_version`, the real 10.0.19045.

Unit tests pin the parsing (Firefox's prefixed manifest, an 8.1-only one
written with upper-case GUIDs and no braces, one where the only Windows 10
entry is commented out) and the answers: for 32- and 64-bit programs, each
manifest's `GetVersionExW`, `GetVersionExA` and `VerifyVersionInfoW`
against `RtlGetVersion`, which stays 10.0.19045 throughout.

## What it teaches

- **There is no single "Windows version" a program is told.** It depends on
  the function and on the program's own manifest; emulating Windows means
  emulating that dependency, including the lie.
- **The lie is what makes `RtlGetVersion` meaningful.** Installers ask it
  because `GetVersionEx` is shimmed. An emulator that answers both the same
  hides which path a program took, and a test can end up pinning the
  fallback's answer instead of the real one.
- **Look at the program's manifest before trusting a version check.** Five
  minutes with `grep` over the installers said which tests the change
  could touch.
