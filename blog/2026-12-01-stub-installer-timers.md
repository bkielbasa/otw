---
title: "An installer that runs on timer callbacks: Firefox's stub, a WebBrowser control and APCs"
date: 2026-12-01
issue: [95]
tags: [installer, firefox, nsis, kernel32, concurrency, debugging]
description: "Firefox's stub installer stopped at a missing URLMON function. Adding it showed how the stub really works: the whole installation runs as waitable-timer completion routines inside a web control's message loop, so OTW needed APCs and a WebBrowser control with no web engine behind it."
---

The Firefox download button on mozilla.org gives Windows users a small
file, `Firefox Installer.exe` (about 500 KB). It is not the installer
itself but a *stub* that downloads the full installer (about 95 MB) and
runs it. On OTW the stub ended at once, right after the UAC prompt:

```
setup-stub.exe - Entry Point Not Found
The procedure entry point CoInternetSetFeatureEnabled could not be
located in the dynamic link library urlmon.dll.
```

OTW didn't have that function. It is trivial to write. What came after it
was more interesting.

## What the stub is made of

The file is a 7-Zip self-extractor. It unpacks `setup-stub.exe`, an NSIS
installer, into `%TEMP%` and runs it. That one asks for elevation through
the NSIS UAC plug-in and starts an elevated copy of itself with `/UAC:...`.
The elevated copy holds a dozen plug-in DLLs in its data block, stored
uncompressed. A few lines of Python that walk NSIS's file records carve
them out (7-Zip lists them but won't extract them). Their import tables
show which plug-in needs what:

| plug-in | job | imports of note |
|---|---|---|
| `WebBrowser.dll` | shows the installer's pages, which are HTML | `urlmon!CoInternetSetFeatureEnabled`, `ole32!OleCreate`, `OleLockRunning` |
| `InetBgDL.dll` | downloads the full installer in the background | WinINet: `InternetOpenW`, `InternetOpenUrlW`, `InternetReadFile`, ... |
| `CertCheck.dll` | checks the download's Authenticode signature | `WINTRUST`, `CRYPT32` |

`WebBrowser.dll` is Mozilla's own plug-in, and its source is public. Its
`DllMain` calls `OleInitialize` and then sets 27 of Internet Explorer's
"feature controls" for the process. That was the first call that failed:

```cpp
for (Feature feature : features) {
  CoInternetSetFeatureEnabled(feature.id, SET_FEATURE_ON_PROCESS, feature.value);
}
```

OTW has no Internet Explorer engine, so these switches change nothing. OTW
now keeps them per process (and per thread for `SET_FEATURE_ON_THREAD`) and
reads them back with IE's defaults. `FEATURE_LOCALMACHINE_LOCKDOWN` set on
the process fails, as the documentation says it does on Windows. That was
the whole fix for the missing entry point.

The more useful question was what the stub would need next, and how
it behaves when it can't get it.

## The installation runs on timers

The NSIS script (`stub.nsh` in Firefox's source) shows the stub's design.
The download page's create function sets a timer and then shows the page:

```nsis
${StartTimer} ${DownloadIntervalMS} StartDownload
${RegisterAllCustomFunctions}
WebBrowser::ShowPage "$PLUGINSDIR\installing.html"
```

`StartTimer` is `WebBrowser::CreateTimer`, and here it is in full, minus
string handling:

```cpp
HANDLE timer = CreateWaitableTimer(nullptr, FALSE, nullptr);
dueTime.QuadPart = -(interval * 10000);
SetWaitableTimer(timer, &dueTime, interval, TimerCallback, (void*)funcAddr, FALSE);
```

`TimerCallback` runs a function of the NSIS script. Each of those functions
then sets the next timer: `StartDownload` starts InetBgDL and sets a timer
for `OnDownload`. `OnDownload` polls the download, then sets `OnCertCheck`,
which calls `LaunchFullInstaller`, which sets `CheckInstall`, and so on. The
whole installation is a chain of **waitable-timer completion routines**.
These are asynchronous procedure calls (APCs). Windows queues them to the
thread that set the timer and runs them only when that thread waits
*alertably*. The only place the stub waits alertably is `ShowPage`'s
message loop:

```cpp
while (!gDone) {
  MsgWaitForMultipleObjectsEx(0, nullptr, 100, QS_ALLINPUT,
                              MWMO_ALERTABLE | MWMO_INPUTAVAILABLE);
  if (PeekMessage(&msg, nullptr, 0, 0, PM_REMOVE)) { ... DispatchMessage(&msg); }
}
```

```mermaid
sequenceDiagram
    participant S as NSIS script
    participant P as WebBrowser.dll
    participant K as OTW (kernel32/user32)
    S->>P: CreateTimer(StartDownload, 200 ms)
    P->>K: CreateWaitableTimer, SetWaitableTimer(routine)
    S->>P: ShowPage(installing.html)
    P->>K: OleCreate(CLSID_WebBrowser) / DoVerb / Navigate
    loop until the script is done
        P->>K: MsgWaitForMultipleObjectsEx(MWMO_ALERTABLE)
        K-->>P: timer due: call routine, WAIT_IO_COMPLETION
        P->>S: TimerCallback: run StartDownload / OnDownload / ...
        S->>P: CreateTimer(next step)
    end
```

This chain had three things OTW lacked. Before this fix, OTW's
`CreateWaitableTimer` existed only for 64-bit programs. It also ignored the
completion routine. `MsgWaitForMultipleObjectsEx` dropped the
`MWMO_ALERTABLE` flag. And the loop only runs if the control can be
created:

```cpp
gBrowser = new WebBrowser(hwnd);          // OleCreate(CLSID_WebBrowser, ...)
if (!gBrowser || !gBrowser->IsInitialized()) {
  return;                                 // no message loop at all
}
```

Without a WebBrowser control there is no fallback: `ShowPage` returns
without entering the loop. The page stays empty, and the NSIS dialog's own
`GetMessage` loop never waits alertably. The timers never fire. On Windows
without MSHTML the stub would sit on an empty window forever. So the
cleanest result OTW could aim for was not an early clean failure. It was
to let the stub's own logic run.

## APCs in OTW's waits

OTW's waits go through one function, `wait_for`. It checks what the thread
waits for and, if nothing is ready, lets other threads run or parks it
until a deadline. On bare metal a thread that has to wait comes off the
CPU and makes the same call again when it is resumed. The timer APCs fit
into this in a few small places:

- `SetWaitableTimer` with a routine records *(timer, thread, routine,
  argument, next due time, period)*.
- An alertable wait checks first whether a call is due for its thread, as
  Windows does: user APCs are delivered when the wait starts. If one is
  due, the wait ends; the routine is called with `(argument, time low, time
  high)`, and the wait returns `WAIT_IO_COMPLETION` (0xC0).
- An alertable wait parks no longer than the thread's next APC is due. The
  scheduler treats a thread whose APC is due as ready.
- A periodic timer whose thread didn't wait alertably for several periods
  calls once, then goes on from the next period. Windows doesn't make up
  missed periods either. A cancelled or closed timer makes no more calls.

```mermaid
stateDiagram-v2
    [*] --> Set: SetWaitableTimer(routine)
    Set --> Due: due time passes
    Due --> Due: thread not waiting alertably (no catch-up)
    Due --> Called: thread enters an alertable wait
    Called --> Set: periodic: next period
    Called --> [*]: one-shot
    Set --> [*]: CancelWaitableTimer / CloseHandle
```

The first headless run with this in place panicked with `RefCell already
borrowed`. The loop was written `while let Some(due) =
shared.borrow_mut().apcs.take_due(..) { call_guest(..) }`, and in Rust a
temporary in a `while let` scrutinee lives until the end of the loop body.
So the shared state stayed borrowed while the NSIS script ran inside the
routine, and the script's first API call hit the borrow. Taking the next
call into a local first fixed it.

## A WebBrowser control with no engine

The last piece is the control. The plug-in's use of it is small:
`OleCreate(CLSID_WebBrowser, IID_IOleObject, ...)`, `IOleObject::DoVerb`
to activate it in the dialog, `QueryInterface` for `IWebBrowser2`,
`put_Silent`, `Navigate`, and at the end `Close`, `SetClientSite(NULL)`
and `Release`. The page's JavaScript only shows progress. It calls back
through `window.external` for strings and the percentage, but none of the
installation logic lives there.

So OTW now has a `CLSID_WebBrowser` of its own. It has four interface
pointers: `IOleObject`, `IWebBrowser2` (with `IWebBrowserApp`,
`IWebBrowser` and `IDispatch`), `IOleInPlaceObject` and
`IOleInPlaceActiveObject`. It does everything except draw the page. Where
the page would be, it puts a static control saying so.

The first version of that note came out squeezed into the dialog's top-left
corner. `DoVerb` passes the rectangle the dialog had *before* the plug-in
resized it to fit the installer window. The real control learns its final
size through in-place activation. During `DoVerb` it calls the container's
`IOleInPlaceSite::OnInPlaceActivate`. There the plug-in takes
`IOleInPlaceObject` from the control, and from then on it sizes the control
with `SetObjectRects`. Once OTW's control went through the same handshake,
the note followed the window like a real page would.

The vtables follow Windows' order: `Navigate` is method 11, `put_Silent`
method 60, 71 methods in all; `SetObjectRects` is method 7 of
`IOleInPlaceObject`. Unit tests pin those indices, because a COM method is
nothing but a slot number.

## What a user sees now

Started from the Downloads folder in Files, as a signed-in account: UAC
asks, the "Firefox Installer" window opens with the note where the page
would be, and the stub starts its download. OTW's WinINet makes no
connections yet (#75), so `InternetOpenW` fails, InetBgDL reports status
418 ("I'm a teapot", its code for "see the Win32 error"), and the script
retries nine times, three seconds apart. Then it shows its own error,
*"It looks like Firefox couldn't be installed. Choose OK to start over."*,
and exits normally. The full installer, `Firefox Setup.exe`, installs
Firefox on OTW. Once WinINet can fetch over HTTPS, the same chain of timers
will download that installer and start it.

## What it teaches

- **Read the plug-in before guessing at fallbacks.** The hope was that the
  stub would fall back to something when the web control was missing. Its
  source shows the opposite: without the control there is no message loop,
  so the timers never run. The fix had to make the control exist, not make
  it fail cleanly.
- **APCs are part of the control flow, not an optimisation.** A program can
  run its whole business logic in completion routines and rely on
  `MWMO_ALERTABLE` to make them run. An OS that drops the alertable flag
  doesn't crash the program. It just stops it in a way that looks like a
  hang.
- **A COM object can be useful without its core.** Hosts often need the
  object to exist and follow the protocol (activate, navigate, close,
  release) far more than they need what it draws.
