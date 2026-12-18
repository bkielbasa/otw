---
title: "How Firefox knows it was restored: SWP_FRAMECHANGED, not WM_SIZE, and the thread a window procedure runs on"
date: 2026-12-18
issue: [683, 713]
tags: [firefox, user32, debugging, concurrency, emulation]
description: "Restored from the taskbar, Firefox kept showing the frame from before it was minimized. It decides whether it is minimized only on a WM_WINDOWPOSCHANGED that carries SWP_FRAMECHANGED, by reading GetWindowPlacement. The first fix then crashed Gecko, because the restore ran Firefox's window procedure on the wrong thread. The crash was found by symbolicating a raw xul.dll offset with Mozilla's public symbol server."
---

If you write a window manager, an emulator or a compatibility layer for
Win32 programs, it is tempting to implement minimize and restore by
flipping a flag, sending `WM_SIZE` with `SIZE_MINIMIZED` or
`SIZE_RESTORED`, and invalidating the window. Most programs are happy with
that. Firefox is not, and finding out why says something about which
messages a real program actually listens to, and about a rule that is easy
to break without noticing: a window procedure runs on the thread that
created the window.

## The symptom

In OTW (an operating system that runs Windows programs on its own kernel),
Firefox 146 was minimized with its own minimize button and then restored
from its taskbar button. The window came back showing exactly the frame it
had shown before it was minimized, with the minimize button still drawn
highlighted. Clicking "Skip this step" on the onboarding page, navigating
to `about:mozilla`, moving the pointer over the window: nothing changed on
screen, although the taskbar title changed to "The Book of Mozilla, 6:27".
Firefox was running and laying out pages; it just never presented them.
Maximizing the window brought the right frame back at once.

Notepad Next (Qt 6) and plain Win32 programs restored fine.

## What Firefox listens to

Maximize worked and restore did not, so the question was what the two
paths sent differently. Maximize went through `SetWindowPos` with
`SWP_FRAMECHANGED`. Restore only cleared a flag and invalidated the window.
Minimize sent `WM_SIZE` with `SIZE_MINIMIZED` and nothing else.

Firefox's `nsWindow::OnWindowPosChanged` (widget/windows/nsWindow.cpp) has
no `WM_SIZE` handler for size modes at all. It reads the size mode only
here:

```cpp
if (wp->flags & SWP_FRAMECHANGED) {
  if (mFrameState->GetSizeMode() == nsSizeMode_Minimized &&
      (wp->flags & SWP_NOACTIVATE)) {
    return;
  }
  mFrameState->OnFrameChanged();   // GetWindowPlacement(...).showCmd
  ...
}
```

`OnFrameChanged` calls `GetWindowPlacement` and turns `showCmd` into
`nsSizeMode_Minimized`, `_Maximized` or `_Normal`. When the mode becomes
minimized, the window tells its widget listener, and Gecko stops painting
and presenting a window that nobody can see. When it becomes normal again,
painting resumes. So a restore that never sends `WM_WINDOWPOSCHANGED` with
`SWP_FRAMECHANGED` leaves Firefox convinced it is still minimized. It keeps
computing pages, and never presents them.

Note the second condition too. A frame change on a minimized window that
carries `SWP_NOACTIVATE` is ignored (the comment points to Windows' theme
code showing minimized windows when games turn composition off). A restore
must not carry `SWP_NOACTIVATE`.

That is what Windows does. Wine's `WINPOS_ShowWindow` shows the shape:
`SW_MINIMIZE` becomes a `SetWindowPos` with
`SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOZORDER`, `SW_RESTORE` one with
`SWP_FRAMECHANGED` and no `SWP_NOACTIVATE`. `WM_SIZE` is not sent by
`ShowWindow` at all. `DefWindowProc` sends it when it handles
`WM_WINDOWPOSCHANGED`, with `SIZE_MINIMIZED` and a 0 x 0 client area for a
minimized window. Two more details: the taskbar restores a minimized window
by sending it `WM_SYSCOMMAND` `SC_RESTORE` (whose `DefWindowProc` calls
`ShowWindow(SW_RESTORE)`), and `ShowWindow` asks `WM_QUERYOPEN` first. A
window minimized while maximized comes back maximized.

```mermaid
sequenceDiagram
    participant T as Taskbar
    participant U as user32 (ShowWindow)
    participant F as Firefox wndproc (main thread)
    participant G as Gecko
    T->>F: WM_SYSCOMMAND SC_RESTORE
    F->>U: DefWindowProc -> ShowWindow(SW_RESTORE)
    U->>F: WM_QUERYOPEN (TRUE)
    U->>F: WM_WINDOWPOSCHANGING
    U->>F: WM_NCCALCSIZE
    U->>F: WM_WINDOWPOSCHANGED (SWP_FRAMECHANGED, no SWP_NOACTIVATE)
    F->>U: GetWindowPlacement -> SW_SHOWNORMAL
    F->>G: size mode Minimized -> Normal: paint and present again
    F->>U: DefWindowProc
    U->>F: WM_SIZE SIZE_RESTORED (client size)
    U->>F: WM_ACTIVATE ...
```

OTW now minimizes and restores through `SetWindowPos` with those flags, and
the taskbar sends `SC_RESTORE`. The first VM run looked right: after a
restore, Firefox showed the page as it was now, and clicks on it showed up.

## The crash the fix uncovered

A few minutes later, in the same VM, Firefox died with exit code 253
(`TerminateProcess` from its own crash handling) right after it was
restored while another program had the focus. OTW's serial log had the
fault:

```
access violation at 0x11878a3c (0x0)
at xul.dll+0x8e8a3c
code [48 8b 01 48 8b 00 ...]  rcx 0x0
```

`mov rax, [rcx]` with `rcx = 0`: a virtual call on a null object, somewhere
inside a 140 MB `xul.dll` with no symbols on the machine.

Mozilla publishes symbols for every release build, and its symbolication
service resolves raw module offsets without downloading anything. It only
needs the PDB name and debug ID, and both are in the DLL itself: the debug
directory (data directory 6) of the PE file has an `IMAGE_DEBUG_TYPE_CODEVIEW`
entry whose `RSDS` record holds the GUID, the age and the PDB name. The
debug ID is the GUID with its first three fields byte-swapped to big-endian,
followed by the age in hex. Reading it is twenty lines of Python with
`struct`. With that ID, one request to `symbolication.services.mozilla.com`
turned the offset into a function name and source line:

```
POST /symbolicate/v5
{"jobs":[{"memoryMap":[["xul.pdb","BCB4CB3E91D444BB4C4C44205044422E1"]],
          "stacks":[[[0, 9341500]]]}]}

-> nsThread::DispatchToQueue  xpcom/threads/nsThread.cpp:1103
       if (!mEvents->PutEvent(event, aQueue)) {
```

The frames below it on the stack were from the refresh driver
(`nsRefreshDriver::SchedulePaint`, `EnsureTimerStarted`): Gecko was
scheduling a paint, the work the restore had just switched back on, and
dispatching it to the "current thread", whose `nsThread` had no event queue.

The main thread always has one. So this code was not running on the main
thread.

## Who ran the window procedure

OTW queued the taskbar's restore as a pending activation in the process's
window state. The first thread of the process to look for messages
(`GetMessage`, `PeekMessage`) took it and handled it, by calling the window
procedure directly. Firefox has many threads that pump messages, and one of
them got there first. Before the fix nothing much happened on that thread,
because restore only set a flag. Now the restore ran Firefox's
`WM_WINDOWPOSCHANGED` handler. Gecko switched painting back on from a
thread that was not the main thread, and asked "my thread" for an event
queue it did not have.

Windows never does this. A message for a window, whether sent or posted,
is handled by the thread that created the window. A
`SendMessage` from another thread waits until the owning thread calls
`GetMessage`, `PeekMessage` or a similar function. Gecko relies on that
without saying so, like most GUI code: main-thread-only objects are
reached from the window procedure.

```mermaid
flowchart LR
    T[Taskbar click] --> P[pending activation for HWND]
    P -->|before: first thread that pumps| W[any Firefox thread]
    W --> X[wndproc on a worker thread: Gecko dispatches to its nsThread, mEvents is null]
    P -->|after: only the window's thread| M[Firefox main thread]
    M --> OK[wndproc on the main thread]
    P -.wakes.-> MW[MsgWaitForMultipleObjects on the main thread]
```

Only the window's own thread may take the pending activation now. That
alone made the restore hang: when Firefox is idle, its main thread waits in
`MsgWaitForMultipleObjects`, and OTW's test for "does this thread have
input?" did not count a pending activation, so nothing woke it. Before, the
background thread had hidden that too. The pending activation now counts as
waiting input for the window's thread, the way a sent message does.

After that, Firefox restored from the taskbar in every case tried in the
VM (focused or not, maximized or not, with Notepad Next starting or in front),
without a crash.

## The same bug, one flag over

The same day, a second crash came in with the same address,
`xul.dll+0x8e8a3c`, `nsThread::DispatchToQueue` with a null `mEvents`.
This time nothing had been minimized. Firefox's picture was dragged out of
a page and dropped into another program (or onto the desktop), and the next
key Firefox got, Win+R, killed it with exit code 253. Before the restore
fix, the same steps stopped it on `MOZ_RELEASE_ASSERT(NS_IsMainThread())`
instead. Without a drag first, Win+R was harmless.

Win+R opens the shell's Run dialog, so Firefox loses the foreground. OTW
told the program the way it had told it about the taskbar's activation: a
flag in the process's window state, "this program was deactivated", taken
by whichever thread looked for messages first. That thread then sent the
active window `WM_NCACTIVATE`, `WM_ACTIVATE`, `WM_ACTIVATEAPP` and
`WM_KILLFOCUS`, running Firefox's main window procedure on itself. The fix
for activation had not touched it: activation and deactivation were two
flags, and only one had been audited.

Why did it take a drag to show? While Firefox is idle, its main thread
sleeps in `MsgWaitForMultipleObjects`, which did not count the flag, so
the main thread never took it. Without a drag, the flag was evidently
taken by the main thread when it next woke for something else; after a
drag, by another of Firefox's threads. We did not pin down which thread
that was or what the drag left running; the point is that the code
allowed it. A latent race like this needs only a change in timing to
fire.

```mermaid
sequenceDiagram
    participant S as Shell (Win+R)
    participant Q as Firefox window state
    participant W as Firefox worker thread
    participant M as Firefox main thread
    S->>Q: pending_deactivate = true
    Note over M: asleep in MsgWaitForMultipleObjects<br/>(flag not counted, not woken)
    W->>Q: PeekMessage: takes the flag (before)
    W->>W: WM_ACTIVATE / WM_KILLFOCUS to the main window
    Note over W: Gecko on a thread without an event queue: crash
    Q-->>M: after: only the active window's thread takes it,<br/>and its wait wakes for it
    M->>M: WM_ACTIVATE / WM_KILLFOCUS on the main thread
```

The fix is the same as before: the deactivation is taken only by the
thread that owns the active window, counts as waiting input for that
thread (so `MsgWaitForMultipleObjects` returns), and the desktop wakes the
program's waits when it sets the flag. With it, Firefox took drops into
another program and onto the desktop, then Win+R, typing and new tabs,
without a crash.

## What to take from it

- Firefox learns that it was minimized or restored only from a
  `WM_WINDOWPOSCHANGED` with `SWP_FRAMECHANGED`, by asking
  `GetWindowPlacement`. `WM_SIZE` alone does not count, and neither does a
  frame change on a minimized window that carries `SWP_NOACTIVATE`. An
  implementation of `ShowWindow` that skips `SetWindowPos` breaks it
  silently: the program runs on and never presents.
- `WM_SIZE` for a size mode comes from `DefWindowProc` handling
  `WM_WINDOWPOSCHANGED`, not from `ShowWindow`.
- A window procedure must run on the window's thread, even for work the
  system starts itself (taskbar, activation). A bug here can stay hidden
  for a long time if the handler that runs on the wrong thread does
  nothing much. It shows up once the handler does real work.
- When you find one piece of deferred work run on the wrong thread, look
  for its siblings. Here activation was fixed and deactivation, a flag
  right next to it, had the same bug, and it surfaced only when an
  unrelated feature (a drag) changed which threads were awake.
- When you have a raw offset in a Mozilla DLL, there is no need for a
  debugger or a symbol download: read the `RSDS` record from the PE and ask
  Mozilla's symbolication service.
