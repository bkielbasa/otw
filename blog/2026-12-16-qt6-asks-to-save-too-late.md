---
title: "Asked too late: a Qt 6 program says yes to WM_QUERYENDSESSION and asks \"Save file?\" inside WM_ENDSESSION"
date: 2026-12-16
issue: [51]
tags: [qt, user32, processes, testing]
description: "Logging off with unsaved text in NotepadNext, a Qt 6 editor, it agreed at once to end the session and only put up its \"Save file?\" box after being told the session was ending, when nothing can veto it any more. A session manager that gives up on WM_ENDSESSION after a timeout loses the user's work unasked; the fix is to treat a program still busy with WM_ENDSESSION as one that holds the session up."
---

Windows ends a session (shut down, restart, log off) in two rounds. First
every top-level window gets `WM_QUERYENDSESSION`: this is where a program
with unsaved work is supposed to ask the user, and say no (return FALSE)
if the user cancels. Only once everyone has agreed does each window get
`WM_ENDSESSION` with `wParam = TRUE`: the session *is* ending, there is no
veto any more, clean up and get out. `lParam` carries `ENDSESSION_LOGOFF`
(0x80000000) when it is a log-off rather than a shutdown.

So a session manager might reasonably wait for the answers to the first
round with patience (the user may be looking at a "Save?" box), and treat
the second round as housekeeping with a short timeout. OTW's did: five
seconds to answer `WM_ENDSESSION`, then the process is ended. That is
correct for well-behaved programs, and it lost unsaved text in a real one.

## What NotepadNext actually does

NotepadNext is a Qt 6 text editor. The test types into a new document, so
its title becomes `*New 1 - Notepad Next`, then a thread standing in for
the desktop logs off: it sends the two messages to both of the program's
top-level windows, across processes, exactly as the desktop does, and logs
what happens:

```
[desk 0.0s] send 0x11 to 0x1004 (0x0, 0x80000000)    WM_QUERYENDSESSION, log-off
[desk 0.0s] send 0x11 to 0x100c (0x0, 0x80000000)
[desk 0.0s] answer 1: 1                               "yes, end it"
[desk 0.0s] answer 2: 1
[desk 0.0s] send 0x16 to 0x1004 (0x1, 0x80000000)    WM_ENDSESSION(TRUE), log-off
[desk 0.0s] send 0x16 to 0x100c (0x1, 0x80000000)
[desk 0.1s] answer 3: 0
[desk 0.1s] foreground ("Qt653QWindowIcon", "Save File - Notepad Next")
[desk 5.0s] abandon 4
[desk 5.0s] progress Finished([1])                    ... and the process is ended
```

The program with unsaved work agreed to end the session within
milliseconds, without asking anything. The "Save File" box came up only
*inside* `WM_ENDSESSION`, the one message where an answer can no longer
change anything. Five seconds later the session manager stopped waiting,
and the text was gone, with the question still on screen.

This is not a NotepadNext quirk, it is how Qt 6 handles the two messages.
On `WM_QUERYENDSESSION` Qt emits `QGuiApplication::commitDataRequest` and
answers by whether a handler called `QSessionManager::cancel()`; Qt 5's
"fallback session management", which closed every window right there (and
so ran each window's close handler, the one that asks about unsaved
files), is gone in Qt 6. A program that does not connect
`commitDataRequest` therefore always says yes. Then on
`WM_ENDSESSION(TRUE)` Qt quits the application, which closes its windows,
and *that* runs the close handler with its "Save file?" box, nested inside
the window procedure that is still handling `WM_ENDSESSION`.

```mermaid
sequenceDiagram
    participant D as Session manager
    participant Q as Qt 6 program (NotepadNext)
    participant U as User
    D->>Q: WM_QUERYENDSESSION (ENDSESSION_LOGOFF)
    Note over Q: commitDataRequest: no handler,<br/>no cancel()
    Q-->>D: TRUE (agrees, asks nothing)
    D->>Q: WM_ENDSESSION(TRUE)
    Note over Q: quit() closes the windows,<br/>closeEvent: unsaved changes
    Q->>U: "Save File?" (modal, inside WM_ENDSESSION)
    Note over D: 5 s without an answer
    alt gives up on it (OTW before)
        D->>Q: end the process
        Note over U: the text is lost, unasked
    else holds the session up (Windows since Vista, OTW now)
        D->>U: "programs are still running": Log off anyway / Cancel
        U->>D: Cancel
        Note over Q,U: the program runs on, the user answers its box
    end
```

## What Windows does about it

Since Vista, Windows does not simply kill a program that is slow with
`WM_ENDSESSION`: Microsoft's "Application Shutdown Changes in Windows
Vista" says a program may take as long as it needs, and that after a few
seconds the full-screen "these programs are still running" UI appears,
naming it, with "anyway" and "Cancel". So on Windows the user sees that
NotepadNext is still busy, can cancel the log-off, and then answer
NotepadNext's own box. Cancel cannot un-send `WM_ENDSESSION(TRUE)`; it only
stops the session manager from ending the processes. In Qt's case that is
enough: when the user cancels the "Save File" box, the close is refused,
the quit is abandoned, and the program simply carries on.

## The fix

OTW's session end (one state machine for shutdown, restart and log-off)
now has a phase for it. When the timeout passes with a program still
inside `WM_ENDSESSION`, the session is *blocked* by that program, exactly
as one that said no or did not answer `WM_QUERYENDSESSION`; the user sees it
on the same screen. "Anyway" stops waiting and ends the processes;
"Cancel" stops waiting and leaves them running; and if the program
finishes `WM_ENDSESSION` (or exits) in the meantime, the session simply
goes on ending. Only a forced end (`EWX_FORCE`, `EWX_FORCEIFHUNG`, the
power button) still gives up after the timeout.

The same run afterwards:

```
[desk 0.1s] foreground ("Qt653QWindowIcon", "Save File - Notepad Next")
[desk 5.0s] progress Blocked([(1, "NotepadNext.exe", NotResponding)])
[desk 5.0s] cancel
[desk 5.1s] progress Cancelled
[desk 10.2s] kept "*New 1 - Notepad Next"     the user cancelled the box; text intact
```

One detail matters for anyone writing such a test: if the user answers the
program's own box *before* the session manager's screen comes up, the
program returns from `WM_ENDSESSION` and is ended, on Windows too. The
order "session screen first, program's box second" is the only one that
keeps the work.

## What it teaches

- **The veto belongs in `WM_QUERYENDSESSION`.** A program (or toolkit)
  that asks about unsaved work only when told the session is ending is
  asking too late. In Qt 6 an application that wants a real veto connects
  `commitDataRequest`, checks for unsaved documents, and calls
  `QSessionManager::cancel()` (after asking, if `allowsInteraction()`), or
  registers a reason with `ShutdownBlockReasonCreate`.
- **A session manager cannot assume the second round is quick.** Real
  programs put up UI inside `WM_ENDSESSION`. Ending them on a short timeout
  throws away exactly the work the first round was meant to protect;
  showing them as "still running" costs nothing for the well-behaved ones.
- **Test with the real program, then pin the order.** The fake programs in
  the unit tests all answered the way the documentation says programs
  should. Only the real one showed which message the question actually
  comes in; the unit tests now include a fake that asks inside
  `WM_ENDSESSION`, so the behaviour stays covered without the editor.
