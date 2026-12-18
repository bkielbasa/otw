---
title: "A timed-out SendMessageTimeout takes its message back: what Windows does with messages between threads, measured"
date: 2026-12-18
issue: [846, 847]
tags: [user32, concurrency, testing, emulation]
description: "What happens to a window message when SendMessageTimeout gives up? Not what most code assumes: Windows withdraws it, a timeout of 0 means no timeout, SMTO_ABORTIFHUNG fails without setting an error, and InSendMessage stays TRUE after ReplyMessage. A two-thread C program run on a real Windows machine, and the rules it printed."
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
