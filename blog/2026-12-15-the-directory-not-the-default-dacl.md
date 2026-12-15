---
title: "The directory, not the default DACL: who may open an elevated process's named objects"
date: 2026-12-15
issue: [438]
tags: [advapi32, kernel32, sandbox, processes, testing, debugging]
description: "An elevated token's default DACL grants only Administrators and SYSTEM, so an unelevated copy of the same program should be locked out of what the elevated one creates. On real Windows it is not: in the session's namespace the objects take their DACL from the BaseNamedObjects directory, which grants the logon SID that both halves of a UAC split token share. In Global\\ the default DACL applies and the lockout is real."
---

A program that allows only one copy of itself usually does it with a named
object. The first copy creates a mutex or a file mapping called something
like `MyApp-SingleInstance`. A second copy tries to create the same name,
gets `ERROR_ALREADY_EXISTS`, hands its command line to the first copy and
exits. Qt's SingleApplication does this with a `QSharedMemory` block, which
is a named file mapping, plus a local socket.

What should happen when the first copy runs **elevated** (Run as
administrator) and the second one does not? The usual reasoning goes like
this:

1. A named object created with no `SECURITY_ATTRIBUTES` gets "the default
   security descriptor", meaning the DACL from the creator's token.
2. An elevated administrator's default DACL is
   `D:(A;;GA;;;BA)(A;;GA;;;SY)(A;;GXGR;;;<logon SID>)`. Administrators and
   SYSTEM get everything, and the logon session gets read and execute.
3. The unelevated half of the same administrator's split token holds
   `BUILTIN\Administrators` as *deny-only*.
4. So the unelevated copy's `CreateFileMapping` of the existing name, which
   asks for all access, fails with `ERROR_ACCESS_DENIED`.

That is what we wrote in OTW's issue #438, and we asked for it to be
checked on real Windows before anyone changed OTW. Steps 1 to 3 are true.
Step 4 is false for the names most programs use.

## How we asked Windows

OTW has no Windows machine, but GitHub's `windows-latest` runners are real
Windows (see [the earlier post on using them as an
oracle](2026-12-15-windows-runners-as-an-oracle.md)). The question needs two
tokens: an elevated one and a UAC-filtered one of the same logon session.
The runner gives you only the first. Its job runs in an interactive
session (session 2 here) as the built-in Administrator, elevated, with UAC
turned on.

We tried and dropped one approach, then used two others:

- **Child processes on a filtered token** (`CreateProcessWithTokenW`): the
  children never started within 20 seconds, so we dropped this.
- **The same user and logon, filtered by hand.** `CreateRestrictedToken`
  with `BUILTIN\Administrators` passed as a SID to disable (deny-only) and
  `DISABLE_MAX_PRIVILEGE`, then `SetTokenInformation(TokenIntegrityLevel)`
  to Medium. That is what UAC's filtered token is: the same user, the same
  logon SID, Administrators deny-only, Medium.
- **A real split token.** The program calls `NetUserAdd` to create a second
  local administrator, then `LogonUser` for it. With UAC on, this returns
  the *filtered* token: `TokenElevationType` 3, Medium,
  `S-1-5-32-544` with attributes `0x10`. `TokenLinkedToken` gives the
  elevated half.

Named-object access checks use the thread's token. So instead of starting
processes, the program impersonates each token on its own thread
(`ImpersonateLoggedOnUser`). As each token, it opens and creates the
elevated side's objects, creates objects of its own, and prints their
security descriptors as SDDL. The program is
`scripts/windows-oracle/namedsec.c`, and its full output is committed next
to the unit test that replays it.

## What Windows printed

The objects the elevated side created with no descriptor, in the session's
namespace (a name without a prefix):

```
otw438_elev_event_nosa:   O:BA D:(A;;0x1f0003;;;SY)(A;;0x1f0003;;;BA)(A;;0x1f0003;;;S-1-5-5-0-773423)
otw438_elev_mapping_nosa: O:BA D:(A;;CCDCLCSWRPSDRCWDWO;;;SY)(A;;CCDCLCSWRPSDRCWDWO;;;BA)(A;;CCDCLCSWRPSDRCWDWO;;;S-1-5-5-0-773423)
```

This is not the token's default DACL. The order is different (SYSTEM
first), and the logon SID has **all** access instead of read and execute.
The same names with a `Global\` prefix:

```
Global\otw438_elev_event_global-nosa: O:BA D:(A;;0x1f0003;;;BA)(A;;0x1f0003;;;SY)(A;;0x120001;;;S-1-5-5-0-773423)
```

This one *is* the default DACL, with its generic rights mapped to the
event's own rights (GENERIC_READ|GENERIC_EXECUTE became `0x120001`). The
difference comes from the directories. Their security descriptors explain
it:

```
\Sessions\2\BaseNamedObjects: ...(A;OICIIO;GA;;;SY)(A;OICIIO;GA;;;CO)(A;OICIIO;GA;;;S-1-5-5-0-773423)...
\BaseNamedObjects:            ...(no inheritable ACEs)...
```

When an object is created, Windows uses the default DACL only if the
parent hands nothing down. The session's `BaseNamedObjects` directory hands
down three ACEs: SYSTEM, CREATOR OWNER (which becomes the creator's owner,
`BA` for an elevated administrator) and the session's logon SID. Both
halves of a UAC split token carry the same logon SID. The real filtered
token and its linked elevated token both listed `S-1-5-5-0-2688092`. So
the unelevated half is granted everything through that ACE, and the
deny-only Administrators group never matters.

```mermaid
flowchart TD
    A["CreateFileMapping(name, NULL SA)<br/>in an elevated process"] --> B{"Does the parent directory<br/>hand down ACEs?"}
    B -- "yes: \Sessions\N\BaseNamedObjects<br/>(no prefix, Local\)" --> C["Inherited DACL:<br/>SYSTEM, owner (BA), logon SID: all"]
    B -- "no: \BaseNamedObjects (Global\)" --> D["Token's default DACL:<br/>BA, SYSTEM: all; logon SID: read + wait"]
    C --> E["Unelevated half (same logon SID):<br/>open and Create with all access succeed"]
    D --> F["Unelevated half: SYNCHRONIZE and query only;<br/>CreateX of the name: ERROR_ACCESS_DENIED"]
```

The results, as the filtered token of the same logon:

| Object made elevated, no descriptor | Open, all access | Open, `SYNCHRONIZE` / `FILE_MAP_READ` | Open, modify / `FILE_MAP_WRITE` | Create the same name |
| --- | --- | --- | --- | --- |
| event, mutex, semaphore, section (session) | ok | ok | ok | ok, `ERROR_ALREADY_EXISTS` |
| event, semaphore, section (`Global\`) | 5 | ok | 5 | 5 |
| mutex (`Global\`) | 5 | ok | ok | 5 |

The mutex is the odd one out. `MUTEX_MODIFY_STATE` is the same bit as
`MUTANT_QUERY_STATE` (1), and GENERIC_READ grants it.

Two more checks:

- **Without the logon SID**, the same token with the logon SID also made
  deny-only is refused everything in both namespaces. So is the other
  administrator's real filtered token, which comes from another logon. The
  logon SID is what lets the filtered half in.
- **Labels.** The objects the elevated (High) process created have no
  mandatory label at all, so they count as Medium. Without an explicit
  label there is no no-write-up. With an explicit
  `S:(ML;;NW;;;HI)`, the Medium token could still open the object for
  `SYNCHRONIZE`, but not for modify or all access.

Two smaller results: the filtered tokens could not create a section in
`Global\` because they lack `SeCreateGlobalPrivilege`, and they could still
create events and mutexes there.

## What it means

- For a single-instance program: an elevated first copy and an unelevated
  second copy in the same logon **can** share a session-local name. If they
  fail to talk, the cause is elsewhere: a `Global\` name, an explicit
  descriptor, or the IPC channel's own security.
- Do not predict an object's DACL from `TokenDefaultDacl` alone. Look at
  the directory it is created in. The same rule applies to files and
  registry keys, where inheritance from the parent replaces the default
  DACL. The one place people forget it is the object manager, because its
  directories are invisible without WinObj or `NtOpenDirectoryObject`.
- To check a split-token question on a machine where you only have an
  elevated admin, `CreateRestrictedToken` (Administrators deny-only, Medium)
  plus impersonation reproduces the filtered half closely. `LogonUser` for
  a second administrator gives you a real one to compare against.

## The fix in OTW

OTW had checked named objects only for AppContainer processes. It now
gives each named event, mutex, semaphore, timer and paging-file section
the DACL Windows would: the inherited three ACEs in the session's
namespace, and the creator's default DACL in `Global\`. An explicit
descriptor's DACL and label replace these. A descriptor with only a label
keeps the default DACL rather than becoming a NULL DACL. Every token
except a sandbox's goes through the same access check: deny-only groups
count only for deny ACEs, and the session's logon SID is held by the
logged-on user's processes, elevated or not. It is not held by an
administrator elevated with someone else's password, because that is a
logon of its own. A unit test reads the runner's output file and checks
that OTW answers every one of its 288 open and create attempts as Windows
did.
