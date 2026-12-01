---
title: "Delete on reboot: how NSIS uninstallers clean up after themselves, and the two places Windows keeps that list"
date: 2026-12-01
issue: [80]
tags: [installer, nsis, kernel32, registry, boot, firefox]
description: "How MoveFileEx with MOVEFILE_DELAY_UNTIL_REBOOT works on Windows NT and 9x, and what NSIS uninstallers do when it fails."
---

# Delete on reboot

An uninstaller has an awkward problem: some files cannot be deleted while it
runs. The most obvious one is the uninstaller itself. Windows solves this with
one flag, `MOVEFILE_DELAY_UNTIL_REBOOT`, and a list that the system works
through at its next start. OTW didn't have that list, and Firefox's
uninstaller showed us what installers do when it's missing.

## The symptom

When we ran Firefox's NSIS uninstaller under OTW, it worked through its file
list. An interactive run then ended on the page *"Reboot now / I want to
manually reboot later"*, and `firefox.exe.moz-delete` was left in the install
folder. After a "reboot", nothing changed. The files were still there, and so
was a new `C:\WINDOWS\WININIT.INI`.

## Tracking it down

API tracing (`OTW_TRACE_API=MoveFileExW`) showed the uninstaller calling

    MoveFileExW("C:\...\firefox.exe.moz-delete", NULL,
                MOVEFILE_DELAY_UNTIL_REBOOT | MOVEFILE_REPLACE_EXISTING)

once for each file and folder it couldn't remove yet. These calls come from
`Delete /REBOOTOK` and `RMDir /r /REBOOTOK`. Every call returned 0. OTW's
`MoveFileEx` had been written to behave like Windows 95's, where a delayed
move isn't implemented and fails with `ERROR_CALL_NOT_IMPLEMENTED`.

NSIS has a fallback for that case. Its `MoveFileOnReboot` helper writes the
operation into the `[rename]` section of `WININIT.INI`, using Windows 9x's
format (`NUL=C:\path` to delete a file, `DEST=SOURCE` to move one). On
Windows 9x, `WININIT.EXE` worked through that file in real mode during
startup and then renamed it to `WININIT.BAK`. OTW had no such step at
startup, so the operations were never carried out.

```mermaid
sequenceDiagram
    participant U as NSIS uninstaller
    participant O as OTW (before)
    participant W as C:\WINDOWS\WININIT.INI
    participant K as next boot
    U->>O: MoveFileExW(path, NULL, MOVEFILE_DELAY_UNTIL_REBOOT)
    O-->>U: 0, ERROR_CALL_NOT_IMPLEMENTED (as Windows 95)
    U->>W: MoveFileOnReboot fallback: [rename] NUL=C:\path
    Note over U: "Reboot now / I want to manually reboot later"
    K->>K: no WININIT.EXE step at startup
    Note over W,K: files and WININIT.INI left behind
```

## How Windows NT does it

On NT-family Windows, `MoveFileEx` with `MOVEFILE_DELAY_UNTIL_REBOOT` touches
no file at all. It appends to a registry value:

    HKLM\SYSTEM\CurrentControlSet\Control\Session Manager
        PendingFileRenameOperations  (REG_MULTI_SZ)

The value holds a flat list of string pairs, each a source and a target,
ending with an empty string:

    \??\C:\Temp\~nsuA.tmp\Un_A.exe  ""                 <- delete
    \??\C:\Temp\~nsuA.tmp           ""                 <- delete (folder, if empty)
    \??\C:\App\new.dll              "!\??\C:\App\old.dll"  <- move, replacing

Three details matter:

- Paths use the NT object namespace (`\??\`), not Win32 paths.
- An empty target means "delete".
- A `!` in front of the target means the move may replace an existing file
  (`MOVEFILE_REPLACE_EXISTING`).

The Session Manager (`smss.exe`) works through the list very early in boot,
before any service or user program can open the files, and then deletes the
value. A folder can be deleted this way only if it's empty by then. That's
why NSIS records the files inside a folder before the folder itself.

Writing to that key needs administrator rights. A standard user, or an
administrator who isn't elevated, gets `ERROR_ACCESS_DENIED`. Windows doesn't
redirect this write to the virtual store.

## The fix in OTW

- `MoveFileEx` with the flag now checks that the caller's token may write to
  `HKLM\...\Session Manager`. If it may, OTW appends the pair in Windows' own
  format and returns TRUE. If it may not, the call fails with
  `ERROR_ACCESS_DENIED`. Combining the flag with `MOVEFILE_COPY_ALLOWED`
  fails with `ERROR_INVALID_PARAMETER`, as it does on Windows.
- OTW's bare-metal kernel works through the list at boot, right after it
  mounts drive C: and before the desktop starts, then deletes the value. It
  does the same for a `WININIT.INI` `[rename]` section, so old 9x-style
  installers also get their cleanup, and renames that file to `WININIT.BAK`.

```mermaid
sequenceDiagram
    participant U as NSIS uninstaller
    participant O as OTW's MoveFileEx
    participant R as HKLM Session Manager
    participant K as OTW kernel, next boot
    U->>O: MoveFileExW(path, NULL, MOVEFILE_DELAY_UNTIL_REBOOT)
    alt token may write to Session Manager
        O->>R: append pair to PendingFileRenameOperations
        O-->>U: TRUE
    else it may not
        O-->>U: FALSE, ERROR_ACCESS_DENIED
    end
    Note over K: boot: drive C: mounted
    K->>R: carry out each pair: delete or move
    K->>R: delete the value
    K->>K: WININIT.INI [rename], then rename it to WININIT.BAK
    Note over K: then the desktop starts
```

## Evidence

With the change, Firefox's silent uninstall in the headless runner leaves
exactly the entries the real Windows would:

    pending: ["C:\TEMP\~nsuA.tmp\Un_A.exe", "C:\TEMP\~nsuA.tmp"]
    wininit: false

This is the NSIS uninstaller's temporary copy of itself and its folder. NSIS
copies the uninstaller to `%TEMP%` so that the copy can delete the original,
and then the copy asks to be deleted at the next start. Carrying out the list
reported `done: 2, failed: []`.

On bare metal (QEMU/OVMF), we prepared a drive C: with four pending
operations in the registry and one `WININIT.INI` entry. The first boot
logged:

    OTW kernel: disks found (175 ms)
    OTW kernel: 5 file(s) moved or deleted as asked at the last run
    OTW kernel: desktop on the screen (639 ms since start)

The second boot logged no pending moves. Reading the disk image back showed
the following:

- `old.dll` now held the new file's contents.
- The emptied `uninstall` folder was gone.
- `WININIT.BAK` existed in place of `WININIT.INI`.
- The value was gone from the saved registry.

## What it teaches

- A failure path that looks harmless can still change what a program does
  next. Returning `ERROR_CALL_NOT_IMPLEMENTED` didn't crash anything. It
  silently switched NSIS onto a different, 9x-era code path that OTW didn't
  support either.
- "Delete on reboot" is a protocol between the API and the boot process, so
  both halves are needed. Recording the operation without carrying it out at
  boot leaves the same files behind.
- The NT format is simple and fully documented by how it behaves (`\??\`
  prefixes, an empty target for a delete, `!` for replace). Matching it
  exactly means tools that read the value directly see what they expect, for
  example installers that check whether a reboot is pending.
