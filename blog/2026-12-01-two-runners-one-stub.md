---
title: "Empty about:support in one runner, full in the other: a debugging switch left on, and a page Firefox refuses to show"
date: 2026-12-01
issue: [69]
tags: [debugging, testing, firefox, sandbox, kernel32]
description: "Why about:support was empty in one OTW runner and full in the other: a stub switch on by default, and why refusing an AppContainer SID beats implementing it."
---

OTW runs Windows programs two ways. On its bare-metal kernel, programs run
natively on the CPU. On Linux, a headless runner (`otw-vm --run`) executes
the same Win32 reimplementation with programs on an emulated CPU (Unicorn),
scripted by `OTW_INPUT` (wait, screenshot, quit) for tests and debugging.
The two are supposed to disagree only in speed.

Issue #69 said they disagreed about Firefox 161. In the headless runner,
`about:support` showed its section headings but no values, and a page given
on the command line, `data:text/html,<h1>...`, stayed blank after 80
seconds. The toolbar, the tabs and the sandbox banner were drawn, so the
parent process was alive. The suspicion was the runner's thread scheduling
(a sibling issue, #59, had just found a thread starving the others inside a
window procedure).

It turned out to be two unrelated things, neither of them scheduling.

## First, compare with the real thing

Before reading any trace, the same Firefox folder went onto a disk image
and into a QEMU VM running the bare-metal kernel. Firefox was started from
the desktop's Run dialog with the same `data:` URL.

The `data:` tab was blank there too. Its address bar, after switching tabs,
was empty: the page had never been loaded. Firefox blocks top-level
navigation to `data:` URLs that do not come from the user (a phishing
defence since Firefox 59), and a URL on the command line does not count as
typed. Typing `data:text/html,<h1>Hi</h1>` into the address bar of the same
VM showed "Hi" at once, and back in the headless runner a `file:///C:/t.html`
page given on the command line rendered its heading and paragraph. Content
processes paint fine in both runners; the repro was asking for a page
Firefox will not show anywhere.

`about:support` was different: on bare metal its tables were full (name,
version, build ID, user agent, profile folder...), in the runner not.

## The runner said why, it just wasn't the screenshot

The runner's log for `about:support` ended with one line:

```
guest execution failed: guest execution error: unimplemented import kernel32.dll!OpenThread
```

The parent process had stopped. With `OTW_STACK_AT=OpenThread` and an API
trace (after giving `OpenThread` a first implementation), the caller was
clear: one thread called `NtQuerySystemInformation(SystemProcessInformation)`
and then, for every thread listed, `OpenThread(THREAD_QUERY_LIMITED_INFORMATION)`,
`GetThreadTimes` and `GetThreadDescription`. That is
`ChromeUtils.requestProcInfo()`, which `Troubleshoot.sys.mjs` awaits for the
page's Processes section. The page's snapshot resolves only when every
provider has answered, so one provider that never comes back leaves every
table empty.

So why did bare metal not stop there? Its serial log answered that:

```
[stub] kernel32.dll!OpenThread returns 0
[stub] USERENV.dll!DeriveAppContainerSidFromAppContainerName returns 0
[stub] ktmw32.dll!CreateTransaction returns 0
[stub] advapi32.dll!RegCreateKeyTransactedW returns 0
```

`OTW_STUB_MISSING` is a switch for exploring a program: a function OTW lacks
returns 0 and is logged, instead of ending the program, to see what comes
next. The bare-metal kernel sets it in its built-in configuration, so every
program there gets it. The headless runner does not. The same missing
function was a silent zero on one and a fatal stop on the other. Firefox
copes with `OpenThread` failing (it skips that thread), so on bare metal the
page filled in.

```mermaid
sequenceDiagram
    participant P as about:support (Troubleshoot.sys.mjs)
    participant F as Firefox: requestProcInfo()
    participant O as OTW
    P->>F: await the Processes section
    F->>O: NtQuerySystemInformation(SystemProcessInformation)
    O-->>F: processes and their threads
    F->>O: OpenThread(THREAD_QUERY_LIMITED_INFORMATION), for each thread
    alt bare metal: OTW_STUB_MISSING on
        O-->>F: 0, logged as [stub]
        F->>F: skips that thread
        F-->>P: answers
        Note over P: every provider answered: tables filled
    else headless runner: OTW_STUB_MISSING off
        O--xF: unimplemented import: guest execution stops
        Note over P: the snapshot never resolves: every table empty
    end
```

## The second missing function, and why the real answer is "no"

With `OpenThread` in place the runner went further and stopped at
`USERENV.dll!DeriveAppContainerSidFromAppContainerName`, called from
firefox.exe's sandbox broker on the thread that launches utility processes.
The obvious fix is to implement it: an AppContainer SID is `S-1-15-2-` and
the first seven DWORDs of the SHA-256 of the lower-cased name. Done that
way, Firefox died a few calls later on an `int3` in firefox.exe. The trace
between the two showed what the broker does with a valid SID:

```
DeriveAppContainerSidFromAppContainerName -> S_OK
IsValidSid, GetLengthSid, FreeSid
CreateMutexW("_app_container_profile_lock_...")
GetModuleHandleW("kernelbase.dll")            -> 0
GetProcAddress(0, "AppContainerRegisterSid")  -> 0
... int3
```

It goes on to register the AppContainer profile through kernelbase, and a
missing `AppContainerRegisterSid` is a CHECK failure. The disassembly of the
caller shows the other branch: the SID pointer is zeroed first, and a failed
HRESULT (`js` after the call) marks the container invalid and returns. That
is the path bare metal took by accident (S_OK, but a NULL SID that fails
`IsValidSid`). OTW has no AppContainers, no lowbox tokens and no kernelbase
to register them in, so the honest answer is the failure:
`HRESULT_FROM_WIN32(ERROR_NOT_SUPPORTED)` and a NULL SID. The broker then
starts the process without one.

```mermaid
flowchart TD
    A["broker: SID pointer zeroed,<br/>DeriveAppContainerSidFromAppContainerName"] --> B{"HRESULT"}
    B -- "S_OK, valid SID<br/>(a real implementation)" --> C["CreateMutexW(_app_container_profile_lock_...)<br/>GetModuleHandleW(kernelbase.dll) = 0<br/>GetProcAddress(0, AppContainerRegisterSid) = 0"]
    C --> X["CHECK failure: int3"]
    B -- "S_OK, NULL SID<br/>(bare metal's stub, by accident)" --> V["fails IsValidSid:<br/>container invalid"]
    B -- "failed: ERROR_NOT_SUPPORTED, NULL SID<br/>(the fix)" --> V
    V --> S["utility process started<br/>without an AppContainer"]
```

After both changes, with a fresh profile, the runner's screenshot of
`about:support` shows the same filled tables as the VM.

## Tests

Each behaviour Firefox needed is pinned by a unit test of OTW's code alone,
with no Firefox and no VM: `OpenThread` gives a new handle to the caller's
own running threads (the main thread and a created one), and NULL with
`ERROR_INVALID_PARAMETER` for an id it does not know or a thread that ended;
`DeriveAppContainerSidFromAppContainerName` returns a failed HRESULT and
writes a NULL SID over whatever was there.

## What it teaches

- Compare with the real target before believing a repro. Half of this issue
  was Firefox doing its job.
- A debugging switch that is on by default in one environment makes two
  environments disagree in ways that look like timing or scheduling bugs.
  Here the bare-metal kernel was hiding four missing functions, two of which
  (#85: a transacted registry write that "succeeds" without a key) are bugs
  of their own.
- Implementing a function correctly can be worse than refusing it, when the
  caller's next steps need machinery the system does not have. Read what the
  caller does on each branch before choosing the answer.
- Thread ids came up too: OTW numbers threads per process, so
  `requestProcInfo` asking for a child's thread 3 opens the parent's thread 3
  (#86). Windows thread ids are unique across the system, and programs rely
  on it.
