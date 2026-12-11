---
title: "A mailbox called DBWIN_BUFFER: how OutputDebugString reaches DbgView with no debugger attached"
date: 2026-12-11
issue: [285]
tags: [kernel32, processes, concurrency, testing]
description: "With no debugger attached, OutputDebugString still delivers its string to any program that listens. The protocol is one 4 KiB shared section and two named events. OTW now speaks it, without slowing the many calls nobody hears."
---

OTW runs unmodified Windows programs on its own kernel. Since #263,
`OutputDebugString` raises `DBG_PRINTEXCEPTION_C` to the process's
vectored handlers, as Windows does. Windows also does something after
that, which OTW did not: it hands the string to a *debug monitor*.
DbgView is the best-known one, but any process can act as one.

## The protocol

A monitor is not a debugger. It attaches to nothing, so it can watch
every process in the session at once. It listens by creating three named
objects:

| Object | Kind | Role |
|---|---|---|
| `DBWIN_BUFFER` | 4 KiB section | the mailbox: a process id, then the string with its NUL |
| `DBWIN_BUFFER_READY` | auto-reset event | set by the monitor: the mailbox is empty |
| `DBWIN_DATA_READY` | auto-reset event | set by the writer: there is mail |

Once the exception has been handled (no debugger caught it),
`OutputDebugStringA` does the following. This is from Wine's
`kernelbase/debug.c`, which matches Windows:

```mermaid
sequenceDiagram
    participant W as Writer (any process)
    participant K as Named objects
    participant M as Monitor (DbgView)
    M->>K: SetEvent(DBWIN_BUFFER_READY)
    M->>K: WaitForSingleObject(DBWIN_DATA_READY)
    W->>K: take DBWinMutex
    W->>K: WaitForSingleObject(DBWIN_BUFFER_READY, 10 s)
    W->>K: write pid + up to 4091 bytes + NUL into DBWIN_BUFFER
    W->>K: SetEvent(DBWIN_DATA_READY)
    W->>K: release DBWinMutex
    K-->>M: DATA_READY: read pid and text
    M->>K: SetEvent(DBWIN_BUFFER_READY) for the next one
```

The writer waits up to ten seconds for the mailbox. A monitor that
listens but stops reading therefore slows every `OutputDebugString` in
the session. That is how Windows behaves too.

## How OTW does it

Processes share named objects through `kobj`, OTW's table of kernel
objects that several processes can see. The whole write is one function
there, `Kernel::debug_monitor_write`. It runs under `kobj`'s lock and does
three things:

1. It finds the three names. If any is missing, nobody is listening.
2. It takes `DBWIN_BUFFER_READY` if it is set, or reports `Busy`.
3. It copies the record straight into the section's shared memory and
   sets `DBWIN_DATA_READY`, which wakes the monitor's waiting thread
   whichever process it is in.

Because the check, the take and the write happen under one lock, no other
writer can come in between. That is the job `DBWinMutex` does on Windows,
so OTW does not need the mutex.

On `Busy`, the caller waits and tries again, for up to ten seconds. It
waits with `sync::pause`, which lets the process's other threads run in
the meantime. If the waiting thread has to come off the CPU, it records
where it was (`came_off_in`, step `MONITOR_STEP`). OTW makes the call
again when the thread runs next, and on that second run the call skips
straight to the wait. It does not raise the exception to the vectored
handlers a second time.

## Not slowing the calls nobody hears

#256 made `OutputDebugString` answer without the process's lock: VLC
makes about 2,000 calls in five seconds, and almost always nobody
listens. A lookup in `kobj` on each call would have undone that. So `kobj`
sets a flag (`DBWIN`) the first time any object gets a name starting with
`DBWIN_`. Until that happens, the lock-free path answers at once, as
before. After that, calls take the usual path, which tries the mailbox.

## The test

The unit test simulates two processes, a monitor M and a writer W:

- M creates the section and the two events, then sets `BUFFER_READY`.
- W calls `OutputDebugStringW("hello, monitor\n")`.
- M's wait on `DATA_READY` ends. The mailbox holds W's process id, then
  `hello, monitor\n\0` in the ANSI code page.
- With `BUFFER_READY` not set again, the next write reports `Busy`.
- A 5,000-byte string arrives cut to 4,091 bytes plus its NUL.
- Once M closes its handles, the next write finds no monitor.

Other tests' simulated processes may also call `OutputDebugString` while
this test runs, and their strings land in the same mailbox. So M keeps
taking strings until one carries W's process id.
