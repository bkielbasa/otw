---
title: "A wait that asked a different question: why a WinForms app outlived its window"
date: 2026-12-15
issue: [440]
tags: [concurrency, locking, user32, dotnet, debugging]
description: "A GetMessage call filtered to one window checked whether the thread had any message before it slept, found keystrokes left behind for a window already destroyed, and looked again at once, for good, holding the lock every other thread needed. The check before a sleep has to ask the same question as the take after it."
---

Nearly every blocking API is built as a loop of two steps: *is there
something for me?* If so, take it and return. If not, sleep until
something might have changed. The two steps are often written separately,
and they can drift apart. If the check says "yes" to something the take
then refuses, the loop never sleeps. It spins, and if it holds a lock
while it spins, nothing else gets to run.

This post is about one such drift in OTW's `GetMessage`. A .NET 8
WinForms program closed its window when Escape was pressed and then never
exited. It happened only on OTW's bare-metal kernel, where each thread of
a program runs on a CPU of its own. In the headless test runner the same
program exited within a second.

## The symptom

The program (OtwForms, a small WinForms test app) started, drew its window
and took clicks. On Escape the window and its taskbar button went away.
The serial log never printed the line the kernel writes when a process
ends (`OtwForms.exe exited with ...`). The log's periodic status report
showed something stranger: after Escape the reports stopped as well.

## Making the report talk

The status report first takes each process's lock (OTW has one lock per
process for its Win32 subsystem state). It waited for that lock, and so
the report went silent at the moment it was needed most. The report now
tries for the lock for 200 ms and, if the lock is still taken, says who
holds it. The lock already records where it was taken (a
`#[track_caller]` location) and what the holder was doing. The next run
printed:

```
OTW kernel: [threads] OtwForms.exe: its lock is held by Some(ThreadId(17)) 1 deep,
  taken at Some(Location { file: ".../win32/sync.rs", line: 2049, column: 5 }),
  in USER32.dll!GetMessageW
```

Thread 17 is .NET's `Microsoft.Win32.SystemEvents` thread. It owns a
hidden "broadcast" window and pumps messages for it with
`GetMessageW(&msg, broadcastWindow, 0, 0)`. Line 2049 is where a parked
`GetMessage` takes the lock back after it sleeps. The sampling profiler
showed what the thread did once it had the lock: over ten seconds the
heap counted about 72 million allocations attributed to `GetMessageW`.
The thread was not blocked. It was spinning inside `GetMessage`, and it
held the lock the whole time. The main thread had returned from `Main`
and needed that lock for its next call on the way to `ExitProcess`. It
never got it.

## What it was spinning on

A one-off log line in the park printed what the thread's unfiltered
"anything for me?" check had found:

```
[i440] thread 4128 GetMessage MessageFilter { hwnd: 1052676, min: 0, max: 0 }:
  left posted ["0x101008:0x102 (window gone)", "0x101008:0x101 (window gone)"]
```

These are `WM_CHAR` and `WM_KEYUP` for window 0x101008, the control that
had keyboard focus in the form. The sequence is ordinary Win32:

```mermaid
sequenceDiagram
    participant K as Keyboard
    participant M as Main thread (form)
    participant Q as Message queues
    participant S as SystemEvents thread
    K->>Q: WM_KEYDOWN Esc (focus window 0x101008)
    M->>Q: GetMessage takes WM_KEYDOWN
    M->>Q: TranslateMessage posts WM_CHAR for 0x101008
    K->>Q: WM_KEYUP Esc for 0x101008
    M->>M: DispatchMessage: the form closes,<br/>0x101008 is destroyed
    M->>M: Application.Run returns, Main returns
    Note over Q: WM_CHAR and WM_KEYUP for the gone window stay queued
    loop for ever, lock held
        S->>Q: anything for thread 17? (any window)<br/>yes: two messages
        S->>Q: take one for the broadcast window?<br/>none
    end
    M--xS: needs the lock to exit: waits for ever
```

Translating the Escape keydown queues a `WM_CHAR`. The key-up arrives
later. By then the keydown has closed the form and destroyed the focused
control. Nothing will ever take those two messages. OTW treats a message
for a window that no longer exists as belonging to any thread, because no
window is left to say which thread owns it. For thread 17 the check
therefore said "you have messages".

OTW's `GetMessage` loop, simplified:

```rust
loop {
    if let Some(m) = take_matching(hwnd_filter, min, max) { return m; }
    // ... timers, paint, input ...
    park_for_messages(thread);       // sleeps without the lock...
}

fn park_for_messages(thread) {
    if messages_for(thread) { return; } // ...unless *any* message is waiting
    unlocked(|| park(until_next_timer_or_10ms));
}
```

`take_matching` applies the caller's filter: the broadcast window only.
`messages_for` does not. With a message the filter leaves out and the
check counts, `park_for_messages` returns at once without letting go of
the lock, `take_matching` finds nothing, and the loop goes round again.
A due timer of another window caused the same spin: the park's sleep time
came from "the thread's next timer", which was already overdue, so the
sleep was 0 ms.

## Why only on bare metal

On the headless runner a waiting thread does not park. Its idle step
pumps the host and sleeps 1 to 10 ms *without the lock*. Thread 17 still
looped there, but it gave the lock up on every round, so the main thread
got through `ExitProcess` and the process ended. On bare metal, the
park's early return skipped the only place where the loop ever released
the lock.

## The fix

The check before the sleep now asks the take's question. `GetMessage`
passes its filter (window, first and last message number) to the park.
The park counts only messages the filter would take, plus what
`GetMessage` handles whatever the filter: messages sent from other
threads, raw input waiting to be routed, and `WM_QUIT`. The park sleeps
until the next timer *of the filtered window*, not the thread's next
timer:

```rust
pub fn messages_for_filter(gui, now, thread, filter) -> bool {
    posted_or_queued.any(|m| owned_by(m.hwnd, thread) && matches_filter(m, filter))
        || thread_posted.any(|(t, m)| t == thread && matches_filter(m, filter))
        || sent_to(thread) || callbacks_answered(thread)
        || input_waits_for(thread) || quit_for(thread)
        || timers.any(|t| t.due <= now && timer_for(t, thread) && filter.takes_timer(t))
}
```

With that change the SystemEvents thread sleeps without the lock. The main
thread exits, and the kernel logs `OtwForms.exe exited with 0` about a
second after Escape. Two unit tests pin the fix down. In the first, a
`GetMessage` for one window, with another window's message and an
overdue timer of another window queued, must let a second thread take
the process lock while it waits. It must look at the queue no more often
than the park interval allows, return its own window's `WM_TIMER`, and
leave the other message in place. The second test checks the predicate
directly.

## What it teaches

- **A wait loop's "ready?" check and its "take" must ask the same
  question.** If the check is broader than the take, the loop busy-waits.
  If it is narrower, the loop sleeps through work it could have done.
  Filtered waits are where the two most easily differ: `GetMessage` with
  a window or a message range, `select`/`epoll` on a subset, a condition
  variable whose predicate is written once in `wait_while` and again in
  the consumer. The safest design has one function that both decides and
  takes.
- **A spin inside a lock looks like a deadlock from outside.** Every other
  thread was "waiting for the lock", which suggested a lost wake-up. The
  allocation counter (72 million allocations attributed to one API call)
  showed that the holder was busy, not blocked.
- **Diagnostics must not take the lock they report on.** The status
  report waited for the very lock that was stuck, so the evidence stopped
  at the moment it mattered. A bounded try followed by "who holds it,
  taken where" found the culprit in one run.
- **Leftover messages are normal.** A keystroke that destroys its target
  window leaves that key's `WM_CHAR` and `WM_KEYUP` in the queue. Any
  code that owns a message loop, whether an OS, a compatibility layer or
  a UI toolkit, has to cope with messages for windows that no longer
  exist.
