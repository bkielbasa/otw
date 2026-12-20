---
program: sendmsg.c threadend.c
issues: [857]
prints: "the same to a window of another process, more of it (#857): SendMessageTimeout's flags to a receiver that ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/sendmsg-process-windows.txt
---

# sendmsg-process: `sendmsg.c`, `threadend.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `sendmsg.c` run as `sendmsg.exe process` | the same to a window of another process, more of it (#857): SendMessageTimeout's flags to a receiver that does not look, is not responding, has begun the message, sends back; the receiver's thread or whole process ending (a third process, `sendmsg.exe victim`) with the message begun or not; wParam, lParam and results wider than 32 bits with each way of sending; a window that is no more | `crates/otw-win32-core/src/win32/testdata/sendmsg-process-windows.txt` (compared in `user/sendmsg_tests.rs`) |

Runs 50343613390, 50344331842 and 50344909612 (2026-12-18, Windows Server
2025 10.0.26100.34034, `cl /nologo /W3 threadend.c user32.lib` and
`cl /nologo /W3 sendmsg.c user32.lib`, run as `threadend.exe > threadend.txt`
and `sendmsg.exe process > sendmsg-process.txt 2> ms.txt` for x64 and x86
(`ilammy/msvc-dev-cmd` with each `arch`), from a workflow of its own on
branch `ci-856`): #856 and #857. The third's 64-bit output is kept; the
32-bit one is the same but for the high halves. threadend.txt was the
same in all three. In the first, sendmsg.c's sender waited for the
receiver after each call of the "not responding" section (its lines were
of a receiver that was free again); in the second the receiving process's
first thread had no window and looked for no messages, in the third it
did, as in the other mode: the same lines. What it settled: a thread's
windows are destroyed when it ends, however it ends, without a message to
any of them; another thread's child of one gets WM_NCDESTROY alone when
its thread next looks, another thread's owned popup stays; the thread's
hooks go; another thread's window is activated when it looks. To another
process's window SendMessageTimeout's time limit, SMTO_BLOCK and
SMTO_ERRORONEXIT work as between threads, but a thread that is not
responding (IsHungAppWindow TRUE) counted as responding for
SMTO_ABORTIFHUNG (which waited its whole time: ERROR_TIMEOUT) and
SMTO_NOTIMEOUTIFNOTHUNG (which waited until the thread looked again),
unlike for a window of the sender's own process (run 50331415695).
(Runs 50366713917 to 50370876049 below found why: the receiving process
was one Windows still took for starting.)
