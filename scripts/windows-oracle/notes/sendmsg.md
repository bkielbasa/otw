---
program: sendmsg.c
issues: [846, 847]
prints: "messages between threads: SendMessageTimeout's return value, last error, result and when it comes back, with ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/sendmsg-windows.txt
---

# sendmsg: `sendmsg.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `sendmsg.c` | messages between threads: SendMessageTimeout's return value, last error, result and when it comes back, with each SMTO flag, to a thread that is idle, does not look for messages (in its loop, in a procedure, begun on the message), is not responding, leaves or destroys its window; what becomes of a message whose sender gave up; InSendMessage, InSendMessageEx and ReplyMessage inside each kind of message (SendMessage, SendMessageTimeout, SendNotifyMessage, SendMessageCallback, PostMessage; same thread, another thread, another process), before and after a reply, and in messages nested in a sent one (#846, #847) | `crates/otw-win32-core/src/win32/testdata/sendmsg-windows.txt`, compared line by line in `user/sendmsg_tests.rs` |

Runs 50329635506, 50330637900 and 50331415695 (2026-12-18, Windows Server
2025 10.0.26100.34034, `cl /nologo /W3 sendmsg.c user32.lib`, run as
`sendmsg.exe > sendmsg.txt 2> ms.txt` for x64 and x86
(`ilammy/msvc-dev-cmd` with each `arch`), from a workflow of its own on
branch `ci-846`): #846 and #847. The third's 64-bit output is kept; the
32-bit one is the same but for the high halves of the results (the first
two had races of the program's own: two processes' lines mixed, a stale
event). stdout says when each call came back as what it was close to ("at
once", "at the timeout", "when the receiver was free", "after about 5 s"),
stderr the milliseconds. What it settled: a SendMessageTimeout whose time
passes gives 0 and ERROR_TIMEOUT, and its message is taken back (a
receiver that looks later never gets it; one that had begun it finishes,
seeing ISMEX_REPLIED); a timeout of 0 is no limit; SMTO_ABORTIFHUNG gives
0 at once without touching the last error, and only asks as the message
is sent; SMTO_NOTIMEOUTIFNOTHUNG waits past the limit until the thread has
not looked for 5 s (an answer after the limit comes with ERROR_TIMEOUT
left behind); a thread waiting in GetMessage is never "not responding";
when the window or its thread goes meanwhile SendMessage gives 0,
SendMessageTimeout 1 with a result of 0, and with SMTO_ERRORONEXIT 0 and
ERROR_INVALID_WINDOW_HANDLE; InSendMessage stays TRUE after ReplyMessage;
ReplyMessage in a SendNotifyMessage message says TRUE every time and sets
no ISMEX_REPLIED; plain SendMessage waited 7 s for a thread that did not
look (OTW keeps its own rule there, see `send_across_threads`).
