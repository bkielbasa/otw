---
title: "The low bits of a handle: three Windows rules a second copy of a Qt app needs"
date: 2026-12-15
issue: [35]
tags: [kernel32, user32, qt, processes, emulation, debugging]
description: "A Qt single-instance app whose second copy never got through: odd event handles read as 'no completion packet', an overlapped read that left its event set, and AttachThreadInput as the key to the foreground."
---

Many desktop apps let only one copy run. Start a second copy and it finds
the first, hands it the command line (often a file to open), and exits.
The first copy opens the file and brings its window forward. Qt apps
usually get this from the `SingleApplication` library. It uses a shared
memory block to find the first copy, a `QLocalServer` (on Windows, a named
pipe) to hand over the message, and `SetForegroundWindow` to come forward.

In OTW, our Win32 reimplementation, a second NotepadNext did none of this.
It hung for a while, gave up, and the first copy never moved. The handover
needs three Windows rules that no API documentation spells out next to the
call that depends on them. Anyone writing an emulator, a compatibility
layer or a test double for Win32 I/O will meet them sooner or later.

## The handshake

`SingleApplication` talks over the pipe in small steps: a header, an ack,
a body, an ack, then the message. Both ends use Qt's `QWindowsPipeReader`.
It issues overlapped `ReadFile` calls and waits for the `OVERLAPPED`'s event
through a thread-pool wait (`CreateThreadpoolWait`/`SetThreadpoolWait`):

```mermaid
sequenceDiagram
    participant S as Second copy
    participant P as Named pipe
    participant F as First copy (pool wait on hEvent)
    F->>P: CreateNamedPipeW, ConnectNamedPipe (overlapped, hEvent)
    S->>P: CreateFileW (connect)
    P-->>F: hEvent set: pool callback, GetOverlappedResult
    S->>P: WriteFile header (8 bytes)
    F->>P: ReadFile (done at once: hEvent set)
    F->>P: ReadFile again (pending)
    F->>P: WriteFile ack '\n'
    S->>P: WriteFile body (55 bytes)
    P-->>F: hEvent set: pool callback, GetOverlappedResult
    F->>P: WriteFile ack
    S->>P: WriteFile message, exit 0
    F->>F: open the file, SetForegroundWindow
```

OTW broke three of these arrows in turn.

## 1. A handle with bit 0 set is not a handle

With API tracing on, the first copy's `ConnectNamedPipe` used event handle
`0x20d`. When the client connected, OTW's completion code logged:

```
complete 0x88b648: event 0x20d
```

It then set event `0x20c`. The pool thread waiting on the real event never
woke.

The code that did that was correct, as far as it went. The documentation
of `GetQueuedCompletionStatus` says that if the low bit of
`OVERLAPPED.hEvent` is set, the completion is *not* queued to the I/O
completion port. Programs set that bit on purpose
(`hEvent = (HANDLE)((ULONG_PTR)event | 1)`), so the event is
`hEvent & ~1`. The real bug was elsewhere: OTW handed out handles one
apart (`0x20b`, `0x20c`, `0x20d`...). On Windows, kernel handles are always
multiples of 4. The two low bits are free, and the API relies on that:
the completion-port flag uses bit 0, and console handles used to be marked
by their low bits too. An odd handle number is a value Windows never makes,
so when the app's own handle is read under the documented convention, a
different event gets signalled.

```
handle   0x20d = 0b10_0000_1101
                            ^^ Windows keeps these two bits zero
hEvent & ~1 = 0x20c  -> a different event (or none)
```

**Fix:** kernel object handles now come from an allocator that steps by 4.
A unit test forces the counter to an odd value and checks that
`CreateEventW` still returns a multiple of 4. Another test checks that an
overlapped connect, completed by a client in another process, sets its
event even when the low bit is set.

## 2. Starting an overlapped operation resets its event

With the first bug gone, the handshake got as far as the second ack. The
first copy's pool callback then called `GetOverlappedResult` and got
`FALSE` with `ERROR_IO_INCOMPLETE` (996). Qt treats that as a broken pipe
and closed the socket. The second copy's next write got no ack and was
cancelled with `CancelIoEx`.

The trace showed why. Qt's reader reuses one `OVERLAPPED` and its event,
like this:

1. `ReadFile` completes at once (the header was already there). The I/O
   manager sets the event, as it does for any overlapped completion.
2. Qt calls `ReadFile` again. Nothing is waiting, so it returns
   `ERROR_IO_PENDING`.
3. Qt arms its pool wait on the event. In OTW the event was **still set**
   from step 1, so the callback fired at once and asked about a read that
   had not finished.

On Windows this cannot happen. Every overlapped `ReadFile`, `WriteFile`,
`ConnectNamedPipe` and `DeviceIoControl` resets `hEvent` when it *starts*.
The documentation of the `OVERLAPPED` structure says it once ("the system
sets the event to the nonsignaled state when a call to the I/O function
returns before the operation has been completed"), but real code doesn't
read like it depends on this. It does: anyone who reuses an `OVERLAPPED`
and waits on its event depends on the reset.

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Unset
    Unset --> Set: read 1 completes at once
    Set --> Unset: read 2 starts (Windows resets it)
    Set --> Set: read 2 starts (OTW before the fix)
    Unset --> Set: read 2's data arrives
```

**Fix:** the start of every overlapped pipe read, write and connect resets
the event, the same way Windows does. A unit test runs a read that completes at
once, then a read that has to wait, and checks that the event is unset
until data arrives.

## 3. The foreground goes to whoever shares the foreground's input

Now the second copy exited with code 0 and the first opened the file. But
its `SetForegroundWindow` returned `FALSE`, and the window stayed behind
the console. That was right as far as OTW's rules went. Windows only lets
a process take the foreground if it is the foreground process, was started
by it, was allowed by it (`AllowSetForegroundWindow`), or received the
last input. The first copy is none of those: it has been running in the
background.

NotepadNext's `bringWindowToForeground` uses an old trick:

```cpp
AttachThreadInput(GetWindowThreadProcessId(GetForegroundWindow(), NULL),
                  GetCurrentThreadId(), TRUE);
SetForegroundWindow(hWnd);
SetFocus(hWnd);
AttachThreadInput(..., FALSE);
```

`AttachThreadInput` joins two threads' input state: one input queue, one
focus, one active window. Windows decides foreground rights per input
queue, not per process. Once the background thread shares the foreground
thread's queue, it *is* on the foreground queue, so the rules let it
through. OTW had `AttachThreadInput` as a stub that returned `TRUE` and did
nothing, so the trick did nothing either.

**Fix:** OTW records which threads are attached, and a process whose thread
shares input with a thread of the foreground process may take the
foreground. Thread ids are system-wide in OTW, as on Windows, so an
attachment can name a thread in another process. A thread that ends
drops out of every attachment.

## What it teaches

- **Handles have structure.** Code that treats a `HANDLE` as an opaque
  number still assumes the two low bits are zero. If you hand out handles
  yourself (an emulator, a hooking layer, a mock), make them multiples
  of 4.
- **Overlapped I/O resets the event when an operation starts, not only
  when it finishes.** Programs that reuse an `OVERLAPPED` depend on it
  without saying so. A test double that only ever *sets* events will make
  thread-pool waits fire early.
- **Foreground rights belong to input queues.** `AttachThreadInput` is
  what turns "a background process wants the foreground" into "the
  foreground thread's queue wants it". An emulator that models the
  foreground rules has to model attachment too, or it blocks things real
  Windows allows.
- **Trace both ends.** Each bug showed up only as a timeout on the *other*
  side. Tracing the API calls of both processes, with thread ids,
  is what put each failure next to its cause.
