---
title: "Callbacks that come later: APCs, work items, timer queues and SendMessageCallback, and a timer id that was a pointer"
date: 2026-12-10
issue: [307, 308, 309]
tags: [kernel32, user32, concurrency, memory, testing]
description: "Five Win32 functions that take a callback and call it later, on some other thread or at some other moment, were stubs in OTW. How each is made to call back as Windows does, with the thread's own code and a 64-bit program's context whole; and two values (a timer id and a class's extra bytes) that were cut to 32 bits or not kept at all."
---

A Win32 program hands the system many callbacks it calls right away
(`EnumWindows`), and a few it calls *later*: on another thread, or the next
time the caller does something particular. Looking for every place where a
64-bit program's context pointer passes through OTW's subsystem (#283), we
found five of the second kind that did nothing at all:

| Function | Called back | When, on Windows |
|---|---|---|
| `QueueUserAPC(routine, thread, data)` | `routine(data)` | on that thread's next *alertable* wait |
| `QueueUserWorkItem(function, context, flags)` | `function(context)` | on a thread-pool worker, soon |
| `CreateTimerQueueTimer(&t, queue, callback, parameter, due, period, flags)` | `callback(parameter, TRUE)` | on a worker, at `due`, then every `period` |
| `SendMessageCallback(hwnd, msg, w, l, callback, data)` | `callback(hwnd, msg, data, result)` | at once for the caller's own window; else when the caller next retrieves messages |
| `ChangeTimerQueueTimer`, `DeleteTimerQueueTimer`, `DeleteTimerQueueEx`, `CreateTimerQueue` | | the timers' life cycle |

`QueueUserAPC` returned 0, the others were not there: a program that
queued a work item waited for a result that never came.

## Two of them were already there under other names

**A work item is a thread.** `WORKERCALLBACKFUNC` is
`DWORD (WINAPI *)(PVOID)`, the type of `LPTHREAD_START_ROUTINE`. Windows
runs work items on pooled threads; nothing a program can see depends on
the pool, only on the function running soon on *some* other thread. So
`QueueUserWorkItem` is `CreateThread(function, context)` and
`CloseHandle`: the thread starts like any other (through
`BaseThreadInitThunk`, DLL_THREAD_ATTACH included) and its function runs
as the thread's own code.

**An APC is a timer's completion routine without the timer.** OTW
already ran waitable timers' completion routines on alertable waits (the
NSIS WebBrowser plug-in drives Firefox's installer with them). A queued
APC goes into the same per-process list, first in, first out, ahead of
the timers' due calls, and is made with *one* argument (a `PAPCFUNC`,
not a timer routine's three: pushed with three, a 32-bit stdcall routine
would return with the stack 8 bytes off). What was missing was the wake-up:
a thread parked in `SleepEx(INFINITE, TRUE)` on another CPU sleeps until
something it waits for changes. An alertable wait now also registers for
a key of its own, `KEY_APC | thread`, which `QueueUserAPC` wakes.

```mermaid
sequenceDiagram
    participant A as thread A
    participant K as OTW (apc, kobj)
    participant B as thread B
    B->>K: SleepEx(INFINITE, TRUE): park on KEY_APC|B
    A->>K: QueueUserAPC(routine, hB, 0x1_0000_0042)
    K->>K: queue (B, routine, 0x1_0000_0042)
    K-->>B: wake KEY_APC|B
    B->>K: alertable and a call is due: Alerted
    K->>B: routine(0x1_0000_0042)
    K-->>B: SleepEx returns WAIT_IO_COMPLETION
```

## A timer-queue timer is a thread that waits for its own due time

The timer queue's callback runs on another thread too. Run from inside
OTW (a nested call from Rust into the program), a callback that waits for a
lock held by a thread lower on the same host stack waits for good: #245
moved every built-in callback thread to *going on in* the callback as the
thread's own code (`own_code`). A timer thread does the same:

```mermaid
stateDiagram-v2
    [*] --> Waiting: OTW_TimerQueueTimer(block)
    Waiting --> Waiting: change event (ChangeTimerQueueTimer):<br/>wait for the new due time
    Waiting --> Callback: timed out: due<br/>(next due += period)
    Callback --> Waiting: callback returns into<br/>OTW_TimerQueueTimer
    Waiting --> [*]: stop event (DeleteTimerQueueTimer),<br/>or a one-shot timer already called
```

`OTW_TimerQueueTimer` waits with `WaitForMultipleObjects` on the timer's
stop and change events, timing out at the next due time. On a timeout it
sets the registers so that the thread *goes on* in `callback(parameter,
TRUE)` with `OTW_TimerQueueTimer` as its return address; when the callback
returns, the entry is called again, finds the timer in the thread's
`Running` record, and waits for the next period. The due time is kept
absolute in the timer's block, so a wait made again after the thread came
off the CPU waits for the same moment.

The block deliberately has the layout of `RegisterWaitForSingleObject`'s
(#124, #128): `DeleteTimerQueueTimer(queue, timer, completion)` *is*
`UnregisterWaitEx(timer, completion)`, with the same three meanings of
`completion` (NULL: don't wait; `INVALID_HANDLE_VALUE`: wait for a callback
under way; an event: the timer's thread sets it on its way out, not
before). That behaviour took two bugs to get right for waits, so the
timers reuse it rather than repeat it.

## SendMessageCallback has two answers

The documentation gives `SendMessageCallback` two different behaviours,
and programs see both:

- a window of the **caller's own thread** gets the message synchronously,
  and the callback is called *immediately after the window procedure
  returns*, inside `SendMessageCallback`;
- a window of **another thread** gets it when that thread next looks for
  messages; the caller does not wait, and its callback is called when *it*
  next calls `GetMessage` or `PeekMessage`.

OTW's cross-thread `SendMessage` already queues a `SentMessage` that the
window's thread delivers and answers. A callback message is the same entry
with the callback and its data attached: the sender doesn't wait for it,
the receiving thread stores the result and wakes the sender's message
wait, and the sender's message retrieval calls the callback back before
looking at its queue.

```mermaid
sequenceDiagram
    participant S as sender (thread 1)
    participant Q as sent messages
    participant R as window's thread (2)
    S->>Q: SendMessageCallback(hwnd, PBM_GETPOS, .., cb, 0x78): queued
    S-->>S: returns TRUE at once
    R->>Q: GetMessage: deliver_sent
    Q->>R: window procedure: 40
    R->>Q: result 40, wake thread 1's message wait
    S->>Q: GetMessage: send_callbacks
    Q->>S: cb(hwnd, PBM_GETPOS, 0x78, 40)
```

## The values that pass through

Every one of these hands a value back that the program gave: the APC's
`data`, the work item's and timer's context, `SendMessageCallback`'s
`dwData` and the `LRESULT`. They are kept as 64-bit values (the `nt` path
these functions are on gets the program's arguments whole), and the
callback addresses above 4 GiB go through #280's thunks.

Two older paths had the same problem in a different form:

- **#307, the timer id.** `SetTimer`'s `nIDEvent` is a `UINT_PTR`, and
  programs pass pointers as ids (Chromium's message pump passes the
  address of its own object). OTW kept it as a `u32`: `WM_TIMER`'s wParam
  came back as the low half, and `KillTimer(hwnd, pointer)` found no timer.
  The id is now kept whole; a `WM_TIMER` whose id does not fit goes into
  the in-flight list of #283, as if it had been posted, so `GetMessage`
  writes the whole wParam into the program's `MSG` and `DispatchMessage`
  hands it on whole.
- **#308, class extra bytes.** `RegisterClassEx` recorded `cbClsExtra`
  (and `GetClassInfoEx` reported it) but the class had nowhere to keep
  the bytes: `SetClassLongPtr(hwnd, 8, p)` did nothing and
  `GetClassLongPtr(hwnd, 8)` returned 0. Each class now has its zeroed
  extra bytes; the `LONG` forms read and write 4 of them, the 64-bit `Ptr`
  forms 8, and an index past the end fails with `ERROR_INVALID_INDEX`.

## Tests

Each behaviour has a unit test of OTW's code alone, with no program and no
VM: APCs queued to the current thread are made in order on an alertable
`SleepEx` only, with `0x1_0000_0042` as data, and not for another thread or
after the target ended; a work item's thread starts at a callback above 4
GiB with its context whole; a timer's thread goes on in its callback with
the parameter in RCX (on the stack for 32-bit), returns into its entry,
fires each period, stops when deleted though due, and sets the completion
event on its way out; `WT_EXECUTEONLYONCE`, `ChangeTimerQueueTimer` and
`DeleteTimerQueueEx`; `SendMessageCallback` to the caller's own window and
to another thread's, with its callback made only on the sender's next
retrieval; a 64-bit timer id through `SetTimer`, `GetMessage`,
`DispatchMessage`, a `TimerProc` and `KillTimer`; class extra bytes through
all four `*ClassLong*` functions. A 32-bit program's values go through as
they did.

## What it teaches

- **Check whether a "new" API is an old one with another name.** A work
  item is a thread start; a timer queue timer is a registered wait on
  nothing; a queued APC is a timer completion routine. Reusing the old
  mechanism brings its bug fixes along.
- **"Later" has a precise meaning in Win32.** An APC waits for an
  *alertable* wait, a `SendMessageCallback` callback for the next message
  *retrieval*. Calling back any earlier is as wrong as never.
- **An integer type that can hold a pointer will be given one.**
  `UINT_PTR` ids and `cbClsExtra` slots are where programs keep `this`.
