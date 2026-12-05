---
title: "A service control manager for Firefox's maintenance service, and three small calls that only looked like they worked"
date: 2026-12-05
issue: [72, 74]
tags: [advapi32, kernel32, firefox, installer, registry, processes]
description: "Firefox's default install creates the Mozilla Maintenance Service. OTW now has a service control manager that keeps services where Windows does and starts them outside any user's session. Getting Mozilla's service through it turned up an InitializeSecurityDescriptor that wrote nothing, a CreateWellKnownSid table two numbers off, and a SetFilePointer error code that cost the service its log."
---

Firefox's full installer, run silently with its defaults (`Firefox
Setup.exe /S`), installs a Windows service as well as the browser: the
*Mozilla Maintenance Service*, which lets Firefox update itself without a UAC
prompt. On OTW, this part of the install used to fail without saying so.
`maintenanceservice_installer.exe` ran
`maintenanceservice.exe install`, which exited with 1, because OTW had no
service control manager. `OpenSCManagerW` only answered queries and
`CreateServiceW` didn't exist at all. The NSIS script still wrote the
service's `Uninstall` key, so Settings' Apps page listed a "Mozilla
Maintenance Service" that wasn't installed. Our real-installer test had
avoided the problem by passing `/MaintenanceService=false`.

This post covers how OTW now runs services, and the three small bugs
that Mozilla's installer found once the big piece was in place.

## What Windows does, and what OTW copies

On Windows, the service control manager is `services.exe`. A service is a
registry key under `HKLM\SYSTEM\CurrentControlSet\Services\<name>`. The key
holds `Type`, `Start`, `ErrorControl`, `ImagePath`, `DisplayName`,
`ObjectName` (the account), `Description` and, in `Security\Security`, a
self-relative security descriptor. `CreateService` writes that key;
`DeleteService` only marks it, and the key goes away once the service has
stopped and the last handle to it is closed.

Starting a service is a handshake between three parties:

```mermaid
sequenceDiagram
    participant C as Caller (sc.exe, an installer)
    participant S as Service control manager
    participant P as Service process
    participant M as ServiceMain thread
    C->>S: StartService(service, args)
    S->>P: start ImagePath: LocalSystem, no parent, no console, hidden (suspended)
    S->>S: record pid, state START_PENDING
    S->>P: resume
    P->>S: StartServiceCtrlDispatcher(table): connect
    S-->>C: StartService returns TRUE
    P->>M: CreateThread(ServiceMain, argc, argv)
    M->>S: RegisterServiceCtrlHandlerEx(name, handler)
    M->>S: SetServiceStatus(RUNNING, accepts STOP)
    C->>S: ControlService(STOP)
    S->>P: queue the control
    P->>P: dispatcher calls handler(STOP)
    P->>S: SetServiceStatus(STOPPED)
    S-->>C: ControlService returns, status STOPPED
    P->>S: dispatcher returns once all services stopped
```

`StartService` doesn't wait for the service to report RUNNING. It waits for
the program's main thread to call `StartServiceCtrlDispatcher`. If that
doesn't happen within 30 seconds, the error is 1053
(`ERROR_SERVICE_REQUEST_TIMEOUT`). If the process ends first, the error is
1067 (`ERROR_PROCESS_ABORTED`). A program started any other way gets 1063
(`ERROR_FAILED_SERVICE_CONTROLLER_CONNECT`) from the dispatcher, which is
how a service executable can tell it was double-clicked.

OTW does the same, with these choices:

- **Outside any user's session.** A service process has no parent. It isn't
  the caller's child, it isn't in the caller's jobs, and it keeps running
  after the caller exits. It has no console and no window on the desktop,
  and it runs as LocalSystem: a token for `S-1-5-18` that, as on Windows, is
  a member of Administrators, at system integrity. Its working folder is
  `C:\WINDOWS\SYSTEM`.
- **One mechanism on both runners.** The SCM starts the program through the
  same launcher `CreateProcess` uses. On bare metal that is a kernel task;
  in the headless test runner it is a host thread. Only a `service` flag in
  the launch options differs: it gives the process no parent, and the
  creation flags (`DETACHED_PROCESS | CREATE_NO_WINDOW`) keep it off the
  caller's console.
- **Suspended until it's on the books.** The process starts suspended, its
  pid is recorded against the service, and only then is it resumed.
  Otherwise a fast service could call `StartServiceCtrlDispatcher` before
  the SCM knows which process belongs to which service.
- **ServiceMain gets two arguments.** A thread start routine takes one
  parameter, but `ServiceMain(argc, argv)` needs two. The dispatcher starts
  the thread at a small KERNEL32 trampoline, `OTW_ServiceMainStart`, which
  resumes it at `ServiceMain` with argc and argv in the right places (the
  stack on x86, RCX/RDX on x64, X0/X1 on ARM64).
- **Waits that can be interrupted.** `StartService`, `ControlService` and the
  dispatcher's loop all wait without holding the CPU. On bare metal they are
  restartable subsystem calls that give up the CPU and are made again later,
  like the other waits in OTW.
- **Access checks are real.** The SCM itself grants `AU: CCLCRPRC` and full
  access to Administrators and SYSTEM. A new service gets Windows' default
  DACL (SYSTEM may start and stop it, Administrators may do everything,
  INTERACTIVE and SERVICE users may query it). An unelevated administrator
  gets error 5 from `CreateService`, as on Windows.

Services marked `SERVICE_AUTO_START` are kept but not yet started at boot.
OTW has no boot-time service phase.

There is a built-in `sc.exe` too (`query`, `queryex`, `qc`, `start`,
`stop`, `create`, `config`, `description`, `delete`), with Windows'
`name= value` syntax and its output format, such as
`[SC] OpenService FAILED 1060:`.

## What Mozilla's installer asked for

With `OTW_TRACE_SERVICES=1`, the service's own installer showed exactly what
it calls:

```
[services] process 0x1018: OpenSCManagerW[0, 0, f003f]
[services] process 0x1018: OpenServiceW[3f5, 43811a, f01ff]
[services] process 0x1018: CreateServiceW[3f5, 43811a, 4381dc, f01ff, 10, 3, 1, 1ff760, ...]
[services] process 0x1018: QueryServiceObjectSecurity[3f6, 4, 1ff5f8, 0, 1ff5f4]
[services] process 0x1018: QueryServiceObjectSecurity[3f6, 4, 802fc0, 70, 1ff5f4]
[services] process 0x1018: ChangeServiceConfig2W[3f6, 1, 1ff438]
[services] process 0x1018: CloseServiceHandle[3f6]
```

These are an own-process service (0x10) started on demand (3). The
`QueryServiceObjectSecurity` pair is the usual size-then-data pattern: the
first call fails with `ERROR_INSUFFICIENT_BUFFER` and says 0x70 bytes. After
that, Mozilla adds an entry to the DACL so that ordinary users may start the
service; that is how Firefox, running unelevated, gets its updates applied.
But in this trace no `SetServiceObjectSecurity` follows the query, and the
Firefox test's check that a standard user may start the service failed.

### Bug 1: CreateWellKnownSid, two numbers off

Turning on the API trace for the security calls in between showed where it
stopped:

```
api ADVAPI32.dll!CreateWellKnownSid args=[0000001b, 00000000, 00803030, 001ff5dc]
ret ADVAPI32.dll!CreateWellKnownSid = 0x1
api ADVAPI32.dll!CreateWellKnownSid args=[0000000b, 00000000, 00803080, 001ff5dc]
ret ADVAPI32.dll!CreateWellKnownSid = 0x0
```

0x1B is `WinBuiltinUsersSid`, and it worked. 0x0B is `WinInteractiveSid`,
and it failed. OTW's table mapped 13 to INTERACTIVE, but in
`WELL_KNOWN_SID_TYPE` 13 is `WinAnonymousSid`. The same table mapped 66 to
the Medium label, but 66 is `WinLowLabelSid`. Medium is 67, which Firefox
itself asks for elsewhere in the same run (`args=[00000043, ...] = 0x0`).
Whoever wrote the table had counted from a different list. The fix is a
table that follows `winnt.h`, with a test that pins the numbers.

### Bug 2: a TRUE that wrote nothing

With the SID fixed, `SetServiceObjectSecurity` was called and succeeded. But
the stored DACL was still the default one, with no `Users` entry:

```
users may not start it: [Ace { mask: 201fd, sid: S-1-5-18 },
  Ace { mask: f01ff, sid: S-1-5-32-544 }, Ace { mask: 2018d, sid: S-1-5-4 },
  Ace { mask: 2018d, sid: S-1-5-6 }]
```

The program builds the new descriptor the textbook way:

```c
SECURITY_DESCRIPTOR sd;
InitializeSecurityDescriptor(&sd, SECURITY_DESCRIPTOR_REVISION);
SetSecurityDescriptorDacl(&sd, TRUE, newAcl, FALSE);
SetServiceObjectSecurity(service, DACL_SECURITY_INFORMATION, &sd);
```

In OTW, `InitializeSecurityDescriptor` and `SetSecurityDescriptorDacl` were
one-line stubs from the Windows 9x days. They returned TRUE and wrote
nothing. So `sd` was whatever was on the stack, and
`SetServiceObjectSecurity` read a descriptor that had never been built.
Most programs that call these functions pass the descriptor to
`CreateEvent` or `CreateFile`, which in OTW ignore it, so the stubs had
never mattered. The service manager is the first part of OTW that reads a
program's descriptor back.

A unit test that makes Mozilla's calls one by one in a 32-bit process
reproduced it right away: `SetServiceObjectSecurity` failed with 1338
(`ERROR_INVALID_SECURITY_DESCR`), because the zero-filled test memory had no
revision byte. The fix writes the absolute descriptor as Windows lays it
out:

| offset (x86 / x64) | field |
|---|---|
| 0 | Revision = 1, Sbz1 |
| 2 | Control (`SE_DACL_PRESENT` 0x4, `SE_DACL_DEFAULTED` 0x8, `SE_OWNER_DEFAULTED` 0x1, ...) |
| 4 / 8 | Owner pointer |
| 8 / 16 | Group pointer |
| 12 / 24 | SACL pointer |
| 16 / 32 | DACL pointer |

`SetSecurityDescriptorOwner` and `SetSecurityDescriptorGroup` had the same
problem and were fixed too.

### Bug 3: an empty log, and the CRT's Ctrl+Z check

Once the service started, it reported STOPPED with exit code 1
(`ERROR_INVALID_FUNCTION`). Windows reports the same thing for this
service when you start it by hand with no command ("terminated with the
following error: Incorrect function"). But `maintenanceservice.log`,
which should have said a warning that there were not enough command line arguments, was empty.
So was the install log. The file trace showed the file being created and
then nothing written to it:

```
[file] CreateFile "C:\Program Files\Mozilla Maintenance Service\logs\maintenanceservice.log" access 0xc0000000 disposition 2
api KERNEL32.dll!GetFileType args=[00700202]                      = 0x1
api KERNEL32.dll!SetFilePointerEx args=[00700202, ffffffff, ffffffff, 5010f520, 2] = 0x0
api KERNEL32.dll!CloseHandle args=[00700202]                      = 0x1
```

The program had called `fopen` and gotten NULL. When the CRT opens a file
in *text* mode for reading *and* writing, it seeks to one byte before the
end to look for a trailing Ctrl+Z, the old DOS end-of-file mark that text
mode drops. On an empty file that seek fails, and the UCRT allows exactly
one way to fail: `_doserrno == ERROR_NEGATIVE_SEEK` (131) means "the file
is empty, go on". Any other error closes the handle and fails the `fopen`.
OTW's `SetFilePointer` failed with 6 (`ERROR_INVALID_HANDLE`) for every
error, so every text-mode `"w+"`/`"a+"` open of an empty file failed.
That's a quiet failure for any program, not only this service. Now a seek
before the start of a file fails with 131, a seek that works sets
`NO_ERROR` (which callers need to tell a real position of `0xFFFFFFFF`
apart from failure), and `SetFilePointerEx` uses that rule as well.

A fourth, smaller gap: `PathQuoteSpacesW`, which the service uses to quote
`C:\Program Files\Mozilla Maintenance Service\maintenanceservice.exe` for
its `ImagePath`, was a stub that returned 0. Our stub tracker reported it at
the end of the process
(`[stub] SHLWAPI.dll!PathQuoteSpacesW returns 0x0`).

### On bare metal: GENERIC_READ is not a service right

The headless test passed at this point. In a VM, I created the first
account, ran `maintenanceservice.exe install` from the Run dialog (it asks
for elevation; the consent prompt said yes), and then, as the same
administrator unelevated, ran sc from a Command Prompt:

```
C:\WINDOWS\SYSTEM>sc qc MozillaMaintenance
[SC] OpenService FAILED 5:

Access is denied.
```

`sc start` and `sc query` failed the same way. The service existed (1060
would have meant it didn't), and the user should have been allowed to start
it. The headless test checked only `SERVICE_START`, which passed. `sc qc`
needs `SERVICE_QUERY_CONFIG`, and `sc start` opens the service for
`SERVICE_START | SERVICE_QUERY_STATUS`.

Mozilla's entries grant `SERVICE_START | SERVICE_STOP | GENERIC_READ`.
`GENERIC_READ` (0x80000000) isn't a right an access check can match. Each
object type maps it to specific rights, and for a service it means
`READ_CONTROL | QUERY_CONFIG | QUERY_STATUS | INTERROGATE |
ENUMERATE_DEPENDENTS`. Windows' SCM applies that mapping when it stores the
descriptor a program sets, through `RtlSetSecurityObject` with the
service generic mapping. OTW stored the masks as given. Because the call
uses `SET_ACCESS`, the INTERACTIVE entry was also *replaced*, so it lost the
query rights the default DACL had given it. Users could start the service
and nothing else.

`SetServiceObjectSecurity` now maps generic rights in the new DACL's entries
before storing it. The call-by-call unit test now runs with 4- and 8-byte
pointers, and it checks query rights for a standard user and for an
unelevated administrator, not only start.

In the same VM, rebuilt, the unelevated administrator's `sc qc` printed the
configuration (`SERVICE_START_NAME : LocalSystem`), `sc start` launched
`maintenanceservice.exe` (the kernel log shows it running for about a second
with three threads), and `sc query` showed it `STOPPED` with
`WIN32_EXIT_CODE : 1`, the same as on Windows for a service started with no
command.

## The result

Firefox's default silent install now creates `MozillaMaintenance` with the
right `ImagePath`, `Type` 0x10, `Start` 3, display name and description, and
with a DACL that lets users start it. `sc start MozillaMaintenance` starts
`maintenanceservice.exe` as LocalSystem. Its dispatcher connects, and its
`ServiceMain` runs, reports itself running, finds no command to carry out,
logs that and stops, just as on Windows when the service is started with no
arguments. The two logs now read:

```
maintenanceservice-install.log:
  Installing service...
  User access was set successfully on the service.
  The service description was updated successfully.
  The service was installed successfully
maintenanceservice.log:
  *** Warning: Not enough command line arguments to execute a service command***
```

The real-installer test (`tests/firefox_setup_service.rs`)
checks all of this, then runs Firefox's uninstaller and waits for the
service to be deleted.

## What it teaches

- **A stub that returns success is a promise.** `InitializeSecurityDescriptor`
  returning TRUE told the program its memory held a descriptor. As long as
  nothing read it back, the broken promise was invisible. The first consumer
  turned it into a wrong answer, not a crash, which is the hardest kind of
  failure to trace. Stubs that touch out-parameters should either fill them
  in or fail.
- **Enum tables need tests against the header.** Two wrong entries out of a
  dozen in `CreateWellKnownSid` survived because no program had asked for
  those values yet. A test that names the `winnt.h` values costs a few lines.
- **Error codes are part of the API.** The CRT tells "empty file" apart from
  "broken handle" only by `GetLastError()`. A failure with the wrong code is
  still a wrong answer.
- **Trace the boundary, then replay it in a unit test.** The real installer
  took a few seconds per run. The call-by-call replay in a unit test took
  milliseconds, failed in a clearer way, and now guards the fix.
