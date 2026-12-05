---
title: "Services that start with the machine, and stop after the session"
date: 2026-12-06
issue: [143, 144]
tags: [advapi32, boot, processes, shell, testing]
description: "OTW now runs a built-in services.exe at boot that starts every automatic service before anyone logs on, in dependency order. At shutdown the services are left out of the session's end and get SERVICE_CONTROL_SHUTDOWN afterwards. Also: cmd's ERRORLEVEL 740 for a program that needs elevation."
---

OTW's service control manager (see the [previous
post](2026-12-05-a-service-control-manager.md)) could create services and start
them on request: `StartService`, `sc start`. A service created with
`start= auto` was saved and then nothing started it, because OTW had no boot
phase for services. This post covers what Windows does at boot and at
shutdown, how OTW now does the same, and how it was checked on the
bare-metal kernel with a 3.5 KB service written for the purpose.

## What Windows does

At boot, before Winlogon shows the logon screen, `services.exe` reads
`HKLM\SYSTEM\CurrentControlSet\Services` and starts every service whose
`Start` is 2 (`SERVICE_AUTO_START`):

- **Dependencies first.** A service lists services in `DependOnService` and
  load-order groups in `DependOnGroup`. `QueryServiceConfig` returns both in
  one list, with a `+` in front of each group name. A dependency gets
  started even if it is itself a demand-start service. If a dependency is
  missing, the dependent fails with 1075
  (`ERROR_SERVICE_DEPENDENCY_DELETED`). If a dependency fails to start, the
  dependent fails with 1068 (`ERROR_SERVICE_DEPENDENCY_FAIL`). A circle of
  dependencies gives 1059 (`ERROR_CIRCULAR_DEPENDENCY`).
- **Delayed ones last.** A service with `DelayedAutostart` = 1
  (`SERVICE_CONFIG_DELAYED_AUTO_START_INFO`, or `sc config X start=
  delayed-auto`) starts about two minutes after the others.
- **Failures are logged, and boot continues.** A service that cannot start
  produces an event-log entry. The machine still boots and the other
  services still start.

At shutdown the order is the reverse of what one might expect. The
*session* ends first: programs get `WM_QUERYENDSESSION` and
`WM_ENDSESSION` and then end. Services are not part of the session, so they
never receive those messages. Only after the session has ended does the
SCM send `SERVICE_CONTROL_SHUTDOWN` to each running service that accepts it.
The SCM then waits up to `WaitToKillServiceTimeout` (5 s by default) for
them to report `SERVICE_STOPPED`, and after that the processes are ended
anyway.

## How OTW does it

The previous post showed that `StartService` already does all the work of
starting a service: it launches the program as LocalSystem with no parent,
keeps it suspended until its pid is recorded, then waits (restartably) for
`StartServiceCtrlDispatcher`. A boot-time start needs a *caller* for that
code, meaning a process with a launcher and a thread that can wait. Windows
has one, `services.exe`, so OTW now has one too. `C:\WINDOWS\SYSTEM\services.exe`
is a built-in program like `sc.exe`: a stub image whose entry point jumps
to `KERNEL32!OTW_Services`. The bare-metal desktop starts it as LocalSystem
as soon as the shell is ready, before the logon screen, and only if some
service is set to start automatically.

```mermaid
sequenceDiagram
    participant D as Desktop (kernel)
    participant S as services.exe (LocalSystem)
    participant M as SCM state
    participant A as SvcTest.exe
    participant B as cmd.exe (ScQuery)
    D->>S: run at boot, before log-on
    S->>M: plan(): auto services in dependency order
    S->>M: StartService(SvcTest)
    M->>A: start: no parent, hidden, LocalSystem
    A->>M: StartServiceCtrlDispatcher (connect)
    A->>M: SetServiceStatus(RUNNING)
    Note over S: ScQuery depends on SvcTest:<br/>wait for RUNNING first
    S->>M: StartService(ScQuery)
    M->>B: start
    B-->>M: exits without connecting
    M-->>S: 1067, logged; boot goes on
    S-->>D: exit 0
```

The ordering itself is a pure function, `services::boot::plan(services,
group_order)`. It does a depth-first walk from each automatic service,
sorted by `ServiceGroupOrder` group and then by name. The result has two
phases, the normal automatic services and the delayed ones, and every entry
is either `Start { name, needs }` or `Fail { name, error }`. That keeps the
rules testable without starting any process:

```text
Alpha -> Zeta -> Rpc2 (demand start), RpcSs (built in)
plan:   Rpc2, Zeta<Rpc2, Alpha<Zeta, Beta

Lost -> NoSuchService;  NeedsLost -> Lost;  Ping <-> Pong
plan:   Fine, Lost!1075, NeedsLost!1068, Pong!1059, Ping!1068
```

Two decisions come from OTW not being Windows:

- **Windows' own services are "running".** Real services often list
  `RpcSs`, `Tcpip` or `LanmanWorkstation` as dependencies. OTW provides RPC,
  networking and the rest itself, with no registry key for them. If the
  plan treated those names as missing services, every such service would
  fail with 1075. So a short list of Windows' built-in service names counts
  as already satisfied, and only a dependency that is neither in the
  registry nor on that list gets 1075.
- **Drivers are skipped.** A `DependOnService` entry that names a kernel or
  file-system driver is neither started nor waited for, because OTW loads
  no Windows drivers.

When starting the plan, `services.exe` waits for a service to report
`RUNNING` only if some later service depends on it. For the others, the
dispatcher connecting is enough, just as `StartService` returns once the
dispatcher has connected.

### Shutdown

`EndSession` (the code that sends `WM_QUERYENDSESSION`) used to receive
every running program. Since service processes now run at boot, they
would have been asked whether the session may end and then terminated with
the other programs, which is not what happens on Windows. The desktop's
shutdown flow now:

```mermaid
stateDiagram-v2
    [*] --> Asking: power button / Shut down
    Asking --> SessionEnded: programs agree (services left out)
    SessionEnded --> WaitingForServices: SERVICE_CONTROL_SHUTDOWN to services that accept it
    WaitingForServices --> ServicesEnded: all STOPPED, or WaitToKillServiceTimeout (5 s)
    ServicesEnded --> Off: remaining service processes ended
```

Only the system may send `SERVICE_CONTROL_SHUTDOWN`. A program's
`ControlService(…, 5, …)` still gets 1052, as on Windows. The SCM uses a
separate entry point (`send_system_control`) that skips that check.

## Checking it on bare metal

The unit tests drive `boot::run` through a stand-in launcher with eleven
services: dependencies, a group dependency, a delayed one, a missing
program, a missing dependency, and a disabled one. That pins the order and
the error codes. The real check needed a real service, so
`binaries/guests/SVCTEST.EXE` is a 3.5 KB x64 service written in C and
built with clang and lld-link (`scripts/build-service-guest.sh`). It
reports `RUNNING`, accepts STOP and SHUTDOWN, and appends what happens to
`C:\Users\Public\SVCTEST.TXT`.

The VM image was given a `REGISTRY.REG` containing what `sc create SvcTest
binPath= C:\SvcTest\SVCTEST.EXE start= auto` writes. It also had a second
automatic "service" that depends on it: `cmd.exe /c sc query SvcTest >
C:\Users\Public\SCQUERY.TXT`. That one is not a real service, so its start
fails (and is logged), but it runs after SvcTest is up and records what
`sc query` says from inside the machine. The serial log of the boot showed:

```
OTW kernel: services.exe starts 2 automatic services
[services] boot: 2 automatic services to start, 0 delayed
OTW kernel: running C:\SvcTest\SVCTEST.EXE (64-bit, 1 modules, ...)
[services] boot: SvcTest started (process 0x100c)
OTW kernel: process 0x1020 starts alongside 0x1018: sc query SvcTest
[services] boot: ScQuery did not start: error 1067: The process terminated unexpectedly.
OTW kernel: services.exe is done (0)
```

All of this happened 646 ms after the kernel started, while the logon screen
was showing. Then QMP pressed the power button (`system_powerdown`):

```
OTW kernel: ShutDown: asking 0 programs ()
OTW kernel: the session ended: ending 0 programs
[services] shutting down: SERVICE_CONTROL_SHUTDOWN to SvcTest
OTW kernel: services stopped; ending 0 service processes
OTW kernel: shutting down
```

"Asking 0 programs" shows that the service was left out of the session's
end. After the VM was off, the two files on drive C: read `running` and
`shutdown` for SVCTEST.TXT, and this for SCQUERY.TXT:

```
SERVICE_NAME: SvcTest
        TYPE               : 10  WIN32_OWN_PROCESS
        STATE              : 4  RUNNING
                                (STOPPABLE, NOT_PAUSABLE, ACCEPTS_SHUTDOWN)
```

## And a small one in cmd: 740

The bare-metal check for the previous post found another bug. Run from an
unelevated prompt, `maintenanceservice.exe install` (whose manifest asks for
`requireAdministrator`) was correctly refused by `CreateProcess` with 740
(`ERROR_ELEVATION_REQUIRED`). But OTW's cmd printed `The operation failed
(error 740).` and left `ERRORLEVEL` at 9009. That is cmd's code for "not
recognized as an internal or external command", which is wrong here because
the program *was* found. Windows' cmd prints the system message, `The
requested operation requires elevation.`, and leaves 740. The cmd host now
keeps the error code next to the text, using FormatMessage's text where OTW
has it. A program that was found but could not be started sets ERRORLEVEL
to its own code. 9009 is left for commands that really are not found.

## What it teaches

- The session and the machine are different scopes. Services belong to the
  machine. They start before the logon screen and stop after the session
  has ended, and code that ends "all running programs" has to know which
  ones are services.
- Reuse the caller instead of special-casing the boot. Running the existing
  `StartService` path inside a built-in `services.exe` gave the boot phase
  the same launcher, token, suspension and restartable waits on both
  runners, with no second way of starting services.
- An error code carries information that the text alone does not. Batch
  files branch on `ERRORLEVEL`, and 9009 versus 740 decides whether a script
  retries elevated or reports a typo.
