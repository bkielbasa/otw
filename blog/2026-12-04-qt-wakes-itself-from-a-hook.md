---
title: "A button that did nothing: Qt 5 wakes its event loop from a WH_GETMESSAGE hook"
date: 2026-12-04
issue: [126]
tags: [user32, qt, debugging, input]
description: "VLC's first-start dialog ignored every click. Qt 5 posts itself one wake-up message and only re-arms it from a WH_GETMESSAGE hook; OTW stored the hook but never called it, so Qt's queue of input events was processed once and never again."
---

Once VLC 3.0.24 started on OTW ([the first part of the story](2026-12-04-a-function-kernel32-does-not-have.md)),
it showed its main window and, over it, the first-start dialog "Privacy and
Network Access Policy" with one button, **Continue**. Clicking Continue did
nothing. The mouse moved and the dialog stayed. No crash, no error.

## What OTW saw

OTW's message trace (`OTW_TRACE_MSG`) showed the click arriving at the
right window: `WM_LBUTTONDOWN` and `WM_LBUTTONUP` were taken from the queue
by VLC's interface thread with `GetMessageW` and handed to Qt's window
procedure by `DispatchMessageW`. So the click was delivered. Qt simply did
not act on it.

Qt 5 on Windows does not act on input inside the window procedure.
`QWindowsContext::windowsProc` turns the message into a
`QWindowSystemInterface` event and *queues* it; the queue is processed
later, when the event dispatcher (`QEventDispatcherWin32`) handles its own
message, `WM_QT_SENDPOSTEDEVENTS` (0x401 in VLC's build), posted to its
hidden internal window.

So the question was why that message stopped coming. Mouse events were
being queued inside Qt, and nothing ever told Qt to process them.

## How Qt re-arms the wake-up

Disassembling `libqt_plugin.dll` (Qt 5 is linked into it statically) around
`PostMessageW` calls with 0x401 led to two places:

- `QEventDispatcherWin32::wakeUp` posts 0x401 only if an atomic flag,
  `wakeUps`, goes from 0 to 1 (`testAndSetAcquire(0, 1)`). That keeps the
  queue from filling with copies of the same message.
- The flag is reset to 0 (an `xchg` at offset 0x9c of the dispatcher's
  private data) in one place only: `qt_GetMessageHook`, a
  `WH_GETMESSAGE` hook that the dispatcher installs for its thread in
  `createInternalHwnd`:

```
SetWindowsHookExW(WH_GETMESSAGE /*3*/, qt_GetMessageHook, NULL, GetCurrentThreadId())
```

The hook runs every time the thread takes a message out of its queue with
`GetMessage` or `PeekMessage(PM_REMOVE)`. If it sees 0x401 for its window,
it resets the flag (and, in some paths, posts the next one). So Qt counts
on Windows calling the hook. Without that call, `wakeUps` stays at 1
after the first wake-up, every later `wakeUp()` is a no-op, and the posted
events, input included, sit in the queue for good.

OTW's `SetWindowsHookEx` stored every hook, but OTW called only some
kinds: `WH_CBT` when windows are created, `WH_MSGFILTER` through `CallMsgFilter`,
and any hook through `CallNextHookEx`. `GetMessage` and `PeekMessage`
never called `WH_GETMESSAGE` hooks.

```mermaid
sequenceDiagram
    participant Q as Qt GUI thread
    participant U as OTW user32
    participant D as Qt dispatcher (wakeUps)
    Q->>U: SetWindowsHookExW(WH_GETMESSAGE, qt_GetMessageHook, 0, tid)
    Note over D: wakeUps = 0
    D->>U: PostMessageW(hidden, 0x401) (wakeUps 0 -> 1)
    Q->>U: GetMessageW
    U-->>Q: 0x401
    rect rgb(255, 235, 235)
    Note over U: before: hook stored, never called
    end
    Q->>D: process posted events (queue empty)
    U-->>Q: WM_LBUTTONDOWN on "Continue"
    Q->>D: queue the click, wakeUp()
    Note over D: wakeUps already 1: no post
    Note over Q: click stays queued forever
    rect rgb(235, 255, 235)
    Note over U: after: GetMessage/PeekMessage(PM_REMOVE)<br/>call the thread's WH_GETMESSAGE hooks
    U->>Q: qt_GetMessageHook(HC_ACTION, PM_REMOVE, &msg 0x401)
    Q->>D: wakeUps = 0
    D->>U: next wakeUp() posts 0x401 again
    end
```

## The fix

`GetMessage` and `PeekMessage` now call the `WH_GETMESSAGE` hooks after
they have written the message to the caller's `MSG`, with `wParam` set to
`PM_REMOVE` or `PM_NOREMOVE` as Windows does, and `lParam` pointing at that
`MSG` (a hook may change it). Hooks set for one thread (the fourth argument
of `SetWindowsHookEx`) run only for that thread's messages; OTW used to
ignore that argument and call every hook for everyone, so the hook record
now keeps the thread it was set for.

A unit test pins it down without any real program: a fake thread sets a
`WH_GETMESSAGE` hook, posts itself a message, and checks that
`PeekMessage(PM_NOREMOVE)` calls the hook with `[HC_ACTION, 0, &msg]`,
`PeekMessage(PM_REMOVE)` with `[HC_ACTION, 1, &msg]`, an empty queue calls
nothing, another thread's `PeekMessage` calls nothing, and nothing is
called after `UnhookWindowsHookEx`.

With that, Continue closes the dialog, both in the headless test runner and
in OTW booted in a VM from the Start menu, and VLC's cone appears in the main
window, which is also drawn from Qt's posted events.

## A second, smaller one: the test script stalled

To test this headless, OTW's runner plays a script of input (`OTW_INPUT`:
move, press, release, wait N seconds, screenshot, quit). After the hook fix,
the script stopped at its first `t 60` (wait a minute). VLC's interface
thread was asleep in `MsgWaitForMultipleObjectsEx(INFINITE)`, and VLC's
first thread waited for it. The runner only fed the next script step when a
thread asked for a message. A wait step brings no message, so nothing ever
asked again. Now the scheduler's "is this waiting thread ready?" check also
feeds a script step that is due, for a thread that waits for messages. The
input it brings then wakes the thread as real input would.

## What it teaches

- A hook type can carry part of a framework's control flow, not just extras.
  Qt 5's event loop does not work without `WH_GETMESSAGE`; it is not just
  there for debugging tools.
- "Delivered" is not "handled". The message trace looked perfect. The
  answer was in how many times one private message was posted: once.
- A one-shot flag reset in a callback the host is meant to call is a
  common shape. When a reimplementation skips the callback, the first
  occurrence works and every later one silently does nothing.

(A later crash on bare metal, which happens only when VLC's threads run in
parallel on several CPUs, is tracked separately in #137.)
