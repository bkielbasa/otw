---
program: sendmsg.c
issues: [880]
prints: "what ends a process's start, one thing at a time (#880): the receiving process does nothing, waits in ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/sendmsg-process-starting-windows.txt
---

# sendmsg-880: `sendmsg.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `sendmsg.c` run as `sendmsg.exe process N` for 23 N | what ends a process's start, one thing at a time (#880): the receiving process does nothing, waits in GetMessage, shows a window without activating it, activates one (shown or hidden, of its first thread or another), or is asked 11 s to 36 s after it was made; and WaitForInputIdle on it | `crates/otw-win32-core/src/win32/testdata/sendmsg-process-starting-windows.txt` (each variant's first lines compared in `user/sendmsg_tests.rs`) |

Runs 50387567272, 50388724177 and 50389644797 (2026-12-18, Windows Server
2025 10.0.26100.34034, `cl /nologo /W3 sendmsg.c user32.lib`, run as
`sendmsg.exe process N > sendmsg-process-N.txt 2> ms-N.txt` for x64, from
a workflow of its own on branch `ci-880`): #880, which of `process 513`'s
three ingredients ends a process's start. 23 variants are kept, each
under a line that says what the receiving process did. What it settled:
the start ends when a window of the process is activated (a window made
with WS_VISIBLE, or SetActiveWindow on a hidden one; of its first thread
or another), or by itself between 30.4 s and 31.4 s after the process
was made, whether the process took messages meanwhile or not. A window
shown without being activated (SW_SHOWNA; WS_EX_NOACTIVATE with
SW_SHOWNOACTIVATE), waiting in GetMessage (for WM_TIMER alone or any
message) and SetForegroundWindow besides do not matter.
WaitForInputIdle(the receiving process, 0) was WAIT_FAILED with
ERROR_NOT_GUI_PROCESS (1471) in every variant: it does not tell of this
state.
