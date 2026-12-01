---
title: "Running Firefox's Windows sandbox for real: tokens, a broker that patches NTDLL, and the road from level 7 to 9"
date: 2026-11-30
issue: [10, 67]
tags: [sandbox, firefox, ntdll, advapi32, processes]
description: "What it takes to run Firefox's Chromium-based sandbox for real: tokens, a broker that patches NTDLL syscall stubs, and three bugs between level 7 and level 9."
---

Firefox on Windows isolates web content using Chromium's sandbox code:
restricted tokens, low and untrusted integrity levels, job objects,
alternate desktops, process mitigation policies, and a **broker** in the
parent that intercepts NT calls in the child. For a while OTW ran Firefox
with `MOZ_DISABLE_CONTENT_SANDBOX`. This issue set out to turn it on, with a
condition written into the plan: OTW's access checks, integrity levels and
job objects must *actually confine* the child, "so the sandbox is not just
reported as on".

This post walks through what that took, and the three bugs that sat between
"sandbox on" and Firefox's default content level 9.

## Tokens that mean something

Commit e05f54d made tokens kernel objects that carry what a sandbox takes
away: `CreateRestrictedToken`'s deny-only and restricting SIDs, privileges,
the integrity level from `SetTokenInformation`, and a default DACL. Threads
can impersonate (`SetThreadToken`, including on a suspended child's first
thread, `ImpersonateLoggedOnUser`, `ImpersonateSelf`, `RevertToSelf`).

File and registry checks use the **thread's effective token** and apply
Windows' rules to a restricted one: the object must grant access to one of
the token's enabled SIDs *and*, when the token is restricted, to one of its
restricting SIDs; and there is no write-up across integrity levels (files
are medium, `AppData\LocalLow` and `Temp\Low` are low).

## Being a broker's target

Chromium's broker does unusual things to the process it spawns. Commit
929ffa0 made OTW support them:

- A process created suspended is fully loaded before it waits to be resumed,
  with its PEB naming its image. While suspended, and later between its
  calls, it serves other processes' `ReadProcessMemory`,
  `WriteProcessMemory`, `VirtualAllocEx`/`ProtectEx`/`FreeEx`/`QueryEx` and
  `NtQueryInformationProcess`.
- **NTDLL's `Nt*` exports are real system-call stubs**, written at the same
  place in every process:

  ```
  mov r10, rcx
  mov eax, n
  syscall
  ret
  ```

  The broker patches these stubs in the child to redirect calls like
  `NtCreateFile` to its interceptions. So OTW has to let the original
  `syscall` mean something: on bare metal it is an invalid opcode that the
  kernel catches, under the Unicorn test runner a hook, and in both cases
  it goes to the function's implementation as a system service.
- `CreateFile` that is denied to a process whose `NtCreateFile` the broker
  intercepts goes through that interception, as Windows' `CreateFile` would.
- `RegisterWaitForSingleObject` in 64-bit processes waits on a thread of its
  own and calls back, which is the broker's IPC thread pool.

```mermaid
sequenceDiagram
    participant B as Broker (parent)
    participant C as Child, suspended
    participant N as Child's NTDLL stubs
    participant O as OTW
    B->>C: CreateProcess(CREATE_SUSPENDED)
    Note over C: fully loaded, PEB names its image
    B->>N: Read/WriteProcessMemory, VirtualAllocEx:<br/>patch NtCreateFile to its interception
    B->>C: ResumeThread
    C->>N: CreateFile, denied to it
    N->>N: patched stub: the interception
    N->>O: the original stub's syscall
    Note over O: bare metal: invalid opcode caught<br/>Unicorn runner: a hook
    O-->>N: NtCreateFile's implementation, as a system service
```

Commit 1110348 added the further native functions the broker intercepts
(`NtOpenProcess`, `NtOpenThread`, `NtOpenProcessToken(Ex)`,
`NtSetInformationThread`, `NtOpenSection`, `NtOpenKey(Ex)`, `NtCreateKey`,
the virtual-memory calls and more), all exported as syscall stubs.

## Jobs, desktops, mitigations, enforced

Commit dd26693 made job objects keep and enforce their limits: an active
process limit refuses `CreateProcess` with `ERROR_NOT_ENOUGH_QUOTA`,
`KILL_ON_JOB_CLOSE` ends the members, UI restrictions refuse the clipboard,
`SystemParametersInfo` set actions, `ExitWindowsEx`, display changes,
desktop switches and access to windows outside the job. Window stations
and desktops became real objects: a process started on another desktop
draws nothing on the user's and gets no input. Mitigation policies are
kept, reported, never relaxed, and enforced where OTW can: no dynamic
code, no child processes, win32k lockdown.

A test (commit bbc84b9) checks the point of it all: a sandboxed content
process opens nothing outside its allowed paths.

With that, content processes ran sandboxed on bare metal and example.com
rendered (commit 86d39ad). But `about:support` said **level 7**, not 9.

## Why level 7: a cap inside Firefox

Firefox caps the content level at 7 when not all media decoders are
remote. The issue (#67) quotes the condition from `SandboxSettings.cpp`:

```
level >= 8 && !PDMFactory::AllDecodersAreRemote()
```

and OTW's own Firefox prefs (`defaults/pref/otw.js`) had turned off the
RDD and utility processes (`media.rdd-process.enabled` and
`media.utility-process.enabled` set to false). So level 9 required running
those processes too, in their own, stricter sandboxes. Turned on, the
utility process did not start:

```
Failed to launch utility subprocess @SB::LA::SpawnTarget (Error:-2147024774)
```

-2147024774 is `0x8007007A`, `HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER)`.

The road from there to level 9:

```mermaid
flowchart TD
    A["otw.js: RDD and utility processes off"] --> L7["not all decoders remote:<br/>level capped at 7"]
    L7 --> B["turn the RDD and utility processes on"]
    B --> E1["utility process: SpawnTarget fails<br/>ERROR_INSUFFICIENT_BUFFER"]
    E1 -- "Bug A: a four-byte privilege list" --> E2["SpawnTarget fails<br/>ERROR_BAD_IMPERSONATION_LEVEL"]
    E2 -- "Bug B: .NET stubs shadowed SetThreadToken" --> L9["Level 9, Effective 9,<br/>Win32k Lockdown"]
    E2 -. "same commit" .-> C["Bug C: a target killed while<br/>suspended must never run"]
```

## Bug A: a four-byte privilege list

The utility process uses `USER_LOCKDOWN`, and Chromium's
`RemoveAllPrivileges` queries the token's privileges before removing them.
OTW's answer to that query was four bytes long, and the
call failed on it. Commit 19886d7 made tokens list real privileges
(`SeChangeNotifyPrivilege` for everyone, a user's few, an elevated
administrator's more), made `DISABLE_MAX_PRIVILEGE` keep only
`SeChangeNotifyPrivilege`, and made `AdjustTokenPrivileges` with
`SE_PRIVILEGE_REMOVED` take privileges away. Removing or disabling is never
`ERROR_NOT_ALL_ASSIGNED`; enabling one unelevated still is.

## Bug B: the .NET stubs shadowed impersonation

Next, `SpawnTarget` failed with `ERROR_BAD_IMPERSONATION_LEVEL`: the broker
set no token on its target's thread, and `OpenThreadToken` found none. The
cause was in a different subsystem entirely. Stubs added during the .NET
runtime work (`nt6::clr`) answered `SetThreadToken`, `RevertToSelf` and
`SetKernelObjectSecurity` for 64-bit programs **before** the security
module saw them, so impersonation never happened in 64-bit processes
(commit f724e34).

## Bug C: a process killed while suspended ran anyway

The same commit closed a hole that would have outlived any of these failures. When a broker gives up on
its target it terminates it while it is still suspended. OTW's process went
on to run its code, without the token its broker would have given it.
Now `SystemCalls::starting` reports the termination, and neither runner
runs the process's DLL entry points or its program.

```mermaid
stateDiagram-v2
    direction LR
    Suspended: Created suspended
    Running: Running
    Ended: Ended
    [*] --> Suspended
    Suspended --> Running: ResumeThread (token set by the broker)
    Suspended --> Ended: TerminateProcess (after f724e34)
    Suspended --> Running: TerminateProcess before the fix, ran anyway without the token
    Running --> Ended
```

## Level 9

After those fixes (commit 19886d7), `about:support` on bare metal showed
Content Process Sandbox Level 9, Effective 9, Win32k Lockdown enabled and
GPU sandbox level 2, and Firefox browsed. Content processes run untrusted
with a NULL plus random restricting SID; RDD runs at low integrity; the
utility process is locked down. The issue records a warning for anyone
configuring Firefox: OTW's `otw.js` prefs must not disable
`media.rdd-process` or `media.utility-process`, or Firefox caps itself at
level 7.

## What it teaches

- **A sandbox level is a negotiation.** Firefox decides its effective
  level from what else is running; disabling a "non-essential" process can
  lower your security with no error anywhere.
- **Brokers patch code they assume is there.** Chromium's broker expects
  NTDLL's `Nt*` exports to be the real syscall stubs at stable addresses.
  A reimplementation must provide those bytes and make the `syscall` inside
  them work.
- **Answer information queries in full.** A four-byte answer to a token
  query surfaced as `ERROR_INSUFFICIENT_BUFFER` several layers up, in a
  process launcher.
- **Stubs are dangerous.** A convenience stub for one runtime silently
  disabled impersonation for every 64-bit program; dispatch order between
  subsystems is part of correctness.
- **Termination must win over start-up.** A suspended process that is
  killed must never run, or every "spawn suspended, configure, resume or
  kill" protocol leaks an unconfigured process.
