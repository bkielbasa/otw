---
title: "A timed-out SendMessageTimeout takes its message back: what Windows does with messages between threads, measured"
date: 2026-12-18
issue: [846, 847, 857, 871]
tags: [user32, concurrency, testing, emulation]
description: "What happens to a window message when SendMessageTimeout gives up? Not what most code assumes: Windows withdraws it, a timeout of 0 means no timeout, SMTO_ABORTIFHUNG fails without setting an error, and InSendMessage stays TRUE after ReplyMessage. And a hung thread is not hung for SendMessageTimeout while its process is still starting. A small C program run on a real Windows machine, and the rules it printed."
---

`SendMessage` to a window of another thread is a remote procedure call: the
caller sleeps, the window's thread runs the window procedure the next time
it looks for messages, and the result travels back. `SendMessageTimeout` is
the same call with a way out. The documentation says what it returns when
the time runs out (0, with `GetLastError` giving `ERROR_TIMEOUT`). It does
not say what becomes of the message.

That question matters to anyone who writes the receiving side, and to
anyone who reimplements the API (an emulator, a compatibility layer, a
test double). There are two plausible answers:

1. The message stays queued. The receiver runs it whenever it wakes up,
   and the result is thrown away. Then every timed-out send is a
   time bomb: a `WM_COPYDATA` whose buffer the sender freed long ago, a
   command executed minutes after the user gave up on it.
2. The message is withdrawn.

I assumed the first, as did the task description I was working from. The
honest way to find out is to ask Windows.

## Asking Windows

None of this project's machines runs Windows, but a GitHub Actions
`windows-latest` runner does. A small C program, built with `cl` for x64
and x86, has two threads with a window each. The receiver can be told to
stop looking for messages for a while (`Sleep` outside any procedure),
to be busy inside a window procedure, or to leave. The window procedure
prints `InSendMessage()`, `InSendMessageEx(NULL)` and what `ReplyMessage`
returns. The sender prints each call's return value, `GetLastError()`
(set to 0xDEAD = 57005 beforehand, to see whether the call touched it),
`*lpdwResult`, and how long the call took, rounded to what it was close
to, so that two runs print the same text.

The case that settles the question:

```
not looking: SendMessageTimeout SMTO_NORMAL 300 ms
not looking: returned 0, error 1460, result 0, at the timeout
not looking: the receiver looks again
```

The receiver slept 1500 ms, the sender gave up after 300, and when the
receiver went back to `GetMessage` its procedure printed nothing. The
message was gone. Sending twice with a timeout, then `SendNotifyMessage`
and `PostMessage`, and only the last two arrive:

```
not looking: SendMessageTimeout twice, 300 ms each, then SendNotifyMessage and PostMessage
  receiver: M_PROBE InSendMessage=1 InSendMessageEx=0x2
  receiver: M_PROBE InSendMessage=0 InSendMessageEx=0
```

It is different once the receiver has *begun* the message. A procedure
that takes 1500 ms, sent with a 300 ms limit:

```
slow procedure: SendMessageTimeout SMTO_NORMAL 300 ms
slow procedure: returned 0, error 1460, result 0, at the timeout
  receiver: M_SLOW's end InSendMessage=1 InSendMessageEx=0x9
  receiver: ReplyMessage=0, then InSendMessage=1 InSendMessageEx=0x9
```

The procedure runs to its end. It can tell that nobody is waiting:
`InSendMessageEx` now has `ISMEX_REPLIED` (8) beside `ISMEX_SEND` (1), as
if it had called `ReplyMessage` itself, and its own `ReplyMessage` is
refused.

```mermaid
sequenceDiagram
    participant S as sender thread
    participant Q as receiver's queue
    participant R as receiver thread
    Note over R: not looking for messages
    S->>Q: SendMessageTimeout(M, 300 ms)
    Note over S: waits
    S-->>Q: 300 ms: withdraws M
    Note over S: returns 0, ERROR_TIMEOUT
    R->>Q: GetMessage
    Note over R: M is not there
    S->>Q: SendMessageTimeout(M2, 300 ms)
    R->>Q: GetMessage
    Q->>R: M2: procedure starts (ISMEX_SEND)
    S-->>R: 300 ms: stops waiting
    Note over S: returns 0, ERROR_TIMEOUT
    Note over R: procedure goes on (ISMEX_SEND | ISMEX_REPLIED), result dropped
```

## The rest of what it printed

The same program settled a list of things the documentation leaves open
or that are easy to get wrong. All of it is from Windows Server 2025
(10.0.26100), 64-bit and 32-bit alike.

**A timeout of 0 is no timeout.** `SendMessageTimeout(..., SMTO_NORMAL,
0, ...)` to a thread that slept 1500 ms came back after 1500 ms with 1
and the procedure's result. Code that passes 0 meaning "don't wait" waits
forever on a hung window.

**`SMTO_ABORTIFHUNG` fails without an error code.** To a thread that had
not looked for messages for 6 s, the call returned 0 at once, and
`GetLastError()` was still 57005. A caller that tells a timeout from an
invalid window by `GetLastError() == ERROR_TIMEOUT` sees neither. The
flag is also only consulted as the message is sent: with a 7 s limit, to
a thread that stopped responding during the wait, the call returned at
7 s, not at the 5 s mark where the thread became "hung".

**"Hung" means five seconds without looking, not five seconds idle.** A
thread blocked in `GetMessage` for 6 s is not hung (`IsHungAppWindow` 0,
`SMTO_ABORTIFHUNG` delivers). A thread in `Sleep(10000)`, or inside a
long window procedure, is after 5 s.

**`SMTO_NOTIMEOUTIFNOTHUNG` waits until the thread is hung, and leaves a
trap.** With a 300 ms limit and a receiver busy for 1500 ms the call
waited the 1500 ms and returned 1 with the right result, and with
`GetLastError()` equal to `ERROR_TIMEOUT`. The time limit ran out
inside, set the error, and the wait went on. Checking the error without
checking the return value first reports a timeout that did not happen.
If the receiver stays busy, the call ends when the 5 s make it hung:
0 and `ERROR_TIMEOUT` "after about 5 s".

**`SMTO_BLOCK` really blocks.** A thread waiting in `SendMessage` or
`SendMessageTimeout` normally still runs window procedures for messages
other threads send it, which is what keeps two threads that send to each
other from deadlocking. With `SMTO_BLOCK` it does not: the receiver's
procedure sent a message back to the sender's window with a 500 ms
limit, got 0 and `ERROR_TIMEOUT`, and (the first rule again) the sender
never saw that message afterwards.

**A receiver that goes away.** If the window is destroyed, or its thread
exits, while the sender waits (with the message begun or not):
`SendMessage` returns 0 and leaves the last error alone;
`SendMessageTimeout` returns **1** with a result of 0, a success;
only with `SMTO_ERRORONEXIT` does it return 0, and the error is
`ERROR_INVALID_WINDOW_HANDLE`.

**`InSendMessageEx` by kind of message**, inside the receiving procedure:

| sent with | before `ReplyMessage` | `ReplyMessage` returns | after |
| --- | --- | --- | --- |
| `SendMessage`, `SendMessageTimeout` (other thread or process) | `ISMEX_SEND` (1) | TRUE, then FALSE | 9 |
| `SendMessageCallback` | `ISMEX_CALLBACK` (4) | TRUE, then FALSE | 0xC |
| `SendNotifyMessage` | `ISMEX_NOTIFY` (2) | TRUE every time | 2 |
| `PostMessage`, or any send from the same thread | 0 | FALSE | 0 |

Three details in there. `InSendMessage()` stays TRUE after
`ReplyMessage`: it is "was this sent by another thread", not "is someone
waiting"; use `InSendMessageEx` and test `ISMEX_REPLIED` for the second
question. `ReplyMessage` inside a `SendNotifyMessage` message returns
TRUE although there is nobody to reply to. And the flags belong to the
*thread's current sent message*, not to the procedure invocation: a
`SendMessage` the procedure makes to its own thread's window, and a
posted message it dispatches from a nested `PeekMessage` loop, both see
the outer message's flags.

With `ReplyMessage`, the sender is released with the reply value while
the procedure keeps running; the procedure's own return value goes
nowhere, and a `SendMessageCallback` callback receives the reply value
too.

## The same thread, hung for one caller and not for another

The receiver so far was a thread of the sender's own process. Moving it
to a second process changed nothing about time limits, `SMTO_BLOCK` or
`SMTO_ERRORONEXIT`, but the two "hung" flags stopped working. The
receiving thread had been in `Sleep` for 6 s, and the sender asked first:

```
not responding: IsHungAppWindow=1
not responding: SendMessageTimeout SMTO_ABORTIFHUNG 1000 ms
not responding: returned 0, error 1460, result 0, at the timeout
not responding: SendMessageTimeout SMTO_NORMAL 300 ms
not responding: returned 0, error 1460, result 0, at the timeout
not responding: SendMessageTimeout SMTO_NOTIMEOUTIFNOTHUNG 300 ms
not responding: returned 1, error 1460, result 0x100001111, when the receiver was free
```

`IsHungAppWindow` says the window is hung. `SMTO_ABORTIFHUNG` does not
abort: it waits its whole second and reports a timeout.
`SMTO_NOTIMEOUTIFNOTHUNG` does not give up on the hung thread: it waits
the remaining seconds until the thread looks again. Three runs, x64 and
x86, the same lines. The obvious conclusion, and the one first written
down here, was "from another process a hung thread counts as
responding".

It is wrong, and it was a later test that showed it. A program that
broadcasts to the windows of two processes, and on the side sends to one
window of a thread that had slept 6 s, printed for every pairing of
asking and receiving thread (own process, other process, first thread,
second thread):

```
the sender asks about the other process's first thread: IsHungAppWindow(QV)=1
the sender asks about the other process's first thread, to QV alone: SendMessageTimeout SMTO_ABORTIFHUNG 300 ms
the sender asks about the other process's first thread, to QV alone: returned 0, error 57005, result 0, at once
the sender asks about the other process's first thread, to QV alone: SendMessageTimeout SMTO_NOTIMEOUTIFNOTHUNG 300 ms
the sender asks about the other process's first thread, to QV alone: returned 0, error 1460, result 0, at the timeout
```

Hung, across processes, exactly as within one. Two programs, the same
calls, opposite answers; so the difference had to be in something
neither program printed. The first program got a numeric argument whose
bits each switched on one suspect, and the CI job ran it once per
combination:

| what was changed in the first program | still "responding"? |
| --- | --- |
| a registered message instead of `WM_APP + n`; 300 ms instead of 1000 | yes |
| other sends to the window before (it had been busy, slow, timed out) | yes |
| the asking process has a visible window and a message loop | yes |
| the receiving thread's window is shown | yes |
| the receiving process's first thread shows its window with `SW_SHOWNA` | yes |
| ... and waits once in `GetMessage(&msg, 0, WM_TIMER, WM_TIMER)` | yes |
| the receiving process's first thread creates a `WS_VISIBLE` window, calls `SetForegroundWindow` on it and waits in a plain `GetMessage` loop for 300 ms | **no: hung** |

With the last change alone the first program printed the second one's
answers:

```
not responding: IsHungAppWindow=1
not responding: SendMessageTimeout SMTO_ABORTIFHUNG 1000 ms
not responding: returned 0, error 57005, result 0, at once
not responding: SendMessageTimeout SMTO_NORMAL 300 ms
not responding: returned 0, error 1460, result 0, at the timeout
not responding: SendMessageTimeout SMTO_NOTIMEOUTIFNOTHUNG 300 ms
not responding: returned 0, error 1460, result 0, at the timeout
```

The receiving process of the first program was a test program in the
purest sense: its first thread made a window nobody ever saw and then sat
in `MsgWaitForMultipleObjects` and `PeekMessage`. My reading is that
Windows takes such a process for one that has not finished starting (the
state behind the arrow-with-hourglass cursor), and that
`SendMessageTimeout` from another process does not call a starting
process hung, whatever its threads do and for however long.
`IsHungAppWindow` makes no such allowance, which is why the two
disagreed; neither does a sender inside the process itself, which is why
the two-thread program of the first sections, just as windowless, saw
the flags work.

The last row changed three things at once, so the next runs changed one
at a time, and added the one suspect no flag could switch on: time.

| what the receiving process did before it was asked | still "starting"? |
| --- | --- |
| nothing | yes |
| waited in `GetMessage`, for one message or for any | yes |
| showed a window without activating it (`SW_SHOWNA`, or `WS_EX_NOACTIVATE` with `SW_SHOWNOACTIVATE`), with or without the `GetMessage` wait | yes |
| created a `WS_VISIBLE` window (which activates it), nothing else | **no** |
| the same from a thread that is not the first | **no** |
| kept its window hidden and called `SetActiveWindow` on it | **no** |
| nothing, asked 26.3 s, 28.4 s, 29.4 s, 30.4 s after it was created | yes |
| nothing, asked 31.4 s after it was created | **no** |
| nothing for 36 s, or took a message every half second for 36 s | **no** |

So the start ends when a window of the process is activated, whichever
thread owns it and whether or not anyone can see it; visibility is not
the point, and neither is `SetForegroundWindow` or waiting for messages.
Failing that it ends by itself, between 30.4 s and 31.4 s after the
process was created, however busy or idle the process was meanwhile.
`WaitForInputIdle`, the documented way to ask whether a process has
finished starting, was no help: for this receiver it returned
`WAIT_FAILED` with `ERROR_NOT_GUI_PROCESS` in every variant, before and
after the flip, so it does not read the same state.

```mermaid
stateDiagram-v2
    note left of Starting: as another process sees the receiver
    [*] --> Starting: process is created
    Starting --> Started: a window of the process is activated<br/>(any thread, shown or hidden)
    Starting --> Started: about 31 s have passed
    state Starting {
        [*] --> s1
        s1: thread silent for 5 s<br/>IsHungAppWindow = TRUE<br/>SMTO_ABORTIFHUNG waits the whole limit (ERROR_TIMEOUT)<br/>SMTO_NOTIMEOUTIFNOTHUNG waits for good
    }
    state Started {
        [*] --> s2
        s2: thread silent for 5 s<br/>IsHungAppWindow = TRUE<br/>SMTO_ABORTIFHUNG returns 0 at once, no error<br/>SMTO_NOTIMEOUTIFNOTHUNG gives up at the limit
    }
```

Two things follow for anyone outside this project. A watchdog that pings
a worker process with `SMTO_ABORTIFHUNG` and a long limit, counting on
the flag to keep it from blocking, blocks for the whole limit if the
worker hangs in its first half minute without having activated a
window (a windowless or message-only worker never does); with
`SMTO_NOTIMEOUTIFNOTHUNG` it blocks for as long as the worker does. And a
test helper process is not a small application: the first program's
result was reproducible on every run and on both architectures, and was
still a fact about the test program. What exposed it was a second
program built for another question that happened to overlap; what
explained it was changing one thing per run until the output flipped.

## What the emulator did, and does now

OTW implemented `SendMessageTimeout` as `SendMessage` plus storing the
result: it never timed out and always returned 1. `InSendMessage`
returned FALSE, `InSendMessageEx` 0, `ReplyMessage` did not exist, and
`SendNotifyMessage` to another thread waited like `SendMessage`. Now a
sent message carries an id; the sender's side can take it back by id
(removing it if the receiver has not begun, marking it replied if it
has), and the receiving thread keeps a small stack of "the sent message
I am inside", which is what `InSendMessageEx` reads and `ReplyMessage`
answers.

The program's output is committed as test data. The unit tests replay
the C program against the implementation: a test harness with the same
window procedure makes the same calls on simulated threads, prints the
same lines, and they are compared with the file, section by section, for
both pointer sizes. A test written from the documentation would have
encoded the wrong guess about withdrawn messages; one written from the
measurement cannot.

## What it teaches

- When the time runs out, the message is withdrawn if the receiver has
  not started it. A receiver does not need to defend against stale
  timed-out sends that it has not begun; it does need to cope with its
  sender having gone while it works, and `ISMEX_REPLIED` is how it can
  tell.
- Check `SendMessageTimeout`'s return value before `GetLastError()`:
  success can leave `ERROR_TIMEOUT` behind, and failure with
  `SMTO_ABORTIFHUNG` leaves nothing.
- A timeout of 0 is infinite.
- For behaviour the documentation leaves open, a 400-line C program on a
  CI runner is cheaper than an argument, and its output is a test.
- A measurement is of the program that made it. When two measurements of
  "the same" call disagree, bisect the programs: one switch per run until
  the answer flips.
