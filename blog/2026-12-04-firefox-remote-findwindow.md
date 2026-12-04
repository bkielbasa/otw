---
title: "\"Firefox is already running, but is not responding\": a FindWindow that saw one process, and a COPYDATASTRUCT read at the wrong width"
date: 2026-12-04
issue: [120]
tags: [firefox, user32, processes, debugging]
description: "A second firefox.exe hands its URL to the running one with FindWindow and WM_COPYDATA. On OTW, FindWindow looked only at the caller's own windows, and a 64-bit COPYDATASTRUCT was copied with the 32-bit layout, so the URL never arrived."
---

With Firefox open on OTW, typing `https://example.com/` in the Run dialog
starts the default browser's command, `"C:\ff\firefox.exe" -osint -url
"https://example.com/"`. On Windows the new `firefox.exe` notices the
profile is in use, hands its command line to the running Firefox, and
exits; the running one opens a tab. On OTW the new one showed Firefox's own
message instead: *Firefox is already running, but is not responding. To
use Firefox, you must first close the existing Firefox process, restart
your device, or use a different profile.* The running Firefox was idle and
answered clicks.

## How one Firefox talks to another on Windows

Firefox's "remote service" on Windows is old-fashioned Win32. Each running
instance makes a hidden top-level window (style `WS_CAPTION`, no title,
parent 0) of a class named after the program and the profile. A new
instance, before it locks the profile, looks for that class and, if it
finds the window, sends it the command line and working directory in a
`WM_COPYDATA`, then exits. Only when no window answers does it go on to
the profile lock, find `parent.lock` held, and show the "not responding"
dialog. The code is short (`nsWinRemoteClient::SendCommandLine`):
`FindWindowW(className, NULL)`, then `SendMessageW(hwnd, WM_COPYDATA, 0,
&cds)`.

```mermaid
sequenceDiagram
    participant N as new firefox.exe
    participant U as USER32 (OTW)
    participant R as running Firefox
    Note over R: CreateWindowW("Firefox_…_RemoteWindow", NULL, WS_CAPTION)
    N->>U: FindWindowW("Firefox_…_RemoteWindow", NULL)
    U-->>N: HWND of R's window (was: 0)
    N->>U: SendMessageW(hwnd, WM_COPYDATA, &COPYDATASTRUCT)
    U->>R: WM_COPYDATA, data copied into R
    R->>R: parse command line, open tab
    R-->>N: HWND of the browser window
    N->>N: exit(0)
```

## Running two Firefoxes in the headless runner

OTW has a headless runner (`otw-vm --run`) that runs a Windows program
with API tracing on the Linux host, and it runs `cmd.exe` (OTW's own) as
well. A batch file was enough to reproduce the issue: `start` Firefox,
wait until its session store file appears (that is, until it is up), then
run a second `firefox.exe` on the same profile with a URL, all with
`OTW_TRACE_API=FindWindowW,SendMessageW,…` and `OTW_TRACE_RESULTS` on.

The first attempt taught something about Firefox rather than OTW: the
second instance exited at once with code 127, before it touched a single
window. The full trace of its main thread ended in

```
api KERNEL32.dll!SetDllDirectoryW ...
api api-ms-win-crt-runtime-l1-1-0.dll!exit args=[0000007f]
```

The test command line was `firefox.exe -profile C:\profile -osint -url …`.
`-osint` ("opened by the OS integration") must come first, followed only
by `-url URL`: Firefox checks this very early (it guards against
command-line injection through URL handlers) and exits with 127 when
anything else is on the line. The real handler command, `firefox.exe
-osint -url "%1"`, is fine; the test used `firefox.exe -profile C:\profile
URL` from then on.

With that, master gave the issue's behaviour, and the trace showed where:

```
api USER32.dll!FindWindowW args=[63f17a88, 00000000] t=5564
ret USER32.dll!FindWindowW = 0x0
api USER32.dll!SendMessageW args=[00b01004, 00000080, ...]   <- WM_SETICON to its own new window
api USER32.dll!SendMessageW args=[00b01004, 0000000c, ...]   <- WM_SETTEXT: the "Close Firefox" dialog
```

`FindWindowW` returned 0, although the first Firefox had made the window
minutes earlier.

## Root cause 1: FindWindow saw only the caller's windows

A process's Win32 state on OTW is its own: its windows live in its
`GuiState`, reached only from its own threads. Messages to another
process's windows already worked (a window handle carries its process's
slot; `SendMessage` to it goes through that process's inbox and runs on
the window's thread), and the kernel object table (`kobj`) knew which
process each window belongs to. But `FindWindow` and `FindWindowEx`
searched only `GuiState`, the caller's own windows. On Windows they search
the whole desktop.

The fix gives `kobj` what `FindWindow` needs to look across processes:
every top-level window is noted there when it is made, with its class, its
title (kept up to date by `WM_SETTEXT` and `WM_NCCREATE`) and whether it
is message-only (made with `HWND_MESSAGE` as parent). `FindWindow` and
`FindWindowEx` with parent 0 look at the caller's own windows first, then
at the other running processes' top-level windows, newest first;
message-only windows are skipped there, as on Windows, and
`FindWindowEx(HWND_MESSAGE, …)` looks only among them. A window leaves the
table when it is destroyed or its process ends.

After that, the trace on the same run:

```
ret USER32.dll!FindWindowW = 0x10100c
api USER32.dll!SendMessageW args=[0010100c, 0000004a, 00000000, 001fec80]
[xmsg 0x1664] thread 5736 sends 0x4a to 0x10100c of process 0x1008
ret USER32.dll!SendMessageW = 0x10100a
api api-ms-win-crt-runtime-l1-1-0.dll!exit args=[00000000]
```

The second Firefox found the window, the running one answered with its
browser window's handle (what Firefox's remote window procedure returns
after handling a command line), and the second exited 0.

## Root cause 2: a 64-bit COPYDATASTRUCT read as a 32-bit one

On the bare-metal OS the dialog was gone too, but the URL still did not
open: the new `firefox.exe` ran 248 ms and exited 0, and the running
Firefox showed nothing new. The answer was in how OTW copies
`WM_COPYDATA` into the receiving process. `COPYDATASTRUCT` is

```c
typedef struct { ULONG_PTR dwData; DWORD cbData; PVOID lpData; } COPYDATASTRUCT;
```

and OTW's copy read it with the 32-bit layout only, written when every
program that used it was 32-bit. Firefox is 64-bit:

| offset | 32-bit layout | 64-bit layout (Firefox) | what OTW read |
|---|---|---|---|
| 0 | dwData | dwData (low half) | dwData |
| 4 | cbData | dwData (high half) = 0 | cbData = **0** |
| 8 | lpData | cbData | lpData |
| 12 | | padding | |
| 16 | | lpData | |

So the running Firefox received a message with no data: no command line,
no URL. Firefox's receiver drops a message it cannot parse without
complaint, and the sender does not look at the result, so nothing failed
loudly. (In the headless runner the running Firefox did start a new
content process after the message, which looked like success; the page it
was meant to load was never in it.)

The copy is now made in a form that does not depend on either side's
layout: dwData as 8 bytes, cbData, then the data. The sender reads the
structure in its own layout (12 bytes for a 32-bit process, 24 for a
64-bit one) and the receiver gets it rebuilt in *its* layout, the pointer
fixed up to the data that follows the header. A 32-bit program can send to
a 64-bit window and the other way round, as on Windows (WoW64 does the
same thunking for `WM_COPYDATA`).

On the bare-metal OS (QEMU, fresh drive C: with Firefox in `C:\ff`,
Firefox open at its welcome page), Run `C:\ff\firefox.exe -osint -url
https://example.com/` now adds an *Example Domain* tab to the running
Firefox and makes it the current one; the new `firefox.exe` is gone after
about a quarter of a second. `C:\ff\firefox.exe https://example.org/`
adds a third tab the same way.

```mermaid
flowchart LR
    A[new firefox.exe] --> B{FindWindowW class}
    B -->|before: only its own windows → 0| C[lock profile: parent.lock held]
    C --> D["'already running, but is not responding'"]
    B -->|after: every process's top-level windows| E[SendMessageW WM_COPYDATA]
    E -->|before: 32-bit layout, cbData = 0| F[running Firefox gets no command line]
    E -->|after: copied in each side's layout| G[running Firefox opens the URL in a tab]
```

## Pinned down

Unit tests of OTW alone, no Firefox:

- a process finds another process's top-level window by class
  (case-insensitive), by class and empty title, not by a wrong title, not
  as a child of another window, and no longer once its process ended;
- the caller's own window comes first, the other process's after it with
  `FindWindowEx(…, after, …)`, and a destroyed window is not found;
- `FindWindow` passes over another process's message-only window, and
  `FindWindowEx(HWND_MESSAGE, …)` finds it;
- a window found by the title it got later through `WM_SETTEXT`;
- a 64-bit `COPYDATASTRUCT` keeps its size and data, and is laid out for
  a 64-bit or a 32-bit receiver; a 32-bit one reaches a 64-bit window.

## What it teaches

- "Not responding" was not about responding. The message is Firefox's
  fallback when it cannot *find* the running instance; the place to look
  was the lookup, not the receiver's message loop.
- An API that looks up something system-wide (windows by class, named
  objects, atoms) has to see every process. Per-process state that was
  enough for one program at a time breaks the first time two instances of
  one program meet.
- Structures with pointers in them change size between 32 and 64 bits,
  and code that copies them between processes has to know both layouts.
  A copy that silently loses the data is worse than one that fails: here
  both sides went on as if all was well.
- Check a test command line against the program's own rules before
  blaming the system under test: `-osint` must come first, or Firefox
  exits 127.
