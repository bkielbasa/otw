---
title: "Who gets the keyboard? A Qt window that was activated while disabled, and a 0 x 0 window that took the foreground"
date: 2026-12-04
issue: [134, 135, 136]
tags: [input, user32, qt, installer, processes, debugging]
description: "Activation gives the focus even to a disabled window, which is how Qt gets its shortcuts back after a native Save As dialog. And the keyboard follows the foreground window, which a WS_VISIBLE window of size 0 x 0 in a process started later must not take."
---

Two keyboard reports came out of the last round of keyboard fixes on
OTW's bare-metal desktop:

* **#136**: in NotepadNext (Qt 6.5), Ctrl+S opened the Save As dialog and
  saved, but after that dialog closed, Ctrl+N and Ctrl+S did nothing.
  Typing still worked. The keys reached Qt's window with exactly the same
  messages as the first, working Ctrl+S.
* **#135** (and **#134**, the same thing in the headless runner): in the
  Visual C++ Redistributable's installer (a WiX Burn bundle), after the
  User Account Control prompt every key went to Burn's elevated engine, a
  process with nothing on the screen. Alt+C never pressed "Close", and a
  click on the installer's window didn't help.

Both are about one question Windows answers all the time: which window,
of which thread, of which process, gets the keyboard?

## Windows' answer in two levels

Windows keeps two kinds of state. Each thread (each input queue) has its
own **active window** and **focus window**: `GetActiveWindow` and
`GetFocus` answer for the calling thread. Above them, the system has one
**foreground window**; the keyboard goes to the thread that owns it, and
in that thread to its focus window.

```mermaid
flowchart TB
    K[Keyboard] --> FG{"foreground window<br/>(one, system-wide)"}
    FG --> T1["its thread's queue"]
    T1 --> F1["that thread's focus window<br/>(GetFocus)"]
    subgraph P2["another process (no foreground)"]
        A2["its active window<br/>(GetActiveWindow)"] --> F2["its focus window"]
    end
```

A process can make its own window active whenever it likes, but taking
the *foreground* is restricted (the rules are in `SetForegroundWindow`'s
documentation): it may if it is the foreground process already, if the
foreground process started it, if the foreground process allowed it
(`AllowSetForegroundWindow`), if the user's last input went to it, or if
no window has the foreground.

## #136: NotepadNext after Save As

The headless runner reproduced it: type "hello", Ctrl+S, type the path,
Enter, type "again", Ctrl+S. The file said "hello". The input trace showed
where the focus went:

```
[input] focus 0x100c -> 0x1010 "#32770"        Save As opens
[input] focus 0x1010 -> 0x1014 "Edit"          its file name box
  ... the path, Enter ...
[input] key 0xd up -> 0x100c "Qt653QWindowIcon"
[input] key 0x11 down -> 0x100c "Qt653QWindowIcon"   Ctrl
[input] key 0x53 down -> 0x100c "Qt653QWindowIcon"   S
```

After the dialog there is no `focus ... -> 0x100c` line at all. The keys
went to 0x100c only because, with no focus window, OTW hands keys to the
active window. Qt never got a WM_SETFOCUS, so its `focusWindow()` stayed
empty, and Qt runs `Qt::WindowShortcut` shortcuts only for the focus
window. Typed letters still arrived as WM_CHAR, so typing worked.

Why no focus? Tracing the USER32 calls around the dialog
(`OTW_TRACE_API=SetWindowLongPtrW,DestroyWindow,...`) showed what Qt does:

```
SetWindowLongPtrW(0x100c, GWL_STYLE, 0x9ecf0000)   WS_DISABLED set: Qt blocks its window
  ... the Save As dialog runs and closes ...
SetWindowLongPtrW(0x100c, GWL_STYLE, 0x96cf0000)   WS_DISABLED cleared again
DestroyWindow(0x100e)
```

Qt disables a window under a modal dialog itself, through the style bit
(`QWindowsWindow::setEnabled`), and enables it again only *after* the
dialog has gone. While the common dialog closed, its owner was disabled.
OTW's dialog then activated the owner as Windows does (Wine's `EndDialog`
calls `SetForegroundWindow(owner)`), and the activation tried to give the
owner the focus through `SetFocus`. `SetFocus` refuses a disabled window,
correctly. But activation doesn't go through `SetFocus` on Windows: the
window manager gives the newly active window the focus internally (Wine's
`set_active_window` calls `set_focus_window`, which has no such check).

```mermaid
sequenceDiagram
    participant Qt as Qt (main window 0x100c)
    participant U as USER32
    participant D as Save As dialog
    Qt->>U: SetWindowLongPtr(GWL_STYLE, ... | WS_DISABLED)
    Qt->>D: GetSaveFileName / IFileDialog::Show
    D->>U: DestroyWindow(dialog), activate owner
    U->>Qt: WM_NCACTIVATE, WM_ACTIVATE(WA_ACTIVE)
    Note over U: before: SetFocus(0x100c) fails, the window is disabled
    U->>Qt: now: WM_SETFOCUS (activation's own focus change)
    Qt->>Qt: focusWindow() = main window, shortcuts work
    Qt->>U: SetWindowLongPtr(GWL_STYLE, ... without WS_DISABLED)
```

The fix splits OTW's `set_focus` into the public `SetFocus` (which checks
that the window and its ancestors are enabled) and an internal
`focus_window` that activation uses. Two more things were not as Windows
has them and were fixed along the way:

* When an active owned window was destroyed, OTW looked its owner up
  *after* the window's record was gone, so it never found the owner and
  activated whatever window was on top. Hiding and destroying now share
  Wine's `WINPOS_ActivateOtherWindow` rule: the owner if it is on show and
  enabled, else the topmost window that can be activated, else none.
* `SetWindowLong(GWL_STYLE)` returned the stored style without WS_VISIBLE
  and WS_DISABLED, which `GetWindowLong` includes. Qt reads, changes and
  writes this value back.

## #135 and #134: a window of size 0 x 0

OTW's desktop gave the keys to "the front program that shows a window":
the one started last, among those with a visible top-level window. A
process that starts later and has no window (Firefox's content processes)
doesn't take them. So why did Burn's elevated engine?

Tracing `CreateWindowExW` in the headless runner answered it. This is
the engine creating its message window, which it does in every Burn
process, the elevated one included:

```
CreateWindowExW(0x80, "WixBurnMessageWindow", NULL, 0x90000000,
                CW_USEDEFAULT, 8, 0, 0, NULL, ...)
                ^ WS_EX_TOOLWINDOW      ^ WS_POPUP | WS_VISIBLE, 0 x 0
[input] focus 0x0 -> 0x101000 "WixBurnMessageWindow"
```

The window is *visible*: WS_VISIBLE, with a size of 0 x 0. Nobody can
see it, but to a rule that looks at the WS_VISIBLE bit it is a program
showing a window. The engine was the newest program, so it got every key.
A click on the installer's window moved that program's focus but not the
keyboard, because the rule had no notion of a foreground window the user
chose.

```mermaid
sequenceDiagram
    participant UI as Burn UI (process A)
    participant E as Elevated engine (process B)
    participant D as Desktop
    UI->>D: shows its window, takes the foreground
    UI->>E: starts it (after UAC "Yes")
    E->>E: CreateWindowEx("WixBurnMessageWindow", WS_POPUP|WS_VISIBLE, 0 x 0)
    Note over E,D: before: B is the newest program "showing a window": keys go to B
    Note over E,D: now: a 0 x 0 window cannot take the foreground; keys stay with A
    D->>UI: Alt+C: WM_SYSKEYDOWN, WM_SYSCHAR 'c', "&Close" pressed
```

OTW now has a foreground window, kept for all processes
(`win32::foreground`):

* A process takes it when one of its windows is activated, if the window
  can be seen (on show and with an area) and Windows' rules let the
  process: no window has the foreground, the process has it, the
  foreground process started it, or the foreground process allowed it
  with `AllowSetForegroundWindow` (now implemented).
* The user's own choice always counts: a click on a program's window, or
  its taskbar button, makes it the foreground; a click on the desktop
  gives it to the shell, and a program started from the shell may take it.
* Hiding or destroying the foreground window frees it for the next
  window activated.
* The desktop gives the keys to the foreground program (if it shows a
  window), else to the front program that shows one. When a program takes
  the foreground on its own, the desktop brings it to the front and the
  others' windows become inactive.

The headless runner had the same problem one level up (#134). The
scripted input (`OTW_INPUT`) is lent to a program's child when it starts,
because a setup program usually starts the real installer and that one
shows the wizard. Burn's user interface lent it to the elevated engine,
which has nothing to press, and which never even looks for input: its
first thread waits on the pipe to the user interface, and its message
window's thread is not one the script is fed from. The script now
follows the foreground in two ways:

* What a child is lent waits for it in the kernel objects until the child
  first looks for input. While it waits there, a parent whose window has
  the foreground takes it back.
* Before a key or a mouse event is fed, the script goes to the process
  whose window has the foreground, if that is one of the family (the
  process that started this one, or one this one started): a setup
  program hands the keys on to the wizard its child shows.

The trace of the Redistributable driven by keys alone now ends like this:

```
[input] foreground 0x0 (process 0x0): window 0x101002 of process 0x100c takes it
[process] VC_redist.x64.exe starts as process 0x1020 alongside 0x100c: "...\.be\VC_redist.x64.exe" -q -burn.elevated ...
                                                   (no foreground line for it: its only window is 0 x 0)
[process] 0x100c, whose window is the foreground one, takes back the input it lent:
          ["kd 0x12", "k 0x43 c", "ku 0x12"]
[input] key 0x43 down -> 0x10104e "Button"        Alt+C: "&Close"
```

## Checking it

* Unit tests pin the message sequence for an owner that is still disabled
  when its dialog goes (WM_ACTIVATEAPP, WM_NCACTIVATE, WM_ACTIVATE,
  WM_SETFOCUS, and `SetFocus` still refusing), the window activated when an
  owned window is hidden or destroyed (owner enabled or not), the style
  SetWindowLong returns, the foreground rules (started by, allowed,
  ASFW_ANY, a hidden or destroyed foreground window, an ended process),
  which program gets the keyboard, the 0 x 0 window, and the script going
  to the foreground family member and back.
* Real programs in the headless runner (`#[ignore]` tests): NotepadNext
  saves, cancels "Save file?" with Escape, saves again on Ctrl+S and ends
  on Alt+F4; the Visual C++ Redistributable installs on Alt+A, Alt+I and
  closes on Alt+C, with its elevated engine running.
* On bare metal (QEMU, keys sent only through the virtual keyboard):
  NotepadNext took "hello", Ctrl+S opened Save As, and after it closed
  "again" and a second Ctrl+S saved `helloagain` (the title changed to the
  file's name and the asterisk went away). Alt+F4 brought up "Save file
  bm.txt?", Escape closed it, and Ctrl+S, Ctrl+O, Escape and Ctrl+N still
  worked afterwards (tabs "New 2" and "New 3"). In the Visual C++
  Redistributable, Alt+R on "Modify Setup" brought up User Account
  Control, Alt+Y said yes, the elevated engine ran the repair to "Setup
  Successful", and Alt+C closed the installer: the keys stayed with the
  window on the screen.

## What it teaches

* Activation and focus are not the public functions. `SetFocus` refuses a
  disabled window, but the focus that comes with activation does not go
  through `SetFocus`, and Qt depends on that: it disables its own windows
  under a modal dialog and enables them only after the dialog is gone.
* "Visible" is a bit, not a promise that anybody sees anything. A
  WS_VISIBLE popup of size 0 x 0 is a common way to get a window that
  receives broadcast messages; rules about the user's screen have to look
  at what is on the screen.
* The keyboard needs one owner across processes. Per-process state
  (`GetActiveWindow`, `GetFocus`) can't decide between two programs; a
  foreground window that only the user, or a process the foreground one
  vouched for, can move does.
