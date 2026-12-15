---
title: "What an AppContainer sees of a DACL: NULL DACLs that lock it out, and a deny entry that binds nothing"
date: 2026-12-15
issue: [447]
tags: [sandbox, advapi32, processes, testing]
description: "Real AppContainer processes on a Windows CI runner, opening named pipes with chosen descriptors: a NULL DACL grants them nothing, an entry denying their package took nothing when ALL APPLICATION PACKAGES was granted after it, an unlabelled object is not Medium to them, and their LOCAL\\ pipes live in a directory nobody else finds by that name."
---

If you write a sandbox broker for Windows, or a layer that reimplements
Windows security, you need a model of how the kernel checks an
AppContainer (lowbox) token against a DACL. The usual summary is "two
passes": one as the token's user and groups, one as its package SID, its
capability SIDs and the `ALL APPLICATION PACKAGES` group, and access is what
both grant. That summary is right, but it leaves out details that decide
whether a broker's grant or denial works. We needed them for named pipes
in OTW, an OS that runs Windows programs. Firefox's and Chromium's
sandboxes start AppContainer processes, and those processes meet the
broker's pipes. So we asked real Windows instead of guessing.

## The experiment

GitHub's `windows-latest` runner has a real Windows (build 26100). It runs
an interactive session as an elevated administrator. A small C program
(`scripts/windows-oracle/namedsec.c appcontainer`) does the following:

1. It creates an AppContainer profile (`CreateAppContainerProfile`) and
   derives a capability's SID (`DeriveCapabilitySidsFromName`; it is
   exported by `kernelbase.dll`, and `kernel32.lib` has no import for it).
2. It makes thirteen named pipes, each with a different security
   descriptor.
3. It copies itself to a folder that `ALL APPLICATION PACKAGES` and `ALL
   RESTRICTED APPLICATION PACKAGES` may read, and starts the copies as real
   AppContainer processes. It uses `CreateProcessAsUser` with
   `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES`, as Firefox's and
   Chromium's brokers do. The base token is a UAC-filtered Medium copy of
   its own, which needs no privilege because it is filtered from the
   caller's token, or the elevated token itself. One child is
   less-privileged (LPAC, with
   `PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY`), and one has no
   capability.
4. Each child opens every pipe four ways and tries to make another
   instance. Then it makes pipes of its own and waits on an inherited
   event while the parent opens those by six different names.

```mermaid
sequenceDiagram
    participant P as namedsec.exe (elevated)
    participant C as namedsec.exe child (AppContainer, Low)
    P->>P: CreateAppContainerProfile, DeriveCapabilitySidsFromName
    P->>P: CreateNamedPipe x13 descriptors (24 instances each)
    P->>C: CreateProcessAsUser(filtered token, SECURITY_CAPABILITIES)
    C->>P: CreateFile each pipe: read, read/write, write, data
    C->>C: CreateNamedPipe "\\.\pipe\x" and "\\.\pipe\LOCAL\x"
    C-->>P: SetEvent(ready)
    P->>C: CreateFile its pipes by six names (as itself, as the filtered token)
    P-->>C: SetEvent(go)
```

The children print to the stdout handle they inherited. The run takes a
few seconds, and its output is committed as test data.

## What Windows answered

The AppContainer was started from the filtered token, so Administrators
is deny-only. "AC" is `ALL APPLICATION PACKAGES` (`S-1-15-2-1`), "ARAP" is
`ALL RESTRICTED APPLICATION PACKAGES` (`S-1-15-2-2`), and `LW` is a Low
no-write-up label.

| Pipe's descriptor | AppContainer | LPAC |
| --- | --- | --- |
| none (pipe default: SY, BA, owner all; Everyone, Anonymous read) | denied | denied |
| `(A;;GA;;;WD)` | denied | denied |
| `(A;;GA;;;WD)(A;;GA;;;AC)`, no label | **read and write** | denied |
| `(A;;GA;;;WD)(A;;GR;;;AC)` + LW | read only | denied |
| `(A;;GA;;;BA)(A;;GA;;;SY)(A;;GA;;;AC)` + LW | denied (from an elevated base: granted) | denied |
| `(A;;GA;;;WD)(A;;GA;;;ARAP)` + LW | granted | granted |
| `(A;;GA;;;WD)(A;;GA;;;<package>)` + LW | granted | granted |
| `(A;;GA;;;WD)(A;;GA;;;<capability>)` + LW | granted if it holds it | granted if it holds it |
| `(D;;GW;;;<package>)(A;;GA;;;WD)(A;;GA;;;AC)` + LW | **read and write** | denied |
| NULL DACL (`D:NO_ACCESS_CONTROL`), with or without LW | **denied** | **denied** |

Three rows are surprising.

**A NULL DACL locks an AppContainer out.** For every other token, a NULL
DACL means "no access control". For an AppContainer the second pass looks
for an entry that grants its package, a capability or its group. A NULL
DACL has no entries at all, so that pass grants nothing. If a broker
"opens up" an object by clearing its DACL, the sandboxed process is less
able to use it than before.

**A deny entry for the package bound nothing.** The descriptor denies
the package write access and then grants `ALL APPLICATION PACKAGES`
everything. The AppContainer got both read and write. In this run, the
second pass took only the allowing entries into account. If you want to
keep one package out of an object that grants all packages, a deny entry
for that package did not do it. Stop granting the group and grant only
the packages you want.

**No label is not Medium to an AppContainer.** A Low token normally
cannot write to an object that has no label, because the object counts as
Medium (the same runner showed this for a Low restricted token). The Low
AppContainer wrote to the unlabelled pipe that granted `ALL APPLICATION
PACKAGES`. An explicit label is still enforced. Only the implicit Medium
one is skipped.

The first pass is still real. The pipe that grants only Administrators,
SYSTEM and `ALL APPLICATION PACKAGES` was refused to the AppContainer made
from the filtered token, where Administrators is deny-only. It was granted
to the AppContainer made from the elevated token. The package grant alone
is not enough. The user or one of its groups must be granted too.

## Pipes an AppContainer makes

```mermaid
flowchart LR
    A["\\.\pipe\name<br/>(new name)"] -->|AppContainer| X[ERROR_ACCESS_DENIED]
    B["\\.\pipe\LOCAL\name"] -->|AppContainer| D["\Device\NamedPipe\Sessions\2\<br/>AppContainerNamedObjects\&lt;package SID&gt;\name"]
    E["\\.\pipe\LOCAL\name<br/>(any other process)"] --> F["a pipe literally named LOCAL\name:<br/>ERROR_FILE_NOT_FOUND"]
    G["\\.\pipe\Sessions\2\AppContainerNamedObjects\&lt;SID&gt;\name"] --> D
```

An AppContainer could not make a pipe of a new plain name. That failed
with or without a capability. It could still make another instance of a
broker's pipe whose DACL granted it. When it used a `LOCAL\` name, the
pipe went into its package's directory of the pipe file system.
`GetFileInformationByHandleEx(FileNameInfo)` reported it as
`\Sessions\2\AppContainerNamedObjects\<SID>\name`. Other processes, and
the AppContainer's own broker, do not find it by `LOCAL\name` or by
`name`. They find it only by that full path. Its default DACL is the
pipe file system's usual one with the package added after
Administrators, `(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;<package>)(A;;FA;;;<owner>)
(A;;FR;;;WD)(A;;FR;;;AN)`, and it is labelled Low.

## What OTW does with it

OTW now checks named pipes for every token: the first pass with the user
and groups, the second with the package SIDs over the allowing entries
only. A NULL DACL grants an AppContainer nothing, and only an explicit
label holds it. An AppContainer's `LOCAL\` pipe names go into its
directory, and new plain names are refused. A unit test replays every line
of the runner's output (260 access checks, 48 name lookups and four
default descriptors). It also checks that OTW derives the same package and
capability SIDs from the same names as Windows does.

## The lesson

When you reimplement or reason about Windows access checks for sandboxed
tokens, don't build them from the documentation's summary. The edge cases
decide whether a broker's grant works: a NULL DACL, a deny entry, a
missing label. If you have a Windows CI runner, you can test them. Start
real AppContainer processes from a filtered copy of your own token, hand
them objects with the descriptors you care about, and record what the
kernel answers.
