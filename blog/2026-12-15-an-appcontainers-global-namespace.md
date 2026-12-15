---
title: "An AppContainer's Global\\ is not the global namespace, and a Low AppContainer is checked as Medium"
date: 2026-12-15
issue: [449]
tags: [sandbox, kernel32, processes, testing]
description: "Real AppContainer processes on a Windows CI runner: CreateEvent(\"Global\\\\X\") made a new private object even though the broker's Global\\X existed and OpenEvent found the broker's one; and a Low AppContainer wrote to objects, files and keys labelled Medium but not to ones labelled High."
---

Suppose a broker process makes an event called `Global\ready` and grants
its AppContainer child access to it. The child calls
`CreateEventW(NULL, TRUE, FALSE, L"Global\\ready")`, expecting to open the
existing event. The call succeeds and `GetLastError()` is not
`ERROR_ALREADY_EXISTS`. The child has made a second event that nobody
else can see. If it waits on that event, it waits forever. If it had
called `OpenEventW` instead, it would have opened the broker's event.

This post shows how that happens, and one more surprise from the same
experiment: which integrity labels hold an AppContainer back. We needed
both answers for OTW, an OS that runs Windows programs, because Firefox's
and Chromium's sandboxes start AppContainer processes. As with the
[DACL rules](2026-12-15-what-an-appcontainer-sees-of-a-dacl.md), we asked
real Windows.

## The experiment

A C program (`scripts/windows-oracle/namedsec.c appcontainer-objects`)
runs on GitHub's `windows-latest` runner (Windows build 26100) as an
elevated administrator. It does the following:

1. It makes events, mutexes, semaphores and sections in `Global\`, files
   and registry keys, each with one of 21 descriptors. These grant
   Everyone, `ALL APPLICATION PACKAGES`, the package, or a capability;
   deny one of them; use a NULL DACL; or carry a Low, Medium or High
   label, or no label.
2. It starts copies of itself as real AppContainer processes
   (`CreateProcessAsUser` with `SECURITY_CAPABILITIES`). There are four
   kinds: with a capability, without one, a less-privileged (LPAC) one,
   and one started from the elevated token.
3. Each child opens every object in several ways and makes objects of
   its own: a plain name, a `Local\` name and a `Global\` name.
4. Each child prints the kernel's name of every handle it gets
   (`NtQueryObject(ObjectNameInformation)`). This was the key step. The
   first run printed only "ok" or "error", and the results made no
   sense until the second run printed where each handle actually
   pointed.

## Global\ inside an AppContainer

The second run showed this:

| Call in the AppContainer | Kernel name of the handle |
| --- | --- |
| `OpenEvent("Global\otw449_event_acp")` | `\BaseNamedObjects\otw449_event_acp` |
| `CreateEvent("Global\otw449_event_acp")` (the global one exists) | `\Sessions\2\AppContainerNamedObjects\<SID>\Global\otw449_event_acp`, a new object |
| `CreateEvent("Global\otw449c_ac_event-global")` | `\Sessions\2\AppContainerNamedObjects\<SID>\Global\otw449c_ac_event-global` |
| `OpenEvent("Global\otw449c_ac_event-global")` afterwards | the same private object |
| the broker: `OpenEvent("Global\otw449c_ac_event-global")` | `ERROR_FILE_NOT_FOUND` |

The AppContainer's object directory has its own `Global` directory, and
that directory shadows `\BaseNamedObjects`. A lookup there checks the
private directory first and falls through to the global one if the name
is not found. Making an object never falls through: the new object
always goes into the private directory. So `CreateX` with an existing
global name gives a new private object. Even when the AppContainer is
denied access to the global object, `CreateX` still succeeds, because it
never touches the global object. The AppContainer's `Global\` objects
are invisible to everyone else under `Global\` names.

```mermaid
flowchart TD
    O["OpenEvent(Global\X)<br/>in the AppContainer"] --> P{"AppContainerNamedObjects\&lt;SID&gt;\Global\X<br/>exists?"}
    P -->|yes| PRIV["the private X"]
    P -->|no| GLOB["\BaseNamedObjects\X<br/>(access check: both passes)"]
    C["CreateEvent(Global\X)<br/>in the AppContainer"] --> NEW["new or existing private X<br/>(never the global one)"]
    B["the broker:<br/>OpenEvent(Global\X)"] --> GLOB
```

For a broker, the lesson is to have the sandboxed side open shared
objects with `OpenX`, or with `CreateX` on a name in the AppContainer's
own directory, which `GetAppContainerNamedObjectPath` returns as
`AppContainerNamedObjects\<SID>`. Do not rely on `CreateX` finding a
`Global\` object. If you port or emulate Windows, a name lookup is not
enough: object creation and object lookup must resolve differently.

The AppContainer's own directory had one more surprise. Objects the
broker made there were fully open to the AppContainer, whatever
descriptor they were made with. That included one granted only to
Everyone and one with a NULL DACL. The directory hands down full access
for SYSTEM, Administrators, the logon SID and the package. Windows
merged those inherited entries even into an explicit DACL. A NULL DACL
became the creator's default DACL plus the inherited entries.

## Labels: a Low AppContainer is checked as Medium

An AppContainer token runs at Low integrity. The usual rule is that a
Low token cannot write to an object whose label is Medium (or which has
no label, because no label counts as Medium). The children did this
instead:

| Object's label | Events etc. | Files | Keys |
| --- | --- | --- | --- |
| none | read, write | read, write | read, write |
| `ML;;NW;;;ME` (Medium, no-write-up) | read, write | read, write | read, write |
| `ML;;NWNR;;;ME` | read, write | read, write | read, write |
| `ML;;NWNR;;;HI` (High) | only `SYNCHRONIZE` | nothing | nothing |

In each case the DACL granted Everyone and `ALL APPLICATION PACKAGES`.
The AppContainer started from the elevated token was also Low, and it
answered the same way. So for an AppContainer token, the mandatory label
check behaves as if the token were at Medium. A label at Medium or below
does not stop it, and a High label does. "AppContainers run at Low" is
true of the token, but it is not what protects your Medium objects from
them. Their DACL entries for the package, the capabilities and `ALL
APPLICATION PACKAGES` protect those objects, together with the first
pass over the user and groups.

The other results confirmed, for events, sections, files and keys, what
the pipes showed in #447. A deny entry for the package, for `ALL
APPLICATION PACKAGES` or for a capability took nothing, even with all
rights denied and placed before the grant. A NULL DACL granted nothing.
A DACL that grants only `ALL APPLICATION PACKAGES` plus administrators
was refused to an AppContainer made from a filtered token.

## What OTW does with it

OTW now holds AppContainer tokens to named objects with the same
two-pass check it uses for pipes. It compares labels against Medium for
these tokens. An AppContainer's `Global\` names go to its own `Global`
directory when it creates an object, and fall through to the global
namespace when it opens one. Files and keys follow the same second-pass
rules. The first pass uses the DACL a program set where that DACL is
protected or denies access. Elsewhere it uses the place's default
access. A unit test replays every answer from the run: 2,304 checks over
four AppContainer processes.

## The lesson

To learn what a Windows call did, record the object it reached, not
only whether it succeeded. `NtQueryObject(ObjectNameInformation)` on
each handle turned a confusing table of "ok" results into a clear
picture of a shadow directory.
