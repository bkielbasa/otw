---
title: "What Firefox's real installer needed: UPX, _EH_prolog, an unquoted space and a newline default"
date: 2026-11-30
issue: [9]
tags: [installer, nsis, firefox, msvcrt, kernel32]
description: "The chain of silent failures behind Firefox's real NSIS installer on OTW: a UPX stub, _EH_prolog, an unquoted space, IsOS and a newline INI default."
---

Firefox had run on OTW for a while from a copied installation folder. The
goal of this issue was to install it the way a user on Windows does: run
`Firefox Setup.exe` (the full NSIS-based installer, not the stub), click
through the wizard or pass `/S`, get shortcuts and registry entries, and
later uninstall it from Settings.

Installers are a good test of a Win32 reimplementation because they touch a
long tail of APIs nothing else does, and they tend to fail silently. Here is
the chain of failures, in roughly the order they were hit, each from the
commit that fixed it.

## 1. The self-extractor quit at once with exit code 0

`Firefox Setup.exe` is a 7-Zip self-extractor **packed with UPX**. A UPX
stub does not use the import table the normal way: it calls
`LoadLibrary("MSVCRT.dll")` and resolves every import with `GetProcAddress`.

Three things failed (commit b6c3afe):

```mermaid
sequenceDiagram
    participant S as UPX stub
    participant O as OTW
    S->>O: LoadLibrary("MSVCRT.dll")
    O--xS: NULL (no module handle for MSVCRT)
    S->>O: GetProcAddress(msvcrt, "_acmdln")
    O--xS: NULL (a variable, not a function)
    S->>O: GetProcAddress(msvcrt, "_EH_prolog")
    O--xS: NULL
    Note over S: any NULL: exit code 0, no message
```

- `LoadLibrary("MSVCRT.dll")` failed, because OTW's MSVCRT had no synthetic
  module handle of its own like the other built-in DLLs.
- `GetProcAddress(msvcrt, "_acmdln")` returned nothing. `_acmdln` is not a
  function but a **variable**, a `char *` to the command line. OTW now gives
  the address of a variable made for the process, once per name.
- `GetProcAddress(msvcrt, "_EH_prolog")` returned nothing.

`_EH_prolog` is worth a look. It is the frame set-up helper Visual C++ 6
emitted for functions with C++ exception handling: the caller does
`mov eax, handler; call _EH_prolog`, and the helper builds an SEH
registration record below the caller's frame and sets up `EBP` for it. It
does not follow any normal calling convention, so it cannot be an ordinary
Rust-implemented API; OTW writes it as machine code into the process:

```rust
"_EH_prolog" => &[
    0x6A, 0xFF,                   // push -1
    0x50,                         // push eax
    0x64, 0xA1, 0, 0, 0, 0,       // mov eax, fs:[0]
    0x50,                         // push eax
    0x64, 0x89, 0x25, 0, 0, 0, 0, // mov fs:[0], esp
    0x8B, 0x44, 0x24, 0x0C,       // mov eax, [esp+0Ch] (the return address)
    0x89, 0x6C, 0x24, 0x0C,       // mov [esp+0Ch], ebp
    0x8D, 0x6C, 0x24, 0x0C,       // lea ebp, [esp+0Ch]
    0x50,                         // push eax
    0xC3,                         // ret
],
```

That is an exception registration `{ next, handler, state = -1 }` linked in
at `FS:[0]`, with `EBP` set up as the caller's `push ebp; mov ebp, esp`
would have, and a return to the caller. When the helper returns, the
caller's frame looks like this:

```
            higher addresses
 EBP    ->  saved EBP           (where the return address was)
 EBP-4      state = -1
 EBP-8      handler             (from EAX)
 EBP-0Ch    next = old FS:[0]   <- FS:[0] and ESP point here
            lower addresses
```

When any of these failed, the stub simply exited with code 0. No error, no
message box.

## 2. "Setup.exe" became an argument

Started from OTW's desktop, the self-extractor took `Setup.exe` as an
argument and passed it on to Firefox's setup. The desktop launched
`Firefox Setup.exe` with the command line `Firefox Setup.exe`, unquoted.
Windows programs parse their own command lines, and the first token ends at
the first space. Explorer quotes a program path with a space; OTW's desktop
now does too (commit d1fd540).

## 3. "This version of Firefox requires a processor with SSE2 support"

`IsProcessorFeaturePresent` reported no feature at all. It now reports
CMPXCHG8B, MMX, SSE, RDTSC and SSE2, which every x86-64 CPU has. Features
like fast-fail and XSAVE are still reported absent, so runtimes stay on
their plain paths (commit 569a500).

## 4. Every registry write silently failed

NSIS looks up `IsOS` in shlwapi **by ordinal** (437) and sets its
"64-bit system" flag from `IsOS(OS_WOW6432)`. Without it, after
`SetRegView 64`, every `WriteRegStr` of Firefox's installer failed before
reaching the registry: no App Paths, no Uninstall key, no Mozilla keys.
OTW now answers `IsOS` for Windows 10 Pro x64; a program told it runs on
Windows 95 still gets Windows 95's answers (commit 247ece8).

## 5. An infinite loop over a newline

NSIS's `ReadINIStr` passes `"\n"` as the default to
`GetPrivateProfileString` and treats getting `"\n"` back as "key missing".
OTW converted the default to ANSI and stripped **all** white space, so it
returned `""`. Firefox's installer, looking for a free `ShortcutN` key in
its shortcut log, never found a missing one and looped forever.

```mermaid
flowchart TD
    A["N = next number"] --> B["ReadINIStr ShortcutN<br/>default: newline"]
    B --> C["GetPrivateProfileString:<br/>key missing, returns the default"]
    C -- "OTW before: white space stripped" --> D["empty string"]
    C -- "Windows, OTW after 8a3ed19" --> E["newline"]
    D --> F{"newline came back?"}
    E --> F
    F -- "no: the key exists" --> A
    F -- "yes: the key is free" --> G["write the shortcut entry"]
```

Windows only
strips trailing spaces; OTW now does the same, and the W version copies the
default's UTF-16 unconverted (commit 8a3ed19).

## 6. The uninstaller stopped responding on its first page

NSIS's Banner plug-in shows its window from a thread of its own and waits
there with `WaitMessage`, while the installer's thread sleeps until the
banner is up. In OTW, that banner thread ran nested on the installer's
thread, and its `WaitMessage` held the CPU, so the installer's thread never
came back. Firefox's uninstaller hung leaving its first page ("Checking
existing installation"), on bare metal and headless. `WaitMessage` now
comes off the CPU while waiting for messages, as `GetMessage` does (commit
70a9ad5).

```mermaid
sequenceDiagram
    participant I as Installer thread
    participant B as Banner thread (run nested on it)
    I->>B: start the banner thread
    I->>I: sleep until the banner is up
    Note over I,B: the banner thread runs nested on the installer's thread
    B->>B: show the banner window
    B->>B: WaitMessage
    alt before 70a9ad5
        Note over B: WaitMessage holds the CPU
        Note over I: never comes back: "not responding"
    else after
        B-->>I: WaitMessage comes off the CPU
        I->>I: carries on to the next page
    end
```

## 7. The long tail

Commit a43a752 lists the rest: security APIs for NSIS's AccessControl
plug-in (`GetNamedSecurityInfo`, `BuildExplicitAccessWithName`,
`SetNamedSecurityInfo` and friends, accepted since OTW keeps no ACLs on
files), `SHStrDupW`, WinINet session functions for the install ping (there
is no WinINet client, so `InternetOpen` gives no session and the installer
carries on), and for `firefox.exe --backgroundtask`: `WaitNamedPipeA`,
`RegSetKeyValue`, `RegDeleteTree` and `GetCurrentApplicationUserModelId`.

## Testing it

`tests/firefox_setup.rs` (`firefox_installs_silently_and_uninstalls`, in
`make test-real`, skipped without the installer, since
OTW does not ship third-party binaries) runs the self-extractor, installs
into `C:\Firefox` without the maintenance service, checks files, shortcuts,
App Paths, Mozilla keys, the Uninstall key and the `.html` association, then
runs `uninstall\helper.exe /S`.

The uninstall half needed its own patience (commit 25497fe). NSIS's
uninstaller continues from its copy in `TEMP` after `helper.exe` ends,
runs `firefox.exe` twice before deleting anything, and removes the
Uninstall key some time after deleting `firefox.exe` (in the trace,
`RegDeleteKeyW` about 500 lines after the `DeleteFile`). On the emulated CPU
of a loaded machine this took more than the 5 minutes the test waited, so
it now waits up to 15 minutes for both. The whole test passed in 338 s
alongside the other 8 real-program tests.

## What it teaches

- **Installers fail quietly.** A UPX stub exits 0 when an import is
  missing; NSIS silently skips registry writes when an OS check fails; an
  INI default compared by value turns into an infinite loop. Tracing every
  call (`OTW_TRACE_FILES` also traces INI reads now) beats waiting for an
  error message.
- **`GetProcAddress` returns data too.** CRT variables like `_acmdln` are
  exported, and packers resolve them dynamically.
- **Compiler helpers are ABI.** `_EH_prolog` is MSVCRT's, it has its own
  register convention, and old code calls it.
- **Command lines are strings, not arrays.** Quoting a path with a space is
  the launcher's job on Windows.
