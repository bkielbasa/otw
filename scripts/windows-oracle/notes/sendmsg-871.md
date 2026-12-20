---
program: sendmsg.c threadend.c
issues: [871]
prints: "the \"not responding\" part of the same again, to a receiving process whose first thread has made a window that ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/sendmsg-process-started-windows.txt
  - crates/otw-win32-core/src/win32/testdata/sendmsg-broadcast-windows.txt
---

# sendmsg-871: `sendmsg.c`, `threadend.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `sendmsg.c` run as `sendmsg.exe process 513` | the "not responding" part of the same again, to a receiving process whose first thread has made a window that is shown and waited for a message (#871; the other numbers are the variants that did not matter, listed at `child2`) | `crates/otw-win32-core/src/win32/testdata/sendmsg-process-started-windows.txt` (compared in `user/sendmsg_tests.rs`) |
| `sendmsg.c` run as `sendmsg.exe broadcast` | messages to HWND_BROADCAST and (HWND)-1 (#871), a registered message of its own, on a desktop of its own (`broadcast shared`: the desktop it was started on): which of 17 windows of two processes and four threads get it (shown or not, disabled, owned popup, tool window, child, message-only), how often, on which thread and as what (InSendMessageEx), for SendMessage, SendMessageTimeout, SendNotifyMessage, SendMessageCallback (its callbacks too) and PostMessage; return values and last errors; with a thread of either process not looking for messages, and not responding; and SendMessageTimeout to one window of a thread that is not responding, asked by each process about each kind of thread | `crates/otw-win32-core/src/win32/testdata/sendmsg-broadcast-windows.txt`, compared in `user/broadcast_tests.rs` |

Runs 50362653570, 50364251870, 50365398055, 50366713917, 50368246826,
50369621985 and 50370876049 (2026-12-18, Windows Server 2025
10.0.26100.34034, `cl /nologo /W3` of threadend.c and sendmsg.c, run as
`threadend.exe`, `sendmsg.exe broadcast`, `sendmsg.exe broadcast shared`,
`sendmsg.exe process` and `sendmsg.exe process N` for x64 and x86, from a
workflow of its own on branch `ci-871`): #871 and #873. The last run's
64-bit output is kept (threadend.txt, `broadcast`, `process` unchanged
from run 50344909612, and `process 513`); the 32-bit one is the same but
for the high halves, and the runs agree but for the order of the windows
and the times. The first run broadcast on the runner's desktop only:
every broadcast left ERROR_ACCESS_DENIED behind, from a window of class
`Dwm` that refuses the message; hence the desktop of the program's own.
What it settled. A broadcast goes to every top-level window, shown or
not, enabled or not, owned or not, but not to child and message-only
windows; each procedure runs on its window's thread, once; SendMessage
and SendMessageTimeout wait for one window after another (in z-order),
the time limit and flags anew for each (nine windows of a thread that
does not look, two of them the IME's, with 300 ms: 2.7 s), and return 1
with a last error of 0 whoever answered, `*lpdwResult` being the last
window's answer; a window that ran out of time never gets the message;
SMTO_ABORTIFHUNG passes over a thread that is not responding at once;
SendNotifyMessage and SendMessageCallback return 1 at once, the calling
thread's own windows having had the message; PostMessage passes over
owned popups and leaves the last error alone; (HWND)-1 is HWND_BROADCAST.
And for one window: a thread that has not looked for 5 s is "not
responding" for SMTO_ABORTIFHUNG (0 at once, last error untouched) and
SMTO_NOTIMEOUTIFNOTHUNG (the time limit holds) from another process as
from its own, whichever thread of whichever process it is, *once its
process's first thread has made a window that is shown at once, brought
it to the front and waited in GetMessage* (`process 513`). Until then
Windows takes every thread of the process for responding, though
IsHungAppWindow says TRUE: what runs 50343613390 to 50344909612 saw.
Showing the first thread's window with SW_SHOWNA (8), a GetMessage for
WM_TIMER alone (128), showing the receiver's window (256), a window and a
message loop in the asking process (16), a registered message (2), the
time limit (4) and what was sent before (32, 64) changed nothing. For a
thread that ended, a thread that made no USER call and an id that never
was, alike: EnumThreadWindows TRUE with ERROR_INVALID_PARAMETER and no
window, GetGUIThreadInfo, AttachThreadInput and SetWindowsHookEx FALSE
with ERROR_INVALID_PARAMETER, PostThreadMessage FALSE with
ERROR_INVALID_THREAD_ID, GetKeyboardLayout and GetThreadDesktop NULL
with the last error untouched.
