---
title: "A box waiting for input nobody had: the stub installer that never took up its script"
date: 2026-12-05
issue: [142]
tags: [firefox, installer, nsis, testing, input, debugging]
description: "In the headless runner, Firefox's stub installer hung after its \"couldn't be installed\" box. The box was not stuck in the guest: OTW thought input was still to come, because the empty input script the self-extractor lent the stub was never taken up by a message loop that only peeks and waits alertably."
---

OTW runs Windows programs headless for its tests. There is no screen and
no user; a test can hand the program a *script* of input (`OTW_INPUT`:
"move the mouse here, press Enter, wait 2 s"), and when there is none, a
message box is answered at once with its first button, as if the user
clicked OK.

Firefox's stub installer test (`tests/firefox_stub.rs`) runs the stub with
no network, so the download fails and the stub says "It looks like
Firefox couldn't be installed. Choose OK to start over." The test expects
the stub to end after that. Instead it hung, every time, until the
test's timeout killed it (#142). It hung on master too, before OTW had
WinINet; the issue had called it intermittent, but three runs out of three
hung.

## Looking for where it stops

The first traces were of the wrong things. With a list of suspects
(`ShellExecuteW`, `CreateProcessW`, `SuspendThread`, `TerminateThread`,
InetBgDL's `InternetCloseHandle`...) traced, nothing at all happened after
the box: no API call, from any thread, only the parent process's
`WaitForSingleObject` on the stub polling, and the box's text.

```
guest MessageBox: Firefox Installer — It looks like Firefox couldn't be installed. Choose OK to start over.
[thread] cannot suspend: running [4100], levels []
[thread] cannot suspend: running [4100], levels []
...
```

Even `MessageBoxW` was in the list, yet the trace had no `api
USER32.dll!MessageBoxW` line. NSIS calls `MessageBoxIndirectW`. With that
added (and `OTW_TRACE_RESULTS=1`, which prints each call's return):

```
[apc] thread 4124 calls 0x10041622(0xc62)
api KERNEL32.dll!CloseHandle ... args=[0000028c] t=4124
api USER32.dll!MessageBoxIndirectW esp=0x001ff404 ret=0x00405ad8 args=[0040a3b8] t=4124
guest MessageBox: Firefox Installer — It looks like Firefox couldn't be installed. Choose OK to start over.
```

and no `ret` line, ever. The box never returned. OTW's message box
returns its first button at once when `user::interactive` says no input
can come, and runs a modal loop otherwise; so `interactive` had said yes.
A one-line debug print of what it looked at settled it:

```
[142] interactive: script Some([]) wait 0 until None lent true input [] env None
```

The script was empty, nothing was waiting in the input queue, no
`OTW_INPUT`: but `lent` was true.

## Lent scripts

The script belongs to the program the test starts. Installers rarely do
their work in that program: `Firefox Installer.exe` is a 7-Zip
self-extractor that unpacks `setup-stub.exe` and runs it. So when a
program starts another, OTW *lends* it the rest of the script (#87, #134):
the child gets it, and the parent gets it back when the child ends. The
child takes the script up the first time it looks for input, in its idle
`GetMessage` path; until then it waits in the kernel's object table, and
the child's `script_lent` flag says "a script is on its way to me".

That flag counts as "interactive": a program with a script on its way
should not answer a box before the script arrives.

```mermaid
sequenceDiagram
    participant T as test (no OTW_INPUT)
    participant P as Firefox Installer.exe (7-Zip SFX)
    participant K as kernel objects
    participant S as setup-stub.exe
    T->>P: run, script = [] (empty)
    P->>K: CreateProcess: lend the script (empty)
    K-->>S: scripts[stub] = [], stub.script_lent = true
    loop the stub's message loop
        S->>S: PeekMessageW / MsgWaitForMultipleObjectsEx(MWMO_ALERTABLE)
        Note over S: timer APCs run the NSIS script, each download attempt fails
    end
    Note over S,K: never GetMessage-idle, so never takes the script up
    S->>S: MessageBoxIndirectW("couldn't be installed")
    S->>S: interactive? script_lent = true, so yes
    Note over S: modal loop waits for input that will never come
```

The stub's message loop is Mozilla's NSIS WebBrowser plug-in's: it never
blocks in `GetMessage`; it peeks and then waits alertably in
`MsgWaitForMultipleObjectsEx(.., MWMO_ALERTABLE)` so that its waitable
timers' completion routines run the installer's logic. OTW takes up a
lent script in the `GetMessage` idle path, which this loop never reaches.
So the stub was still "about to receive" an empty script when it showed
its box, and the box waited for it.

## The fix

A message box is a program looking for input. `user::interactive` now
first takes up a script lent to the process (`spawn::reclaim_script`),
then decides: if the script had commands, the box is driven by them as
before; if it was empty, there is no input, and the box is answered with
its first button. The stub's `MB_OKCANCEL` box is answered OK, the stub
ends with exit code 0, and the whole test takes 28 s instead of
running into its timeout.

Two unit tests pin it, without Firefox: a child process lent an empty
script answers its `MB_OKCANCEL | MB_ICONSTOP` box with IDOK at once and
no longer counts as lent; a child lent a script with a key press still
counts as interactive and has the script afterwards.

## What it teaches

* Trace the API the program calls, not the one you would call: NSIS
  uses `MessageBoxIndirectW`, and a filter on `MessageBoxW` sees nothing.
* "Does this call return?" is answered by return tracing; the absence
  of later calls is not the same thing.
* State that is handed over lazily ("taken up when it first looks for
  input") needs every way of looking for input to take it up. A program
  whose loop is `PeekMessage` plus an alertable wait looks for input
  without ever idling in `GetMessage`.
