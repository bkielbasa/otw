---
title: "A routine belongs to the timer: completion routines kept by handle, and a close no one told the source about"
date: 2026-12-10
issue: [329, 330, 335]
tags: [kernel32, concurrency, processes, registry, testing]
description: "Once a waitable timer could have several handles, OTW still kept its completion routine under the handle number it was set through, so closing that one handle dropped the routine. A DUPLICATE_CLOSE_SOURCE made from another process had a similar problem: it closed the handle in the shared object table, and the source process never found out."
---

OTW runs unmodified Windows programs on its own kernel. Since #306 a
waitable timer can have more than one handle: `DuplicateHandle` within the
process, a name another call opens, or a child's inherited handle. When
that happens the timer moves into `kobj`, the table of objects that
processes share (see *A wait holds what it waits on*). Two pieces of
bookkeeping were still written for the old case, where one object had
exactly one handle. This post covers both, plus the handle kinds that
`DuplicateHandle` still copied by returning the source's own number.

## The symptom: a routine that went with the wrong close

`SetWaitableTimer(timer, due, period, routine, arg, FALSE)` queues
`routine(arg, ...)` as an APC to the thread that set the timer, each time
the timer comes due. The thread runs it on its next alertable wait. OTW
kept these routines in `apc::Apcs`, keyed by the handle number passed to
`SetWaitableTimer`:

```c
HANDLE t = CreateWaitableTimer(NULL, FALSE, NULL);
SetWaitableTimer(t, &soon, 0, Routine, ctx, FALSE);
HANDLE copy;
DuplicateHandle(GetCurrentProcess(), t, GetCurrentProcess(), &copy, 0, FALSE,
                DUPLICATE_SAME_ACCESS);
CloseHandle(t);                    // the timer lives on through `copy`
SleepEx(INFINITE, TRUE);           // Windows: Routine runs, WAIT_IO_COMPLETION
                                   // OTW: waits for ever, the routine was gone
```

`CloseHandle` called `apcs.cancel(handle)`, and the timer's routine was
dropped although the timer was still alive. The opposite case failed too:
`CancelWaitableTimer(copy)` cancelled the due time but left the routine
stored under `t`.

On Windows a timer is one object with at most one APC. Every handle
reaches the same object, and so does a handle in another process. The
APC belongs to the most recent `SetWaitableTimer`, through whichever
handle it was made. Another `Set` or a `Cancel` through any handle
replaces it, and the timer's last close ends it.

## The fix: key the routine by the object, and stamp each setting

A timer that the process keeps to itself still has exactly one handle, so
its number is a fine key. A shared timer gets its `kobj` object id as the
key:

```rust
enum TimerKey { Own(u32), Shared(u64) }
```

When an own timer is first shared, because something duplicated or
inherited it, `sync::share` moves its routine from `Own(handle)` to
`Shared(id)`.

One more case stays: another process sets the timer again. Process A's
routine lives in A's `Apcs`, and process B cannot reach that table. So
`kobj` stamps each timer with a *setting* number. The stamp changes on
every `SetWaitableTimer` or `CancelWaitableTimer`, through any handle, in
any process. A routine records the stamp the timer had when the routine
was set. Before a thread runs routines, `forget_closed_timers` drops each
routine whose timer has gone, or whose timer carries a different stamp
now:

```mermaid
sequenceDiagram
    participant A as Process A (thread 1)
    participant K as kobj Timer #7
    participant B as Process B
    A->>K: SetWaitableTimer(h, Routine), setting 41
    Note over A: Apcs[Shared(7)] = {Routine, setting 41}
    A->>K: CloseHandle(h)
    Note over K: B's handle keeps #7 alive
    A->>A: SleepEx(alertable): #7 is at 41, Routine runs
    B->>K: SetWaitableTimer(theirs, no routine), setting 42
    A->>A: next alertable wait: #7 is at 42, A's routine is dropped
    B->>K: CloseHandle(theirs), last handle
    Note over K: #7 gone, so is any routine keyed by it
```

This change is deliberately small. A parallel change (#309) adds real APC
queues for `QueueUserAPC`. That work can take timer APCs from the same
object-keyed table, because the key no longer depends on a handle number.

## The second bug: a close the source never heard about

`DuplicateHandle(hOtherProcess, h, GetCurrentProcess(), &mine, 0, FALSE,
DUPLICATE_CLOSE_SOURCE)` takes a handle away from another process. It
is how a broker collects a handle it gave a sandboxed child. In OTW, the
caller closed B's handle in `kobj`. Process B keeps its own map,
`SyncState::shared`, that records which of its numbers name shared
objects, and the caller cannot reach it because each process runs on its
own host thread with its own state. B kept the number. A wait on it then
asked `kobj` for an object that no longer existed and took "no such
object" to mean "signalled":

| B's call after A took the handle | Before | Windows / now |
|---|---|---|
| `WaitForSingleObject(h, 0)` | `WAIT_OBJECT_0` | `WAIT_FAILED`, `ERROR_INVALID_HANDLE` |
| `SetEvent(h)` | TRUE | FALSE, `ERROR_INVALID_HANDLE` |
| `CloseHandle(h)` | TRUE | FALSE, `ERROR_INVALID_HANDLE` |

Process A has no way to write into B's state, so B checks for itself. The
`was_closed` check that every call already makes (#305) now also asks
`kobj` whether B still owns the number, for the handles that B lists as
shared. If B does not, the number moves to B's `closed` set and from then
on gets the same treatment as a handle that B closed itself. This check
only runs for shared handles. A process's own events never touch the
`kobj` lock, which matters because VLC waits on its own events thousands
of times a second.

## #329: the kinds DuplicateHandle still did not copy

KERNEL32's `DuplicateHandle` still had a fallback that returned the
source's number for every kind it did not know:

- **Registry keys.** The duplicate now opens the same key path again,
  inside the same KTM transaction if the source was opened in one.
  `CloseHandle` of a key now closes it, as `NtClose` does on Windows.
  Before this change only `RegCloseKey` closed a key.
- **Tokens.** These were already `kobj` objects, and `ipc` copies them
  correctly. A test now covers that.
- **`FindFirstFile` searches.** On Windows a search handle is a pointer
  to the search's own data, not a kernel object, so `DuplicateHandle`
  fails with `ERROR_INVALID_HANDLE`. OTW now fails the same way, so
  closing a "copy" can no longer end the search.

Console handles keep their old behaviour: OTW's are pseudo values, as on
Windows 7.

## #335: the last three kinds, and a handle taken back mid-wait

Three more kinds still returned the source's own number. Each one kept
its state under the handle number, so each needed the same fix: state
keyed by an object id, with handles that point at it.

- **Keyed events.** Releases were kept per (handle, key). A handle now
  maps to an event id, and releases are kept per (event, key). A release
  through one handle is then taken by a wait through another.
- **Toolhelp snapshots.** On Windows a snapshot is a section, and the
  read position lives inside it. Two handles to one snapshot share one
  position, so alternating `Process32Next` between them walks the list
  once. OTW's handles now share the snapshot itself. Before this change
  `CloseHandle` did not close a snapshot at all.
- **KTM transactions.** Closing a transaction's last handle rolls it back
  if it was never committed. With a copy, the first close must leave the
  transaction alive and only invalidate that handle. The transaction is
  rolled back only when its last handle closes.

The #330 fix for `DUPLICATE_CLOSE_SOURCE` from another process had two
gaps:

1. The source process might never have used the handle, so the handle
   was not yet in its state. Once `kobj` had removed it, nothing showed
   that the number had ever been valid there.
2. On Windows, a wait already under way in the source holds its object.
   Removing the handle outright made that wait's next try find nothing,
   which counted as signalled.

`kobj` now *revokes* the handle instead of removing it. A revoked handle
cannot be used or passed on: `owns` and `duplicate` refuse it, and a child
does not inherit it. It still resolves to the object, though, so a wait
under way keeps working. When the source process next touches the number,
it closes the handle as if the program had closed it: the number becomes
a zombie that waits under way still hold, and the object is released once
the last of those waits ends:

```mermaid
stateDiagram-v2
    [*] --> Open
    Open --> Revoked: another process, DUPLICATE_CLOSE_SOURCE
    Revoked --> Zombie: the owner's next call on it (ERROR_INVALID_HANDLE)
    Zombie --> [*]: no wait holds it any more (kobj close)
    Open --> Zombie: the owner's CloseHandle
```

Handles that a process never adopted are only checked against `kobj`
while some revoked handle exists anywhere. A global counter tracks this,
so the usual path takes no extra lock.

## The tests

These are unit tests of OTW alone, some with two simulated processes:

- A routine set through one handle runs after that handle is closed,
  while a duplicate still holds the timer. Cancelling through a second
  duplicate stops it. Once the last handle is closed, no call is made.
- A routine set while the timer was still the process's own goes with
  the timer when the timer becomes shared.
- Two processes: A's routine outlives A's handle while B holds the timer.
  B setting the timer again drops A's routine, and B's own routine ends
  with B's last close.
- A takes back B's event handle with `DUPLICATE_CLOSE_SOURCE`. In B the
  number then fails a wait, a `SetEvent` and a `CloseHandle` with
  `ERROR_INVALID_HANDLE`, and A's handles still work.
- A registry key duplicate: a value written through the copy is read
  through the source. Closing the copy leaves the source open, and
  `DUPLICATE_CLOSE_SOURCE` works in the other direction. A token's copy
  closes without affecting the original, and a search refuses to be
  duplicated.

## What it teaches

When an object gains a second handle, look at every table keyed by handle
number. Each one was written for "the object" and becomes wrong for some
handle. State belongs to the object, and per-handle tables should hold
only what is really per handle (access, inheritance). State another
process can change needs either a single home both processes can see, or
a cheap stamp the owner can check, like the setting number here.
