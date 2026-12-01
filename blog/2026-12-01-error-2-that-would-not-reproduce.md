---
title: "\"Error 2\": a Firefox installer failure that no way of starting it would reproduce"
date: 2026-12-01
issue: [94, 95]
tags: [installer, firefox, nsis, kernel32, debugging, testing]
description: "A user's Firefox installer, started from the App Center, failed at once with \"error 2\". Every way of starting it on bare metal reached the wizard; what turned up was a ShellExecute that called every failure \"file not found\", a FormatMessage that said \"Error 2.\", and the other Firefox installer."
---

The report was one line: *when I start the Firefox installer, it fails
immediately with error 2*. Error 2 is `ERROR_FILE_NOT_FOUND`. OTW's
real-installer test, which runs `Firefox Setup.exe /S` in the headless
runner, passed. So the difference had to be in how a person starts it: on
bare metal, signed in to the account made on the first-boot screen, by
double-clicking it.

This post is about trying to reproduce that, what it showed about the chain
of processes behind "starting Firefox's installer", and the two real gaps
it found, neither of which was the one we went looking for.

## What starting the installer actually starts

`Firefox Setup.exe` is not the installer. It is a 7-Zip self-extractor
which unpacks Firefox's NSIS installer into the user's temporary folder and
runs it from there. That installer then asks for elevation through the NSIS
UAC plug-in, which starts *another copy of itself*, elevated, with
`/UAC:<window> /NCRC`; the first copy waits and passes the second one's exit
code back up.

```mermaid
sequenceDiagram
    participant U as User (Files / desktop)
    participant S as OTW shell
    participant X as Firefox Setup.exe<br/>(7-Zip SFX)
    participant A as setup.exe<br/>(NSIS, unelevated)
    participant E as setup.exe /UAC:…<br/>(NSIS, elevated)
    U->>S: double-click
    S->>X: start, command line "Firefox Setup.exe"
    X->>X: GetTempPath → C:\Users\Alice\AppData\Local\Temp\7zS…\
    X->>A: CreateProcess(".\setup.exe")
    A->>S: ShellExecuteEx("runas", setup.exe)
    S-->>U: User Account Control: Yes / No
    U-->>S: Yes
    S->>E: start with the administrator's full token
    E-->>U: Welcome to the Mozilla Firefox Setup Wizard
    E-->>A: exit code
    A-->>X: exit code
    X-->>S: exit code ("exited with code N" if not 0)
```

Every arrow is a place a "file not found" can come from: the temporary
folder of a signed-in account (`%LOCALAPPDATA%\Temp`, not the `C:\TEMP` of
the account-less runner), the relative `.\setup.exe`, the path handed to
`ShellExecuteEx` for the elevated copy, the token it runs with.

## Ten ways in, one wizard

The image was built from master with the installer on drive C and booted in
QEMU, with nothing pre-made: the "Welcome to OTW" screen asked for the first
account, and everything after that was keystrokes and clicks sent through
QMP, with `OTW_TRACE_FILES` writing every file call to the serial log. Then
the installer was started every way a person would:

| How it was started | Result |
|---|---|
| Files, `C:\Firefox Setup.exe` | UAC prompt, then the wizard |
| Files, the account's `Downloads` | wizard |
| Files, renamed to `Firefox Setup 145.0.exe` (two spaces) | wizard |
| the desktop, from the account's `Desktop` folder | wizard |
| Files, an NTFS drive `D:` (a Windows partition) | wizard |
| App Center: Download, then "Run installer" | wizard, and a full install |
| an account named `Ann Lee` (a space in every temp path) | wizard |
| after a restart and logging on again | wizard |
| UAC answered "No" | wizard, unelevated |
| again, over an installed Firefox | wizard |

All of that on current master and on the v0.2.0 release image, and the
App Center path through to "Mozilla Firefox has been installed on your
computer". One more suspect was a bug fixed the night before v0.2.0: the
desktop used to start the program with its name unquoted, so the
self-extractor saw `Firefox Setup.exe` as a program `Firefox` with an
argument `Setup.exe`, and passed `Setup.exe` on to Firefox's setup. An
image built from the commit before that fix showed exactly that in its log:

```
OTW kernel: process 0x1008 starts alongside 0x1004: .\setup.exe Setup.exe
```

and still reached the wizard and installed. NSIS ignored the stray word.

## The other Firefox installer

There are two. Mozilla's download page gives Windows users
`Firefox Installer.exe`, a 500 KB **stub** that downloads Firefox itself;
`Firefox Setup.exe` is the 95 MB **full** installer that OTW's test uses.
Someone who says "the Firefox installer" has most likely downloaded the
first. It did fail at once, on master and on v0.2.0:

```
OTW kernel: asked to run C:\Firefox Installer.exe
OTW kernel: process 0x1008 starts alongside 0x1004: .\setup-stub.exe
[uac] C:\Users\Alice\AppData\Local\Temp\7zS40088C70\.\setup-stub.exe runs elevated as Alice
OTW kernel: setup-stub.exe: The procedure entry point CoInternetSetFeatureEnabled
            could not be located in the dynamic link library urlmon.dll.
OTW kernel: Firefox Installer.exe exited with 0
```

The stub draws its window as an HTML page in an embedded browser control,
through an NSIS plug-in (`WebBrowser.dll`) that calls URLMON's
`CoInternetSetFeatureEnabled` before it makes the control. OTW has no URLMON
functions at all. Because OTW binds a system DLL's functions when they are
first called rather than when the plug-in is loaded, the process gets as
far as that call and then ends with Windows' "Entry Point Not Found" box.
That is its own piece of work (the browser control behind it is the real
cost), filed as #95.

## Where the "2" in a message comes from

Without the exact dialog, the question becomes: which messages on OTW would
a person read as "error 2"? There are three, at three levels of the chain
above:

```mermaid
flowchart TD
    F["a call fails with ERROR_FILE_NOT_FOUND (2)"] --> P1["the program shows it:<br/>FormatMessage(FROM_SYSTEM, 2)"]
    F --> P2["ShellExecute returns SE_ERR_FNF (2):<br/>App Center: Couldn't open … (error 2)"]
    N["NSIS .onInit aborts (Quit, no error level)"] --> P3["process exits with 2:<br/>desktop: … exited with code 2."]
    P1 --> B["OTW before: Error 2."]
    P1 --> A["OTW now / Windows:<br/>The system cannot find the file specified."]
```

The first one was simply wrong. `FormatMessage` with
`FORMAT_MESSAGE_FROM_SYSTEM` answered every system code with a generic
`Error N.`, so any Windows program that reports a failure the usual way
(`GetLastError`, then `FormatMessage`, then a message box, as 7-Zip's
self-extractor reports its own failures) showed
"Error 2." where Windows says "The system cannot find the file specified."
It now has Windows' wording for the codes programs show most (file and path
not found, access denied, sharing violation, bad parameter, disk full,
module or procedure not found, elevation required, cancelled by the user),
and keeps the generic text for the rest.

## The user's answer: App Center, and a "2" that meant anything

Asked, the user said they had downloaded Firefox with OTW's App Center
and started it there. So the message was the second box above: App
Center's "Run installer" calls `ShellExecuteW(hwnd, "open", path, NULL,
folder)` and, when the result is 32 or less, shows "Couldn't open … (error
N)".

What App Center does with Firefox is deterministic, and checking it
removed the obvious suspects. From `Mozilla.Firefox`'s winget manifest
(160.0.1 today: one NSIS installer each for x86, x64 and arm64) it picks
the x64 one, saves it under the account's Downloads folder as given by
`SHGetKnownFolderPath(FOLDERID_Downloads)`, with the name decoded from the
URL (`Firefox%20Setup%20160.0.1.exe` becomes `Firefox Setup 160.0.1.exe`),
and passes that absolute path to `ShellExecuteW`. Repeated on bare metal
with the App Center binary from the v0.2.0 release, on master and on
v0.2.0, from an NVMe and from a SATA disk, with "Download again" over an
existing file and with "Run installer" clicked twice, it started the
installer every time, through to Firefox's own first-run page.

What reading `ShellExecute` on OTW did show is why "error 2" said nothing
at all:

```mermaid
flowchart LR
    S["ShellExecute(path)"] --> L{"launcher.start"}
    L -- "file missing" --> E2["Err(2)"]
    L -- "PE headers unreadable" --> E2
    L -- "out of memory" --> E2
    L -- "anything else" --> E2
    E2 --> R["shell_execute_result:<br/>every code but 5 and 1223 → SE_ERR_FNF (2)"]
    R --> M["App Center: Couldn't open … (error 2)"]
```

Every failure to start a program became `ERROR_FILE_NOT_FOUND`, and every
error code but "access denied" and "cancelled" became `SE_ERR_FNF`. Windows
does not do that: `ShellExecute` returns `SE_ERR_PNF` (3) for a missing
folder, `SE_ERR_OOM` (8), `ERROR_BAD_FORMAT` (11) for a file it cannot run,
`SE_ERR_SHARE` (26), `SE_ERR_NOASSOC` (31), `SE_ERR_DLLNOTFOUND` (32), and
sets the last error to the real code. OTW now does the same, a launcher's
failure is classified (not found, access denied, memory, not a loadable
program) and logged with its reason, and App Center's message says what the
number means ("the file was not found (error 2)"). The next report will
name the cause, even where an emulator could not reproduce it.

## What the user's way is now covered by

The headless real-installer test ran as Windows 95 ran: no accounts, the
legacy user, `C:\TEMP`. A second one now runs the installer the way the
report describes, still headless:

- a drive with the first account in its account store (an administrator),
  so the runner's program runs as that account, **unelevated**, as the
  shell starts programs (`OTW_UNELEVATED`);
- the installer in that account's `Downloads`, started with the command
  line the desktop and Files build for a name with a space (the quoted
  name, from the same function the bare-metal desktop calls);
- an elevation prompt, should the setup raise one, agreed to
  (`OTW_ELEVATE=yes`; a silent install, it runs as the account);
- and it checks that Firefox is installed, that the self-extractor used the
  account's temporary folder, and that `C:\TEMP` was never made.

The Linux runner's desktop session also built command lines unquoted, the
same bug the bare-metal desktop had; it now uses the same quoting.

## What it teaches

- **Name the binary.** "The Firefox installer" is two different programs
  with two different code paths; the one the test covers is not the one
  the download button gives.
- **A reproduction matrix is cheap when input is scriptable.** Driving the
  real desktop through QMP (type, click, screenshot) with a file-call trace
  on the serial port made ten bare-metal runs an afternoon's work, and each
  one ruled out a precise hypothesis: the profile's TEMP, spaces in names,
  the unquoted command line, another file system, elevation declined.
- **Error texts are part of the API.** A generic "Error 2." is accurate and
  useless; Windows' sentence is what people report, search for, and what
  tells a developer which call failed.
