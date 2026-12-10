---
title: "A handler that returns into the system: callback chains as the thread's own code, and a wait that succeeded with nothing set"
date: 2026-12-09
issue: [245, 247, 274, 281]
tags: [concurrency, scheduling, kernel32, ntdll, audio, emulation, unicorn, testing]
description: "Console control handlers and waveOut callbacks were called from inside OTW's own code, where a thread cannot come off the CPU. Now each callback is entered as the thread's own code and returns into the OTW entry for the next one; the reproduction also showed the old code's wait did not hang but 'succeeded' with the event never set."
---

OTW runs unmodified Windows programs. The [previous
post](2026-12-09-a-callback-thread-that-was-still-a-callback.md) fixed a
thread that OTW starts in a program only to call the program back: IP
Helper's notification thread called Firefox's callback from Rust
(`call_guest_wide`), so the callback ran at a *callback level* of its
thread, above a host frame. On OTW's headless runner a thread at a
callback level cannot come off the CPU: the host frame under it has to
return first. When the callback waited for a lock held by a thread that was
itself lower down the same host stack (it had let the others run, nested
inside one of its calls), neither went on.

The fix there was simple because that thread makes one call: the entry
sets the thread's registers so the thread *goes on* in the callback, with
the thread's end as the return address. Two other built-in threads had the
same flaw (#245), and neither makes just one call:

- `OTW_CtrlRoutine`, the console's control-handler thread: it calls each
  `SetConsoleCtrlHandler` routine, last registered first, until one
  returns TRUE; then the C library's `signal(SIGINT)` handler; and if
  nothing takes the event, the process ends with `STATUS_CONTROL_C_EXIT`.
  Each step depends on what the last handler returned.
- `OTW_WaveCallbacks`, a `waveOut` device's callback thread (VLC's audio
  uses it): a loop that calls the `CALLBACK_FUNCTION` for every queued
  message (`WOM_OPEN`, `WOM_DONE` for each buffer, `WOM_CLOSE`), waits a
  little when the queue is empty, and ends after `WOM_CLOSE`.

## Returning into the system

Windows' own `CtrlRoutine` is a function in kernel32 that loops and calls
the handlers; it can, because nothing special sits under it. OTW's entry is
Rust, so the loop has to be inverted: the callback must *return into OTW*,
not be called from it.

OTW already has the piece that makes this work: every built-in entry
(`OTW_CtrlRoutine`, `OTW_WaveCallbacks`) is a thunk in the program's
address space that traps into the subsystem, and a thunk does not care
whether it was reached by a `call` or a `ret`. So the entry now does one
step per visit:

1. At the thread's first visit it notes where the thread started (the
   stack pointer at its entry, and the return address there: the thread's
   end) in a per-thread record.
2. If there is a callback to make, it builds a small frame below that
   start, with the *entry's own address* as the return address, and sets
   RIP (or EIP, or PC) to the callback, the arguments where the program's
   calling convention wants them.
3. The callback runs as the thread's own code. When it returns, the `ret`
   lands on the entry thunk, which traps again. The record says this is a
   return, not a start; RAX/EAX/X0 holds what the callback returned.
4. When the chain is done, the entry ends the thread as its start routine
   returning would: on at the thread's end, with RAX = 0.

```mermaid
sequenceDiagram
    participant K as OTW_CtrlRoutine (entry thunk)
    participant H2 as handler 2 (last set)
    participant H1 as handler 1
    participant E as thread end

    Note over K: first visit: record (start SP, end)
    K->>H2: RIP = handler 2, RCX = CTRL_C_EVENT, [RSP] = OTW_CtrlRoutine
    H2-->>K: ret, RAX = FALSE (record found: a return)
    K->>H1: RIP = handler 1, same frame
    H1-->>K: ret, RAX = TRUE
    K->>E: RIP = end, RSP = start + 8, RAX = 0
```

The frame sits 0x40 bytes below the thread's start: room for the return
address, the 32 bytes of x64 shadow space and a fifth argument (waveOut
callbacks take five: `hwo, uMsg, dwInstance, dwParam1, dwParam2`), and
RSP stays 8 mod 16 at the callback's entry, as the x64 ABI wants. A 32-bit
callback gets its stdcall arguments on the stack above the return
address; it does not matter whether it pops them (`HandlerRoutine` is
stdcall, the C library's signal handler is cdecl), because the entry takes
the stack pointer from its record, not from where the callback left it.
On ARM64 the return address goes in LR.

The wave thread uses the same trick, with a queue instead of a chain: each
visit polls the mixer, takes *one* queued message and enters the callback
with it; with nothing queued it comes off the CPU (or sleeps 2 ms) and the
same call is made again later; after `WOM_CLOSE` it ends.

All three threads, the IP Helper one included, now share one helper
(`win32::own_code`: `start`, `enter`, `returned`, `finish`), and the
records go when a thread ends, even inside a callback. Where a runner
cannot say where its thread is (no registers), the entry calls the
callbacks from Rust as before.

## The reproduction did not hang

To pin #245 against a real program, OTW's hand-assembled 32-bit console
test program `CTRLC.EXE` got a mode 4: a handler that sets a flag, then
`WaitForSingleObject(event, INFINITE)`; the main thread polls with
`Sleep(1)`, and once it sees the flag, sets the event. The Ctrl+C arrives
inside one of those `Sleep` calls, so the handler thread runs nested in it:
exactly the shape of #231.

On the old code the test **passed**. The thread trace said why:

```
api KERNEL32.dll!OTW_CtrlRoutine esp=0x1003fff0 ret=0x70011da4 args=[00000000] t=4156
[console] process 0x1034 thread 4156: ctrl event 0 to handler 0x401800
api KERNEL32.dll!WaitForSingleObject esp=0x1003ff54 ret=0x0040182a args=[00000201, ffffffff] t=4156
[thread] cannot suspend: running [4152, 4156], levels [268697584]
[thread] 4156 wait on [513]: nothing else can run; it succeeds
api KERNEL32.dll!SetEvent esp=0x001ffee4 ret=0x0040175e args=[00000201] t=4152
```

The handler could not come off the CPU (`levels` is not empty: it was
called from `OTW_CtrlRoutine`). The wait then reached a branch meant for
single-threaded programs: with no thread waiting to run and no other CPU,
"nothing could ever signal it", so the wait succeeds. But a thread *could*
signal it: 4152, the main thread, under 4156 on the host stack. The
handler went on as if the event were set, and only afterwards did the main
thread set it. Not a deadlock: a wrong answer, which is worse, because
nothing looks stuck.

So the test program now checks what it was told: the main thread writes
`signalled = 1` just before `SetEvent`, and the handler fails with code 43
if its wait succeeded before that. On the old code:

```
panicked at tests/console_ctrl_c_vm.rs:143:5:
assertion `left == right` failed: handler check failure code: 43
```

and on the new one the handler's wait comes off the CPU, the main thread
goes on and sets the event, and the wait, made again, ends; the handler
returns *into* `OTW_CtrlRoutine` (the `ret=0x00000000` visit: entered by a
`ret`, not a `call`), which ends the thread:

```
api KERNEL32.dll!OTW_CtrlRoutine esp=0x1003fff0 ret=0x70011da4 args=[00000000] t=4156
api KERNEL32.dll!WaitForSingleObject esp=0x1003ffa0 ret=0x0040182a args=[00000201, ffffffff] t=4156
api KERNEL32.dll!SetEvent esp=0x001ffee4 ret=0x00401768 args=[00000201] t=4152
api KERNEL32.dll!WaitForSingleObject esp=0x1003ffa0 ret=0x0040182a args=[00000201, ffffffff] t=4156
api KERNEL32.dll!OTW_CtrlRoutine esp=0x1003ffb4 ret=0x00000000 args=[00000000] t=4156
[thread] 4156 ran: Some(Exited(0)), now waits for None
```

```mermaid
stateDiagram-v2
    direction LR
    state "old: handler called from Rust" as old {
        [*] --> Nested: Ctrl+C inside main's Sleep
        Nested --> Stuck: WaitForSingleObject, cannot suspend
        Stuck --> FalseSuccess: no waiting thread, no other CPU
        FalseSuccess --> [*]: WAIT_OBJECT_0, event not set
    }
    state "new: handler is the thread's own code" as new {
        [*] --> Own: Ctrl+C inside main's Sleep
        Own --> OffCpu: WaitForSingleObject suspends
        OffCpu --> Ready: main sets the event
        Ready --> Returned: wait made again, handler returns into OTW_CtrlRoutine
        Returned --> [*]: thread ends
    }
```

VLC exercises the wave side. Its default audio output is WASAPI
(`mmdevice`), so OTW's VLC test never reached the wave thread; started
with `--aout=waveout`, 64-bit VLC 3.0.24 opens the device with a
function callback (`waveOutOpen(..., 0x40101c70, ..., 0x00030000)`,
`CALLBACK_FUNCTION`), writes 86 buffers and plays the clip to its end, in
three runs of three. The trace shows the thread's first visit with a
return address (the thread's end) and every later one entered by the
callback's `ret`, 0x38 bytes lower (the 0x40-byte frame, less the popped
return address):

```
api KERNEL32.dll!OTW_WaveCallbacks esp=0x4564ffb8 ret=0x700126f8 args=[000002d7] t=4152
api KERNEL32.dll!OTW_WaveCallbacks esp=0x4564ff80 ret=0x00000000 args=[000002d7] t=4152
api KERNEL32.dll!OTW_WaveCallbacks esp=0x4564ff80 ret=0x00000000 args=[000002d7] t=4152
```

## The wait that lied (#274)

The false success outlived the handler: any thread stuck at a callback
level, with the thread that would set its object under it on the host
stack, still got it. The branch is old. It came with the single-threaded
VM that ran Internet Explorer 5's setup, where an endless wait on
something no code in OTW would ever set (with one thread, nothing else
*could* set it) was better answered "signalled" than left to hang. The
check behind it, "no thread waits to run and no other CPU runs one", was
right then. Cooperative threads added a third kind of thread it never
learned about: one that is neither waiting nor running elsewhere, but
*suspended inside its own call* (`Sleep`, here), with the waiter running
nested on top of it.

```mermaid
flowchart TB
    subgraph host["host stack of the one emulated CPU"]
        direction TB
        A["thread 4152: Sleep → run_ready_threads → run_thread(4156)"]
        B["thread 4156: OTW_CtrlRoutine → handler (callback level)"]
        C["thread 4156: WaitForSingleObject(event, INFINITE)"]
        A --> B --> C
    end
    C -. "waiting_threads(): []<br/>others_running(): false" .-> Q{"alone?"}
    Q -- "old: yes → WAIT_OBJECT_0" --> L["lie: event never set"]
    Q -- "new: threads_beneath() = [4152] → no" --> W["wait on, say why once"]
```

The runners already knew: each keeps the list of threads it is running
nested (`running`, `[4152, 4156]` in the trace above). `GuestMemory`
now gives the ones under the running thread (`threads_beneath`), and the
check (`sync::alone`, also used by `NtWaitForKeyedEvent`, which had its
own copy) counts them. What should the waiter do instead? It cannot come
off the CPU: the handler's frames sit above a host frame, and 4152 goes
on only once `run_thread` returns. Unwinding the callback would throw away
the program's own frames. So there is no right answer it can give, only an
honest one: it waits on, printing once

```
[thread] 4156 waits on [513] for good: threads [4152] under it on the host stack may set it, but go on only once it returns, and it cannot come off the CPU (levels [268697584]) (#274)
```

and keeps looking, so that what *can* still set the object (another
process, a sound buffer finishing) ends it. A hang that says why is a
bug report; a wait that "succeeds" is a corrupted program that looks
healthy. A thread that is truly alone keeps the old answer. Unit tests pin
all three cases (nested and never set: no success; nested and set from
outside: success; alone: success as before), and fail on the old check.

### Alone is not "nobody can set it" (#281)

The old answer for a truly alone thread was still too generous. "No
other thread of this process can run" was taken to mean "nothing can ever
signal this". That held in the single-threaded VM the shortcut was written
for (IE5's setup, which waits for good on objects nothing in OTW sets),
but not for every object a thread can wait on. Some are set from outside
the process:

| What the wait is on | Who sets it |
|---|---|
| An event another process shares (`DuplicateHandle`) | that process's `SetEvent` |
| A completion port | another process's pipe end, or a job when a process in it ends |
| The event of an overlapped pipe read under way | the other end's `WriteFile` |
| A thread of another process (`CreateRemoteThread`) | its end |
| A waitable timer that is set | the clock, at its due time |
| The console's input | the user typing |

```mermaid
sequenceDiagram
    participant B as Process B (one thread)
    participant K as Kernel objects
    participant A as Process A
    B->>K: WaitForSingleObject(shared event, INFINITE)
    Note over B: no other thread of B can run
    K-->>B: before: WAIT_OBJECT_0 at once, event unset
    A->>K: SetEvent (50 ms later)
    K-->>B: now: woken, WAIT_OBJECT_0, auto-reset taken
```

For each of these the lone thread now parks and is woken (or looks
again) when the outside sets it. The shortcut stays only for objects
nothing but the process's own threads could set: its own events,
mutexes and semaphores, its own threads, a timer never set. A unit test
per row starts the wait in a process with one thread, sets the object
50 ms later from "outside", and checks the wait ended no sooner; each
failed on the old code with a wait that ended at once.

## NtQueryVirtualMemory and the wrong process (#247)

The same hang dump of #231 showed Firefox's launcher calling
`NtQueryVirtualMemory(0x201, ...)` on its *suspended child*, walking the
child's address space for a free region near a module. OTW ignored the
handle and answered with the launcher's own memory. It now asks the
process the handle names, as `VirtualQueryEx` already did: the request is
served by the child, which serves such requests while it waits to be
resumed. Two details came with it: the reply is the structure
`VirtualQuery` wrote (48 bytes for `MEMORY_BASIC_INFORMATION64`), not the
room it was given, so a 0x30-byte buffer is enough; and a too-short
buffer gives `STATUS_INFO_LENGTH_MISMATCH`, another class
`STATUS_INVALID_INFO_CLASS`.

## What it teaches

- A loop that calls into a program from system code can be turned inside
  out: let each call return *into* the system's entry, and keep the loop's
  state per thread. The program's code then never has a system frame
  under it, which is what lets a thread block.
- A thunk does not know whether it was called or returned to. That is all
  the "trampoline" needs.
- When a reproduction of a deadlock passes, read the trace before
  believing it: here the deadlock had been papered over by a heuristic
  that answered "signalled" for an object nobody had signalled. Make the
  test check the fact the program depends on (the event was really set),
  not just that it finished.
