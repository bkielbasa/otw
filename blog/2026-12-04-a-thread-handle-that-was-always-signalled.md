---
title: "A thread handle that was always signalled: how VLC's Qt interface lost its thread data 13 ms after making it"
date: 2026-12-04
issue: [137, 126]
tags: [kernel32, user32, qt, concurrency, debugging]
description: "VLC crashed on bare metal on the first click into its menu bar, with a garbage pointer read through Qt's thread-local data. It was not a data race in the kernel: a copied GetCurrentThread() pseudo handle that every wait saw as signalled made Qt free a live thread's data, and OTW had run Qt's window procedure on the wrong thread to begin with."
---

After [VLC 3.0.24 started on OTW](2026-12-04-a-function-kernel32-does-not-have.md)
and its first-start dialog [took the Continue click](2026-12-04-qt-wakes-itself-from-a-hook.md),
one problem was left. On bare metal (a QEMU machine with 8 CPUs), the next
click into the main window, opening the **Media** menu, ended VLC with an
access violation. The same clicks in OTW's headless runner worked.

```
OTW kernel: access violation at 0x1860845c (0x20000000a)
[eh] at libqt_plugin.dll+0x86845c; stack ... libqt_plugin.dll+0x9d91dd
[eh] code [48, 8b, 71, 08, ...] rax 0x200000002 rcx 0x200000002 ...
OTW kernel: its last calls: ... msvcrt.dll!free, msvcrt.dll!free, msvcrt.dll!free ...
```

The bare-metal kernel runs a 64-bit program's threads in parallel, each on
its own CPU. The headless runner runs them one at a time. The crash came
after bursts of `free` from several threads. So the first guess was a race
somewhere in what the threads share: the C runtime's heap, a lock-free fast
path, TLS bookkeeping. The guess was wrong, and the path to the real cause
is the useful part of this post.

## What the crashing code does

Qt 5 is linked statically into `libqt_plugin.dll`. Disassembling around the
fault:

```
QWindowsContext::windowsProc (+0x9d9110):
  call  +0x8681a0             ; QAbstractEventDispatcher::instance(nullptr)
  test  rax, rax
  je    ...
  mov   rcx, rax
  call  +0x868450             ; dispatcher->filterNativeEvent(...)

QAbstractEventDispatcher::instance (+0x8681a0), thread == nullptr:
  mov   ecx, 1
  call  +0x7409a0             ; QThreadData::current(true)
  mov   rax, [rax+0x40]       ; ->eventDispatcher

QThreadData::current (+0x7409a0):
  mov   ecx, [qt_tls_index]
  call  [TlsGetValue]
  ...                         ; null: new QThreadData (0x70 bytes), TlsSetValue

filterNativeEvent (+0x868450):
  mov   rsi, [rcx+8]          ; dispatcher->d_ptr   <- fault, rcx = 0x200000002
```

So the event dispatcher came out of the calling thread's `QThreadData`,
found through `TlsGetValue`. OTW's 64-bit `TlsGetValue` is a few
instructions of machine code that read `gs:[0x1480 + index*8]` in the
thread's TEB, with no system call. A wrong GS base on some CPU, or a slot
overwritten by another thread, would explain a garbage pointer.

## Evidence instead of guesses

A few diagnostic lines in the kernel's fault report (kept out of the
final commit) printed the faulting task, its CPU, its GS base, the TEB's
self pointer and thread id, the TEB's TLS slots, and the 112 bytes the
slot pointed at:

```
[eh] task 18 cpu 3 gs 0x1c4f0000 teb.self 0x1c4f0000 teb.tid 0x1018 ...
     tls [(1, bdc9d0), (14, bf5040)]
[eh] qt tls index 20 data 0xbf5040:
     [100000001, 5, 18, 3d0, fffffffffffffffe, 0, 0, 1018,
      400000000, 5, 18, 25003000300031, ...]
```

The TEB was right: the GS base, the TEB's self pointer and the thread id
all agreed. Slot 20 (Qt's index) pointed to 0xbf5040. But the bytes there
were not a `QThreadData`. At +0x40, where `eventDispatcher` should be,
there was a `QArrayData` header (`ref 0, size 4, alloc 5, offset 0x18`)
followed by the UTF-16 text `100%`: VLC's volume label. A live 0x70-byte
object had a newer string allocated in its middle.

Next the kernel logged every C-runtime heap call whose argument or result
fell near that address, along with the thread and the return address. It
also logged each change to a thread's Qt TLS slot, checked at every system
call. The run that followed:

```
t1018 malloc [70]  -> 0xbf5010 from libqt_plugin+0xb83bdc   98284986 us  (new QThreadData)
[tls] t1018 slot 20: 0x0 -> 0xbf5010
t1018 malloc [b0]  -> 0xbf50e0 from libqt_plugin+0xb83bdc   98288817 us  (new QAdoptedThread)
t1020 free bf50e0                 from libqt_plugin+0x88b5d1 98295202 us
t1020 free bf5010                 from libqt_plugin+0x740d6b 98308054 us
t101c malloc [48]  -> 0xbf5010 from libqt_plugin+0xb83bdc   98310447 us
...
[eh] task 18 ... teb.tid 0x1018 ... qt tls index 20 data 0xbf5010
```

The heap did nothing wrong. Thread 0x1018 made a `QThreadData` when it
first entered Qt. Thirteen milliseconds later another thread, 0x1020,
freed it and the `QAdoptedThread` that goes with it. The heap gave the
block to the next `malloc`, and thread 0x1018, whose TLS slot still
pointed there, read someone else's data as its event dispatcher. The
program freed the object itself. No two CPUs were corrupting anything.

Two questions were left. Why did thread 0x1018 need a new `QThreadData`
at all? Qt's interface runs on thread 0x101c, which had made its own at
38 s. And why did 0x1020 free it?

## Why another thread freed it: Qt's adopted-thread watcher

When a thread that Qt did not start calls into Qt, `QThreadData::current`
*adopts* it: it creates a `QThreadData` and a `QAdoptedThread`, and asks to
be told when the thread ends so that it can free them. On Windows that is
`qt_watch_adopted_thread`:

```cpp
HANDLE realHandle = INVALID_HANDLE_VALUE;
DuplicateHandle(GetCurrentProcess(), GetCurrentThread(),
                GetCurrentProcess(), &realHandle, 0, FALSE, DUPLICATE_SAME_ACCESS);
qt_watch_adopted_thread(realHandle, threadData->thread);
```

A watcher thread waits on all these handles with
`WaitForMultipleObjects`. When one is signalled, the thread has ended:
the watcher calls `finish()` and `data->deref()`, which frees the data.

`GetCurrentThread()` returns a pseudo handle, `(HANDLE)-2`, and
`DuplicateHandle` turns it into a real handle to the calling thread. That
is the whole point of the call. OTW's `DuplicateHandle` knew files. For
anything else it copied the source handle out unchanged:

```rust
None => args[1],   // the "copy" of 0xFFFFFFFE is 0xFFFFFFFE
```

And OTW's waits treat a handle that names no object as signalled, so that
waiting on a file or another process's handle does not hang. The
watcher's wait on 0xFFFFFFFE returned at once, so Qt concluded that thread
0x1018 had ended the moment it was adopted.

```mermaid
sequenceDiagram
    participant V as VLC thread 0x1018
    participant K as OTW (kernel32)
    participant W as Qt watcher 0x1020
    participant H as C heap
    V->>H: malloc(0x70): QThreadData at 0xbf5010
    V->>K: DuplicateHandle(GetCurrentThread() = -2)
    rect rgb(255, 235, 235)
    K-->>V: "copy" = -2 (names no object)
    end
    V->>W: watch this handle (SetEvent wakeup)
    W->>K: WaitForMultipleObjects([wakeup, -2])
    rect rgb(255, 235, 235)
    K-->>W: index of -2: signalled (unknown handle)
    end
    W->>H: free(QAdoptedThread), free(QThreadData 0xbf5010)
    Note over H: 0xbf5010 goes to the next malloc<br/>(a QString, "100%")
    V->>V: windowsProc: TlsGetValue -> 0xbf5010<br/>->eventDispatcher = garbage
    Note over V: 0xC0000005 in filterNativeEvent
```

Parallelism explains why only bare metal crashed, though it caused
nothing. On one CPU, the watcher runs only when the adopting thread
waits, and by then the freed block has often not been reused. With
threads on their own CPUs, the watcher freed the data 13 ms after it was
made, while the adopting thread was still in the window procedure that
had just created it.

## Why VLC's thread was in Qt's window procedure

The fault report gave this away too. `windowsProc` had been called with
message type `0x40002` (Qt's `NonClientHitTest`) and an lParam of
`0x13d02a6`: x = 678, y = 317, the point where the Media click landed.
Thread 0x1018 was hit-testing Qt's window for a mouse click.

OTW turns raw mouse input into messages lazily. Whichever thread next
looks for messages (`GetMessage`, `PeekMessage`) takes the next raw
event. It finds the window under the pointer and asks it where the point
is (`WM_NCHITTEST`), then sends `WM_MOUSEACTIVATE` and `WM_SETCURSOR`.
Each of those is a call into the window procedure, made on the thread
doing the routing. On Windows these messages are *sent* to the window, so
they run on the window's own thread. In OTW, a VLC thread with a message
loop of its own sometimes got there first, and so it ran Qt's window
procedure. Qt then adopted it, as above.

```mermaid
flowchart LR
    I[raw mouse event] --> Q{next thread to look<br/>for messages}
    Q -->|before| A[any thread:<br/>WM_NCHITTEST, WM_SETCURSOR<br/>on the caller's thread]
    Q -->|after| B{window under the pointer<br/>or with capture}
    B -->|its thread| C[routes it]
    B -->|another live thread| D[leaves it in the queue]
```

## The fixes

Both are in OTW's Win32 layer. Neither is in the kernel's scheduler.

1. **`DuplicateHandle` of a thread.** The pseudo handle `GetCurrentThread()`,
   or a real thread handle, now becomes a new handle object that names the
   thread. It is signalled when the thread ends, like every other handle to
   that thread (`sync::new_thread_handle`).
2. **Mouse input is routed by the window's thread.** `input_thread` works
   out whose event the next one is: the thread of the window with the mouse
   captured, or of the deepest window under the pointer. That is the window
   whose procedure routing will call. `GetMessage`/`PeekMessage` on another
   thread leave the event in the queue, and `messages_for` no longer wakes
   that thread for it. Keys and the wheel only queue a message, so any
   thread may still route those. An event for a window whose thread has
   ended goes to whichever thread looks.

Two unit tests pin these down, and each one fails on the old code:

- `a_copy_of_the_current_threads_pseudo_handle_is_signalled_when_it_ends`:
  a copy of `-2` is a real handle to the caller. A wait on it from another
  thread times out until `thread_exited`, and then succeeds. The same holds
  for a copy of that copy.
- `the_mouse_over_a_window_is_routed_by_the_windows_thread`: a mouse move
  over thread A's window, peeked for by thread B, stays in the queue, and
  B calls no window procedure. Thread A's peek turns it into a message,
  and the hit test runs on A.

On bare metal, with threads in parallel, VLC now opens the Media menu,
Tools > Preferences (and its Audio page), Help > About and Media > Open
File..., with no fault. The kernel log shows a single `QThreadData`:
the one for Qt's own interface thread.

## What it teaches

- **Check "it's a race" against evidence before fixing anything.** The
  symptom (bare metal only, frees from several threads) matched a heap
  race exactly. Logging the heap calls near the bad address showed a
  plain, ordered free by another thread. Parallel CPUs only shrank the
  window between that free and the next use.
- **A pseudo handle is not a handle.** `GetCurrentThread()` and
  `GetCurrentProcess()` mean "me" only when the caller interprets them.
  Anything that stores one, waits on it, or gives it to another thread
  needs the real handle that `DuplicateHandle` exists to produce.
- **"Unknown handle = signalled" is a policy with victims.** It keeps
  waits on unsupported objects from hanging. It also turns every handle
  OTW failed to create into one that looks like a finished thread.
- **Where a window procedure runs matters.** Toolkits keep per-thread
  state (Qt's `QThreadData`, its event dispatcher, COM apartments). A
  window procedure called on a thread that is not its window's does more
  than give a wrong answer: it can bring a whole per-thread object
  lifecycle into existence.
