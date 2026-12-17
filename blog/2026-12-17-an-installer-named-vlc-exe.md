---
title: "Saved as vlc.exe: two NSIS installers that \"fail\" silently because of how they were run"
date: 2026-12-17
issue: [578, 579]
tags: [installer, nsis, processes, testing, debugging]
description: "VLC's installer, renamed to vlc.exe and run with /S, exits 0 and installs only an empty folder: it closes every process named vlc.exe before it copies anything, itself included. NotepadNext's exits with 666660 because its multi-user plugin refuses /S without /allusers or /currentuser. Neither is a bug in the system running them."
---

Two silent installs went wrong in the same test session, and both looked
like bugs in the operating system running them. VLC 3.0.24's installer,
run as `C:\inst\vlc.exe /S` and allowed to elevate, ended without a word;
afterwards `C:\Program Files\VideoLAN\VLC` existed but was empty, and no
uninstall entry was written. NotepadNext v0.14's installer, run as
`C:\inst\nnext.exe /S`, ended at once with exit code **666660** and wrote
nothing. Both installers had passed automated tests on the same system,
started a little differently. The cause was in the command line both
times, and Windows behaves the same way. This post is about how that was
pinned down, and about two installer habits worth knowing if you script
installs anywhere: in CI images, under Wine, in a deployment tool, or in a
test harness that renames its downloads.

## VLC: the installer that closes itself

The setting is OTW, an operating system that runs Windows programs on its
own kernel. Its bare-metal kernel can log every file call to the serial
port. With that switched on, the renamed VLC installer's log ended like
this:

```
[file] CreateDirectoryA "C:\\Program Files\\VideoLAN\\VLC" -> Ok(())
[file] CreateFile "...\\Temp\\nszD805.TMP\\nsProcess.dll" access 0x40000000 ...
OTW kernel: vlc.exe exited with 0
```

So it made the install folder, unpacked one NSIS plugin, `nsProcess.dll`,
and exited with code 0. The same installer run under its own name, a few
minutes later in another VM, installed in 86 seconds, plugin cache and
uninstall entry included.

VLC's NSIS script (`extras/package/win32/NSIS/vlc.win32.nsi.in`) explains
it. The first section does `SetOutPath "$INSTDIR"`, which creates the
folder, then calls `CheckRunningProcesses` from `helpers/utils.nsh`:

```nsis
Function CheckRunningProcesses
    ${nsProcess::FindProcess} "vlc.exe" $R0
    StrCmp $R0 0 0 end
    IfSilent +3
    BringToFront
    MessageBox MB_OKCANCEL|MB_ICONQUESTION "$(MessageBox_VLCRunning)" IDCANCEL stop
    ${nsProcess::CloseProcess} "vlc.exe" $R0
    ...
```

Interactively it asks first. In silent mode it goes straight to
`CloseProcess`, which closes *every* process whose image name is
`vlc.exe`. An installer saved as `vlc.exe` is one of them. An API trace
from OTW's headless runner shows the plugin's calls:

```
api ntdll.dll!NtQuerySystemInformation args=[00000005, ...]   ; SystemProcessInformation
api KERNEL32.dll!OpenProcess args=[00100401, 00000000, 00000001] ; its own process id
api USER32.dll!EnumWindows ...                                ; WM_CLOSE to its windows
api KERNEL32.dll!TerminateProcess args=[ffffffff, 00000000]
guest exited with status 0x00000000
```

```mermaid
sequenceDiagram
    participant U as Run... / UAC
    participant I as vlc.exe (the installer)
    participant P as nsProcess.dll
    participant K as kernel
    U->>I: vlc.exe /S (elevated)
    I->>K: CreateDirectory Program Files\VideoLAN\VLC
    I->>P: FindProcess "vlc.exe"
    P->>K: NtQuerySystemInformation(SystemProcessInformation)
    K-->>P: ..., vlc.exe (pid = the installer's own)
    P-->>I: found (0)
    Note over I: silent: no question asked
    I->>P: CloseProcess "vlc.exe"
    P->>K: OpenProcess(own pid, TERMINATE)
    P->>K: TerminateProcess(handle, 0)
    K-->>U: exit code 0, nothing installed
```

Exit code 0, no message, an empty folder: what the tester saw. Windows
does the same; nothing in this depends on the OS beyond listing processes
by image name and letting a process terminate itself.

## NotepadNext: 666660 is "invalid command-line parameters"

NotepadNext's installer uses NsisMultiUser, a widely used NSIS include
for "install for me or for everyone" installers. It defines its own exit
codes at the top of `NsisMultiUser.nsh`:

```nsis
!define MULTIUSER_ERROR_INVALID_PARAMETERS 666660
!define MULTIUSER_ERROR_ELEVATION_NOT_ALLOWED 666661
!define MULTIUSER_ERROR_NOT_INSTALLED 666662
!define MULTIUSER_ERROR_RUN_UNINSTALLER_FAILED 666663
!define MULTIUSER_ERROR_ELEVATION_FAILED 666666
```

and, a bit further down:

```nsis
${if} ${silent}
    ${andif} $CmdLineInstallMode == ""
    SetErrorLevel ${MULTIUSER_ERROR_INVALID_PARAMETERS} ; one of the /allusers or /currentuser parameters is required in silent mode
    Quit
${endif}
```

So `/S` alone is refused on purpose: a silent install has to say whose it
is. On the same VM, `nnext.exe /S /currentuser` installed to
`%LOCALAPPDATA%\Notepad Next` with a per-user uninstall entry, and
`/allusers /S` started the installer's own elevated copy (the UAC prompt
appeared, from the installer rather than from its manifest, which asks
for `asInvoker`) and installed to `C:\Program Files\Notepad Next`. winget's
manifest for the package already knows this: each scope's installer has
`InstallerSwitches: Custom: /CURRENTUSER` or `/ALLUSERS`, and a client that
follows the manifest passes it after `/S`.

## Why the automated tests passed

Each test ran the installer the way its author had read the installer:
VLC under its own file name, NotepadNext interactively, clicking through
the install-mode page. The manual check renamed the files to short names
and used the textbook NSIS `/S`. Both changes looked harmless.

## What to take from it

- **An installer's file name can be an input.** Any installer that closes
  the program it is about to replace by image name (`nsProcess`,
  `FindProcDLL`, `taskkill /im`, a PowerShell `Stop-Process -Name`) will
  include itself if it is saved under that name. Keep downloaded installers
  under their own names, or at least not the name of the program they
  install.
- **Exit code 0 from a silent install does not mean it installed.** Check
  for a file it must write, or its uninstall key.
- **Large, odd exit codes are often the installer's own.** Before chasing
  666660 as a crash or an NTSTATUS, grep the installer framework's sources
  for it: NSIS includes like NsisMultiUser define theirs in the header.
- **Before calling a silent install broken, look at what the package
  manager passes.** winget's `InstallerSwitches` (`Silent`, `Custom`,
  `Upgrade`) record exactly the extra switches an installer needs.

In OTW the fix was a pair of unit tests, not code: one checks that the
App Center passes NotepadNext's scope switch after `/S`, and one checks
that a process started as `C:\inst\vlc.exe` is listed under that name and
can end itself through the handle `OpenProcess` gives for its own id, the
two things VLC's installer depends on.
