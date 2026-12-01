---
title: "No key was dropped: GetKeyState, MsgWaitForMultipleObjects, and two Firefox input bugs that weren't where they looked"
date: 2026-11-30
issue: [70, 71]
tags: [input, user32, firefox, debugging]
description: "Why Ctrl+L became a plain l and Firefox looked hung: GetKeyState must follow the messages a thread takes, and MsgWaitForMultipleObjects counts as waiting for messages."
---

Two bugs were reported together while checking Firefox on OTW's bare-metal
desktop: keys typed quickly were "lost", and the close button did not
close Firefox. Both looked like input being dropped. Neither was.

## Bug 1: "keys typed quickly are lost"

**Report (#71).** Ctrl+L and text sent quickly through QEMU's QMP often did
not reach Firefox. One try kept only `ht` of a typed URL, so Firefox searched
instead of navigating.

**Tracking it down.** The first step was to see where each key actually
went. A new trace, `OTW_TRACE_INPUT` (commit 03187b1), names the window and
class each key message is made for, the thread that takes it, and every
`SetFocus`. A test page that logged `keydown`/`keypress` showed the result:
on bare metal, **every key of a burst-typed line arrived**. What went
astray after Ctrl+L went to the page, because the Ctrl+L had turned into a
plain `l`.

**Root cause.** Windows keeps two keyboard states, and OTW kept one:

- the **asynchronous** state (`GetAsyncKeyState`), which follows the
  physical keyboard;
- the **per-thread input** state (`GetKeyState`, `GetKeyboardState`), which
  changes only as the thread *takes key messages from its queue*.

A program handling `WM_KEYDOWN` for `L` asks `GetKeyState(VK_CONTROL)` and
must get the answer as of that key, not as of now.

OTW converts the desktop's raw input into messages lazily. Firefox, after
each key, does a filtered `PeekMessage` looking for the `WM_CHAR`, and that
converts everything waiting into messages at once. OTW updated its single
key state as each event became a message. So for the burst
*Ctrl down, L down, L up, Ctrl up*, by the time Firefox handled the `L`,
all four had become messages, and `GetKeyState` already said Ctrl was up.
Firefox also saw Shift and Ctrl reported up on their own `WM_KEYDOWN`s.

```mermaid
sequenceDiagram
    participant D as Desktop input
    participant O as OTW (the thread's queue)
    participant F as Firefox's thread
    D->>O: Ctrl down, L down, L up, Ctrl up (one burst)
    F->>O: GetMessage
    O-->>F: WM_KEYDOWN VK_CONTROL
    F->>O: PeekMessage, filtered for WM_CHAR
    Note over O: turns everything waiting into messages:<br/>L down, L up, Ctrl up
    Note over O: before: the single key state now says Ctrl up
    F->>O: GetMessage
    O-->>F: WM_KEYDOWN 'L'
    F->>O: GetKeyState(VK_CONTROL)
    alt before 0a05fb5: one state, followed as input became messages
        O-->>F: up
        Note over F: a plain "l", typed into the page
    else after: the thread's state, followed as it takes messages
        O-->>F: down
        Note over F: Ctrl+L, focus to the address bar
    end
```

**Fix (commit 0a05fb5).** A new module, `src/win32/keystate.rs`, keeps both
states, as Windows does:

```rust
//! Windows keeps two: the physical (asynchronous) state, which follows the
//! keyboard as its keys go down and up (`GetAsyncKeyState`), and the state
//! of a thread's input (`GetKeyState`, `GetKeyboardState`), which changes
//! only as the thread takes key messages from its queue.
```

- `GuiState::async_keys` is set as input becomes messages. It answers
  `GetAsyncKeyState`, the `MK_` flags, and Alt/Ctrl for a message made now.
- `GuiState::keys` is set as the thread takes key messages from the queue.
  It answers `GetKeyState`, `GetKeyboardState`, accelerators and controls.
- Mouse buttons, and keys a modal loop takes straight from the input with
  no message, change both at once. A key held down toggles once.

```mermaid
flowchart LR
    IN["desktop input"] -- "becomes a message" --> Q["thread's message queue"]
    Q -- "thread takes the key message" --> P["program's WM_KEYDOWN handler"]
    IN -. "sets, as it becomes a message" .-> A["async_keys<br/>GetAsyncKeyState, MK_ flags"]
    Q -. "sets, as the thread takes it" .-> K["keys<br/>GetKeyState, GetKeyboardState,<br/>accelerators, controls"]
```

A remaining delay before Firefox moves focus to the address bar was split
out to its own issue.

## Bug 2: "the close button does not quit Firefox"

**Report (#70).** Clicking Firefox's close button did not end it within
45 s; a second click brought up OTW's "Firefox is not responding" dialog.
It happened with Direct3D 11 off too, so it was not the new graphics code.

The investigation found three separate things.

**1. The scripted click was a drag.** The test harness moved the pointer
with one relative QMP event (`qmp.py home; qmp.py rel 1265 24; qmp.py
click`). QEMU's PS/2 mouse queue held only part of that movement; the rest
was delivered with the button events. `OTW_TRACE_INPUT` showed it:

```
Left down at 635,24 ... Left up at 1143,24
```

a drag across the tab strip, not a click on the close button. Moving in
steps of at most 50 px and pausing before clicking hit the button, and the
window closed within a few seconds. A harness bug, not an OTW one.

**2. "Not responding" was wrong.** OTW marks a window hung, as
`IsHungAppWindow` does, when its thread has not looked for messages for
5 s. The heartbeat was updated by `GetMessage` and `PeekMessage`. But
Firefox's idle threads do not sit in `GetMessage`; they wait in
`MsgWaitForMultipleObjects(Ex)`. A thread blocked there kept the heartbeat
of its last `PeekMessage`, so after five seconds of idling its windows
counted as hung, and the user's click went to the "not responding" dialog
instead of Firefox.

```mermaid
sequenceDiagram
    participant T as Firefox's idle thread
    participant O as OTW
    participant U as User's click
    T->>O: PeekMessage (heartbeat updated)
    T->>O: MsgWaitForMultipleObjects (blocks)
    alt before d3489ec
        Note over O: heartbeat stays at the last PeekMessage
        Note over O: 5 s later: its windows count as hung
        U->>O: click on Firefox's window
        O-->>U: "Firefox is not responding" dialog
    else after
        Note over O: counts as waiting for messages while it blocks
        U->>O: click on Firefox's window
        O-->>T: the click, MsgWaitForMultipleObjects returns
    end
```

Fix (commit d3489ec): as in `GetMessage`, a thread counts as waiting for
messages for as long as `MsgWaitForMultipleObjects` blocks, and looks for
them again when it returns. Unit test:
`procs::tests::a_thread_waiting_in_msg_wait_for_multiple_objects_answers`.

**3. The process lingers after its window closes.** With
`toolkit.asyncshutdown.log` on, `quit-application` started and finished and
two content processes exited, but the main process never reached
`profile-change-net-teardown`. About a minute later Firefox's own watchdog
killed it:

```
RunWatchdog: Shutdown hanging at step AppShutdownConfirmed ... (no nested event loop active)
```

Gecko's message loop quits from `DoIdleWork`, that is, only when the main
thread finds no pending event, and on OTW the main thread stayed busy
(remote-settings syncing, hundreds of IndexedDB blobs, a file writer at
about 6 writes/s). This was not a regression and was split into its own
issue; it is still open, so there is no ending for it here.

## What it teaches

- **"Lost input" is often wrong input state.** Before changing any queue,
  trace where each event goes. Here every key arrived; only the modifier
  state attached to it was wrong.
- **`GetKeyState` is synchronous with the queue, not the keyboard.** Any
  system that turns input into messages lazily, or in batches, has to keep
  the two states apart, or programs that peek ahead will see the future.
- **A message pump is not only `GetMessage`.** Hang detection, foreground
  activation heuristics and similar bookkeeping must treat
  `MsgWaitForMultipleObjects(Ex)` (and `WaitMessage`) as "waiting for
  messages", because modern programs idle there.
- **Check the harness.** A relative mouse move split across PS/2 packets
  turned a click into a drag, and the first finding of the close-button bug
  was about the test, not the system.
