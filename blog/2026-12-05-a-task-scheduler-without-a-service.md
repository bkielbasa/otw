---
title: "A Task Scheduler without a service: ITaskService, task XML on drive C: and runs from the session"
date: 2026-12-05
issue: [73]
tags: [firefox, installer, scheduling, shell, testing]
description: "Firefox's installer registers a daily \"Default Browser Agent\" task through ITaskService and got REGDB_E_CLASSNOTREG on OTW. OTW now serves CLSID_TaskScheduler in-process, keeps tasks as Windows does (UTF-16 XML files under C:\\Windows\\System32\\Tasks), and runs them from the desktop session at their time and at logon."
---

Firefox's full installer ends by running its *default browser agent*:
`default-browser-agent.exe register-task 308046B0AF4A39CB`. The agent is a
small proxy; it starts `firefox.exe --backgroundtask defaultagent
register-task 308046B0AF4A39CB`, and that background task asks the Windows
Task Scheduler for a daily task that reports which browser is the default.
On OTW it ended with exit code 3, and Firefox's own event log said why:

```
0x80040154 in mozilla::default_agent::RemoveTasks
0x80040154 in mozilla::default_agent::RegisterTask
```

`0x80040154` is `REGDB_E_CLASSNOTREG`: `CoCreateInstance(CLSID_TaskScheduler,
..., IID_ITaskService, ...)` found no class. The installer shrugs and goes
on, so nothing visible broke, but no task was registered, and the
uninstaller's `default-browser-agent.exe uninstall` had nothing to remove.

## What Firefox asks of the Task Scheduler

The calls are in Firefox's `toolkit/mozapps/defaultagent/ScheduledTask.cpp`
and `ScheduledTaskRemove.cpp`. With the class in place, OTW's COM trace
(`OTW_TRACE_COM=1`) of the real `firefox.exe` shows the same sequence:

```
[taskschd] Service.Connect
[taskschd] Service.GetFolder              "\Mozilla"  -> not found (RemoveTasks: nothing to do)
[taskschd] Service.Connect
[taskschd] Service.GetFolder              "\"
[taskschd] Folder.GetFolder               "Mozilla"   -> not found
[taskschd] Folder.CreateFolder            "Mozilla"
[taskschd] Service.NewTask
[taskschd] Definition.get_RegistrationInfo
[taskschd] RegInfo.put_Description
[taskschd] Definition.get_Settings
[taskschd] Settings.put_DisallowStartIfOnBatteries
[taskschd] Settings.put_MultipleInstances
[taskschd] Settings.put_StartWhenAvailable
[taskschd] Settings.put_StopIfGoingOnBatteries
[taskschd] Settings.put_ExecutionTimeLimit  "PT12H5M"
[taskschd] RegInfo.put_Author               "Mozilla"
[taskschd] Triggers.Create                  TASK_TRIGGER_DAILY
[taskschd] Trigger(2).QueryInterface        IID_IDailyTrigger
[taskschd] Trigger(2).put_StartBoundary     now - 1 minute, UTC
[taskschd] Trigger(2).put_DaysInterval      1
[taskschd] Actions.Create                   TASK_ACTION_EXEC
[taskschd] Exec.QueryInterface              IID_IExecAction
[taskschd] Exec.put_Path / put_Arguments    default-browser-agent.exe do-task "<AUMID>"
[taskschd] Folder.RegisterTaskDefinition    TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN
```

and the uninstaller's run is the other half: `GetFolder("\Mozilla")`,
`GetTasks(TASK_ENUM_HIDDEN)`, `get_Count`, `get_Item(VARIANT i)`,
`get_Name`, `DeleteTask`, then `DeleteFolder("Mozilla")` on the root once
no other installation's task is left.

```mermaid
sequenceDiagram
    participant NSIS as Firefox Setup (NSIS, 32-bit)
    participant Agent as default-browser-agent.exe
    participant FF as firefox.exe --backgroundtask
    participant TS as OTW taskschd (in-process COM)
    participant C as C:\Windows\System32\Tasks
    participant Shell as OTW session (shell)
    NSIS->>Agent: register-task 308046B0AF4A39CB
    Agent->>FF: defaultagent register-task ...
    FF->>TS: CoCreateInstance(CLSID_TaskScheduler)
    FF->>TS: Connect, GetFolder, CreateFolder("Mozilla")
    FF->>TS: NewTask, settings, daily trigger, Exec action
    FF->>TS: RegisterTaskDefinition(name, def, CREATE_OR_UPDATE)
    TS->>C: write Mozilla\Firefox Default Browser Agent 308046B0AF4A39CB (UTF-16 XML)
    Note over Shell,C: later, every step of the desktop
    Shell->>C: read tasks, due? (daily start + n days, logon, Run)
    Shell->>Agent: start "do-task <AUMID>" as the logged-on user
```

## No service, so the objects are the scheduler

On Windows, TASKSCHD.DLL's objects are proxies: `RegisterTaskDefinition`
sends the definition to the Schedule service (in svchost), which writes
the XML file and the `TaskCache` registry keys and later starts the task.
OTW has no service process for this, and does not need one: the
definition is built in the calling program and only has to end up in a
place where something will look at it later. So OTW serves the class
in-process, the way it already serves `IApplicationAssociationRegistration`
and WinRT's UISettings: each object is one interface pointer whose vtable
is a row of OTW's own entry points (`TS_Folder_RegisterTaskDefinition`,
...). The objects hold Rust data: a `TaskDef` is a set of properties per
part (registration info, settings, principal, triggers, actions), each
kept as the text task XML would hold (`true`, `PT12H5M`, `IgnoreNew`), so
`put_MultipleInstances(2)` and `<MultipleInstancesPolicy>IgnoreNew</...>`
are the same thing and a property not set reads as Windows' default
(`ExecutionTimeLimit` `PT72H`, `DisallowStartIfOnBatteries` true).

The store is what Windows has on disk: one file per task under
`C:\Windows\System32\Tasks`, one folder per task folder, UTF-16 with a
byte order mark. When a task was registered and last ran is kept under
`HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache\Tree\<path>`.

Two details from the real program mattered:

- **`CreateFolder` on an existing folder** returns
  `HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS)` and *does not write the out
  pointer*. Firefox's comment says this was "verified in a debugger", and
  it calls `GetFolder` again in that case, so the out pointer must be left
  alone.
- **VARIANTs by value.** `Connect` takes four VARIANTs, `RegisterTaskDefinition`
  three, the collections' `get_Item` one. A 64-bit caller passes a pointer
  to each (anything over 8 bytes goes by reference in the x64 convention);
  a 32-bit `stdcall` caller pushes all 16 bytes, so `Connect` pops 17 stack
  slots and `RegisterTaskDefinition` 18. The method table carries each
  method's parameter shape (`"pppVVpVp"`), from which both the 32-bit pop
  count and where each argument sits are worked out.

| Method | x64 arguments | x86 stack slots popped |
|---|---|---|
| `ITaskService::Connect(VARIANT x4)` | 5 | 17 |
| `ITaskFolder::CreateFolder(BSTR, VARIANT, ITaskFolder**)` | 4 | 7 |
| `ITaskFolder::RegisterTaskDefinition(...)` | 9 | 18 |
| `IRegisteredTaskCollection::get_Item(VARIANT, IRegisteredTask**)` | 3 | 6 |

The vtable order comes from `taskschd.h`; a unit test pins the slots
Firefox uses (`ITaskSettings` slot 22 is `put_StartWhenAvailable`,
`IDailyTrigger` slot 21 `put_DaysInterval`, ...), because one slot off
means a different property silently changes.

## Running tasks: the session is the service

What starts a task is OTW's desktop. The shell already takes the programs
a user asks for (`take_launch`) and the kernel starts each as a process of
its own; scheduled runs go into the same queue. Each step the shell tells
the runner who is logged on, and the runner works out:

- **logon triggers**: when a user logs on (or the session's user changes),
  every task whose logon trigger names that user (or nobody) is queued for
  now plus its `Delay`;
- **time, daily and weekly triggers**: the latest scheduled time at or
  before now (`StartBoundary + k * DaysInterval days`, the week's days of
  every `WeeksInterval`-th week, then the `Repetition` interval) must be
  later than when the task last ran, or was registered;
- **`IRegisteredTask::Run`** and registration triggers ask for a run now.

```mermaid
stateDiagram-v2
    [*] --> Registered: RegisterTaskDefinition (Registered = now)
    Registered --> Waiting
    Waiting --> Due: latest scheduled time > max(Registered, LastRun)
    Due --> Started: user logged on and the principal matches
    Due --> Waiting: missed by more than 2 min and not StartWhenAvailable
    Started --> Waiting: LastRun = now
    Waiting --> Started: user logs on (logon trigger, after its Delay)
```

"Registered" matters because of what Firefox does with the start
boundary: it sets it to *now minus one minute*, "to avoid winning a
potential race with the scheduler that might have it start the task
immediately". A naive "the latest occurrence is in the past and the task
never ran" check would run it at once, which is exactly what Firefox
works around; so the registration time counts as a run.
`StartWhenAvailable` (Firefox sets it) makes up a run missed while the
machine was off or nobody was logged on; without it a run more than two
minutes late is skipped, as Windows skips it.

The principal decides whose session a task runs in. Firefox registers
with `TASK_LOGON_INTERACTIVE_TOKEN` and no user, so the task gets the
registering user's SID and runs only while that user is logged on, as that
user. Tasks for SYSTEM or a service account run as whoever is logged on,
unelevated: OTW has no session for services.

## Checked against the real thing

- `tests/firefox_tasks.rs` runs Firefox's own `default-browser-agent.exe
  register-task` in the headless runner: the file
  `C:\Windows\System32\Tasks\Mozilla\Firefox Default Browser Agent 308046B0AF4A39CB`
  appears with a `CalendarTrigger`/`ScheduleByDay` and the agent as its
  command; `default-browser-agent.exe uninstall` removes it and the
  `Mozilla` folder. A second test does the same through the full
  installer and its uninstaller.
- On bare metal (OTW's own kernel in QEMU), a task file put on drive C:
  by hand, `\OTW\Register the agent at logon` (a `LogonTrigger` with a
  20-second `Delay`, running `default-browser-agent.exe register-task
  308046B0AF4A39CB`), ran when the first account logged on. The serial
  log:

  ```
  [tasks] \OTW\Register the agent at logon runs C:\Program Files\Mozilla Firefox\default-browser-agent.exe register-task 308046B0AF4A39CB
  OTW kernel: asked to run C:\Program Files\Mozilla Firefox\default-browser-agent.exe
  OTW kernel: process 0x100c starts alongside 0x1004: "C:\Program Files\Mozilla Firefox\firefox.exe" --backgroundtask defaultagent register-task 308046B0AF4A39CB
  OTW kernel: C:\Program Files\Mozilla Firefox\firefox.exe ran 1468 ms, 7613 system calls, 26 threads
  OTW kernel: default-browser-agent.exe exited with 0
  ```

  and, read back from the disk image afterwards (mtools on the OTW-C
  partition), `\Windows\System32\Tasks\Mozilla\Firefox Default Browser Agent 308046B0AF4A39CB`,
  3528 bytes of UTF-16, with Firefox's localized description, a daily
  `CalendarTrigger` starting a minute before it was written, and the new
  account's SID as the principal: one scheduled task registering another.
- Unit tests (no Firefox): Firefox's exact call sequence from both a
  64-bit and a 32-bit caller, the XML round trip, the store, the trigger
  arithmetic and the runner.

## What it teaches

A COM API whose real implementation is "a proxy to a service" can often
be served in-process when the service's only lasting effect is state on
disk; the service's other half, acting on that state over time, belongs
to whatever in the OS already starts programs for the user. And when a
program comments that it works around a race with the scheduler, the
emulated scheduler had better have the race's other side right.
