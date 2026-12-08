---
title: "Not found before access denied: the order of two checks, and Firefox's updater saying \"Update already in progress\""
date: 2026-12-08
issue: [162, 157]
tags: [firefox, filesystem, kernel32, msvcrt, testing]
description: "Run by a standard user, Firefox's updater stopped at once with \"Update already in progress\". It had only deleted a lock file that was not there. Windows says \"not found\" before it asks whether you may, and OTW asked first. After that, applying an update asked for elevation and stopped on a folder Windows always has."
---

[The updater fix in #157](2026-12-07-a-heap-that-could-not-grow.md) was
tested the way an administrator's updater runs: with full rights. The next
check was Firefox's updater run by an administrator whom the shell started
unelevated, the usual case on Windows. It stopped in the first millisecond.
`update.log`:

```
Update already in progress! Exiting
failed: 44
```

No update was in progress. No other updater ran, and the folder held no lock
file.

## What the updater does first

Before it touches the installation, `updater.exe` takes a lock: a file next
to the folder it is going to change. When staging, that is
`C:\Program Files\Mozilla Firefox\updated.update_in_progress.lock`. A crashed
updater may have left one behind, so it first removes any stale lock with the
C runtime's `_wremove`, and treats the result like this (paraphrased from
`updater.cpp`):

```c
if (_wremove(lockPath) && errno != ENOENT) {
    LOG(("Update already in progress! Exiting"));
    return 44;           // someone holds the lock
}
handle = CreateFileW(lockPath, GENERIC_READ | GENERIC_WRITE, 0, NULL,
                     OPEN_ALWAYS, FILE_FLAG_DELETE_ON_CLOSE, NULL);
if (handle == INVALID_HANDLE_VALUE) {
    LOG(("Can't open lock file - seems like we need elevation"));
    ...
}
```

`ENOENT` means there was no lock, which is fine. Any other error means a
lock is held. Under OTW, `_wremove` of the missing lock failed with
`EACCES`. A standard user may not delete anything in
Program Files, so OTW checked the right, refused, and never looked at
whether the file was there. The updater read `EACCES` as "someone holds the
lock".

## The order Windows uses

On Windows, opening a path happens in two steps:

1. The object manager and the file system look the name up.
2. Then the security reference monitor compares the caller's token with the
   security descriptor of the object it found.

If there is no object, there is no security descriptor to check against, so
a missing file is `ERROR_FILE_NOT_FOUND` (`ENOENT` in the C runtime) whatever
the caller's rights. A missing folder on the way is `ERROR_PATH_NOT_FOUND`.
Only a name that resolves can be denied. Creating a file is the one case
where the name is not supposed to exist yet. There the check is on the
parent folder, so a new file in Program Files is still `ERROR_ACCESS_DENIED`.
Making a folder that already exists is `ERROR_ALREADY_EXISTS`, even where
you could not have made it.

```mermaid
flowchart LR
    A["DeleteFile / _wremove / rename /<br/>CreateFile(OPEN_EXISTING)"] --> B{"name there?"}
    B -- "no, nor its folder" --> P["ERROR_PATH_NOT_FOUND (3)"]
    B -- "no" --> N["ERROR_FILE_NOT_FOUND (2)<br/>errno ENOENT"]
    B -- "yes" --> C{"caller's token<br/>may do it?"}
    C -- "no" --> D["ERROR_ACCESS_DENIED (5)<br/>errno EACCES"]
    C -- "yes" --> E["done"]
```

OTW's file layer had it the other way round. `crt::resolve` turned a guest
path into a host path and asked `access::file` whether the token may. On
`Deny` it returned 5 straight away. Every caller went through it: the C
runtime's remove, rename, open and attribute calls, and kernel32's
`DeleteFile`, `MoveFile`, `RemoveDirectory`, `SetFileAttributes` and
`CreateFile`.

## The fix

The denial now has to wait for the name lookup. When the access check says
no, `crt::lookup_error` looks at the host path first:

| operation | name missing, folder there | folder missing | name there |
|---|---|---|---|
| read, list, delete | 2 (not found) | 3 | 5 |
| open an existing file for writing | 2 | 3 | 5 |
| create a file (`OPEN_ALWAYS`, `_wopen(O_CREAT)`) | 5 | 3 | 5 |
| create a folder | 5 | 3 | 183 (already exists) |

"Open an existing file" depends on the call, not the path. So callers that
must find the file use a second entry point, `resolve_existing`:
`CreateFile` without a create disposition, `_wopen` without `O_CREAT`, and
`SetFileAttributes`. Unit tests pin each cell of the table, for a standard
user's token against a scratch drive:

- through `DeleteFileA`, `RemoveDirectoryA`, `MoveFileA`, `SetFileAttributesA`
  and `CreateFileA`;
- through `_wremove`, `_wunlink`, `_wrename` and `_wopen`;
- directly on `lookup_error`.

## Further, and then the next wall

With the fix, the unelevated updater gets past the stale lock and on to the
`CreateFileW` of the lock itself. That creates a file in Program Files, and
the creation is denied, as on Windows:

```
Can't open lock file - seems like we need elevation
Non-critical update staging error! Falling back to non-staged updates
failed: 43
```

That is what Windows does: a standard user's Firefox does not stage
updates, and applies them at the next start instead. Applying the update
then does elevate:

```mermaid
sequenceDiagram
    participant U as updater.exe (unelevated)
    participant O as OTW
    participant E as updater.exe (elevated copy)
    U->>O: _wremove(lock)
    O-->>U: ENOENT (was EACCES)
    U->>O: CreateFileW(lock, OPEN_ALWAYS)
    O-->>U: ERROR_ACCESS_DENIED
    U->>O: ShellExecuteExW("runas", updater.exe ... second)
    O-->>U: UAC prompt agreed (OTW_ELEVATE)
    O->>E: start, elevated token
    E->>O: SHGetKnownFolderPath(ProgramFilesX86, KF_FLAG_CREATE)
    O-->>E: E_FAIL (before), C:\Program Files (x86) (after)
    E->>E: patch the installation, write status to<br/>Mozilla Maintenance Service\UpdateLogs
    E-->>U: exit
    U->>O: read the secure status file
    U->>U: "succeeded", start the callback
```

On the first try the elevated copy exited within the same second with code
1. `update.log` said:

```
CompareSecureUpdateStatus failed due to GetSecureOutputFilePath failure
failed: 79
```

The API trace of the elevated process showed no file or folder calls, only
`SHGetKnownFolderPath` four times and then `ExitProcess(1)`. The folder ID
pointer, `0x004a6f00`, pointed at a constant in `updater.exe`. A search of
the binary for the known-folder GUIDs found only one:
`{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}`, `FOLDERID_ProgramFilesX86`. The
updater keeps the status and log of an elevated run in
`C:\Program Files (x86)\Mozilla Maintenance Service\UpdateLogs`. A standard
user cannot write there, so neither half can be fooled by a planted file.
OTW's known-folder table had Program Files but not Program Files (x86). It
now has the x86 and common-files folders. It also makes a machine folder
when it is asked for (`KF_FLAG_CREATE`) whoever asks, because on Windows
those folders are always there. After both fixes the run shows:

```
[uac] C:\Program Files\Mozilla Firefox\updater.exe: agreed (OTW_ELEVATE)
[uac] C:\Program Files\Mozilla Firefox\updater.exe runs elevated as admin
```

The update applies (`succeeded`), and `application.ini` says
`Version=161.0.1`.

One detail of the test itself: the updater checks whether it needs elevation
only when it was given a program to start afterwards. Without one it tries
to patch in place and fails on the first folder (`err: 13`, `failed: 7`).
Windows behaves the same way. The test therefore passes a callback, as
Firefox does, but a harmless one: `pingsender.exe`, which ends at once.

## What it teaches

- **Error codes carry meaning, so their order is part of the API.**
  "Not found" and "denied" are both failures. Programs branch on which one
  they get, because one means "nothing there" and the other means "someone
  else's". An emulator that gets the order wrong breaks only the programs
  that run as a standard user. Those are exactly the runs the tests
  skipped.
- **Find which code a program is in from its binary.** The trace had no
  return values and the log had no path. A 16-byte search through the
  executable for the known-folder GUIDs named the folder at once.
- **Machine folders are not the user's to create.** "Make it when first
  asked" was right for a user's own folders and wrong for the machine's.
  Those exist before any program asks for them.
