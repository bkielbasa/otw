---
title: "A wait holds what it waits on: CloseHandle that closed nothing, and a timer that could not be copied"
date: 2026-12-10
issue: [305, 306]
tags: [kernel32, concurrency, processes, testing]
description: "OTW's CloseHandle never closed a process's own events, mutexes, semaphores, timers, threads or processes. Making it close them showed that a wait made again by number has to keep its objects alive, and that a thread's exit code has to outlive its handles."
---

OTW runs unmodified Windows programs on its own kernel. While fixing how
handles reach a child process (#298, #299, #300), we found that
`CloseHandle` did nothing to most of the handles a process makes for
itself. This post covers what closing them properly took. Two parts of
it were not obvious: a wait has to keep its objects alive, and a
thread's end has to be remembered after its last handle is gone.

## The symptom

OTW keeps two kinds of handle (see *Two numbering spaces*). Objects that
processes share live in `kobj`, which counts handles and frees an object
with its last one. Everything a process keeps to itself (an unnamed
event, mutex, semaphore, waitable timer, thread handle or process
handle) is an entry in that process's `SyncState::objects`, keyed by
handle number. KERNEL32's `CloseHandle` closed files and `ipc`'s closed
`kobj` handles. Nothing removed an entry from `objects`:

```c
HANDLE e = CreateEvent(NULL, TRUE, FALSE, NULL);
CloseHandle(e);                       // TRUE
SetEvent(e);                          // TRUE: should be FALSE, ERROR_INVALID_HANDLE
WaitForSingleObject(e, 0);            // WAIT_OBJECT_0: should be WAIT_FAILED
```

Firefox makes and closes thousands of events, and each of them stayed
around until the process exited. OTW never hands out a handle number
twice, so a stale handle never reached a different object. That hid any
use-after-close bug that Windows would have exposed.

## Closing: the easy part

`sync::close` removes the object and records the number in a `closed`
set. Every call that takes one of these handles checks that set first:
the waits, `SetEvent`/`ResetEvent`/`PulseEvent`, `ReleaseMutex`,
`ReleaseSemaphore`, `GetExitCodeThread`/`Process`, `Resume`/`SuspendThread`,
`DuplicateHandle` and a second `CloseHandle`. Each fails with
`ERROR_INVALID_HANDLE`, and `NtClose` returns `STATUS_INVALID_HANDLE`. Only
the numbers the program actually closed are refused. A handle OTW has
never seen (a console handle, or another subsystem's) still gets the
lenient treatment it had before. A closed handle to a shared object
removes this process's handle in `kobj`, so a named object's name goes
away with its last handle in any process.

## The first catch: a thread's end lived in its handles

Three things worked out a thread's state by looking through `objects`
for a `Thread` entry with that id:

- `thread_exists` decides whether `PostThreadMessage` goes to that
  thread's queue;
- `thread_ended` keeps a cross-thread `SendMessage` from waiting on a
  thread that has gone;
- `new_thread_handle` gives a new handle (from `DuplicateHandle` or
  `OpenThread`) the thread's exit code.

Programs usually write `CloseHandle(CreateThread(...))`. With closing in
place, that call alone would make the thread "not exist" while it is
still running, and its posted messages would go to the main thread. Exit
codes are now kept per thread id in `SyncState::threads`. That map is
written when a thread handle is made and when the thread ends, and it is
never cleared by a close.

## The second catch: a wait made again by number

A worker thread in OTW does not block inside its wait. It comes off the
CPU, and once it runs again it **makes the same call again** with the
same arguments. The call recognises itself (`previous`) and keeps its
deadline. While the thread is off the CPU, the only thing that ties it
to its objects is the handle numbers in its saved `Wait`.

On Windows, a wait holds a reference to each object it waits on. If
another thread closes the handle, the wait keeps going and can still be
satisfied, for example when a thread or process it waits on ends. With a
naive close, the repeated call would find the number missing. The old
rule for missing numbers was "not a synchronisation object, so treat it
as signalled". The new rule is "closed, so `WAIT_FAILED`". Both are wrong
for a wait that started before the close:

```mermaid
sequenceDiagram
    participant W as Worker (thread 2)
    participant M as Main (thread 1)
    participant S as SyncState
    W->>S: WaitForSingleObject(h, INFINITE)
    Note over W: off the CPU, its Wait {handles: [h]} saved
    M->>S: CloseHandle(h)
    Note over S: naive: objects[h] removed
    M->>S: (the thread h names ends, or the I/O sets h)
    W->>S: WaitForSingleObject(h, INFINITE), made again
    Note over S: naive: h unknown, so WAIT_OBJECT_0 at once<br/>(or WAIT_FAILED), and never the real end
    Note over S: now: h is a zombie held by thread 2's wait,<br/>the call made again goes on, the object goes after it
```

The fix follows Windows. A closed handle that some wait still holds
becomes a *zombie*: it is already invalid for new calls, but its object
stays in place. The handles a wait holds are those in the saved waits of
threads off the CPU, plus those of the wait each thread is in right now
(`active`, set around `wait_for`; a thread that waits in place gives up
the process lock while it parks). `sweep` removes zombies that nothing
holds any more. It runs after each close, after each wait that had
zombies around, and when a thread ends. A new wait on a closed number
fails at once. A wait made again (one with a `previous`) continues, and
a signal that OTW itself sets, such as an overlapped operation's event,
still ends it.

## #306: a timer that could not be copied

Since #300, `DuplicateHandle` within a process gives an event, mutex or
semaphore a new number by moving the object into `kobj`. Two handles in
one process can then name one object. Waitable timers had no `kobj`
form, so `DuplicateHandle` returned the source's own number, and a
timer marked inheritable never reached a child. `kobj` now has a
`Timer` with its due time in `clock::uptime_ms`, which is the same clock
in every process. It supports waits, auto-reset with a period,
`Set`/`CancelWaitableTimer`, names (`CreateWaitableTimer` with a name,
`OpenWaitableTimer`) and inheritance (`SECURITY_ATTRIBUTES` is now read,
and `SetHandleInformation` and inheritable duplicates work as they do
for events). A process's own timers stay its own until something needs
to share them.

## The tests

Unit tests of OTW alone, using two simulated processes where needed:

- every kind (event, mutex, semaphore, timer, thread, process): after
  `CloseHandle` the object is gone, and a wait, a second close and a
  `DuplicateHandle` fail with `ERROR_INVALID_HANDLE`. So do `SetEvent`,
  `ReleaseMutex`, `ReleaseSemaphore`, `GetExitCode*` and `ResumeThread`;
  `NtClose` returns `STATUS_INVALID_HANDLE`;
- a thread whose only handle is closed still exists. A handle opened to
  it later sees it end with exit code 5. With every handle closed it is
  still known to have ended, and `OpenThread` of the id fails;
- a worker off the CPU waits on an event and another thread closes it.
  A new wait on the number fails, the worker's repeated wait succeeds
  once the subsystem sets the event, and then the object is gone;
- a named event closed in one process keeps working through the other
  process's handle, and after the last close the name creates a new
  event;
- a shared mutex whose owner closed its handle is still abandoned (and
  `WAIT_ABANDONED` in the other process) when the owning thread ends;
- `DUPLICATE_CLOSE_SOURCE` closes the source;
- a duplicated timer: setting one handle signals the other, and the
  source still fires after the copy is closed; a child inherits three
  inheritable timers (one per way to mark them) by number, and the
  parent sees them set by the child.

## What it teaches

Making `CloseHandle` really close an object is the easy part. The hard
part is everything that had been relying on objects never going away. In
OTW that meant two things: knowing about a thread through its handles,
and a scheduler that resumes waits by handle number, which has to hold
references the way the kernel does. Any design that refers to an object
by name or number across a suspension point needs an explicit rule for
what keeps that object alive.
