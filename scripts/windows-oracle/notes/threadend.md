---
program: threadend.c
issues: [856, 873]
prints: "what becomes of a thread's windows when it ends (returns, ExitThread, TerminateThread; #856): which are still ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/threadend-windows.txt
---

# threadend: `threadend.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `threadend.c` | what becomes of a thread's windows when it ends (returns, ExitThread, TerminateThread; #856): which are still windows (its own top-level, child, owned and message-only ones; another thread's child and owned popup of its window; its child and owned popup of another thread's window), every WM_DESTROY, WM_NCDESTROY, WM_PARENTNOTIFY, activation, focus and capture message any procedure got and on which thread, what the calls naming such a window or thread answer, the hooks it set and those set for it, and the foreground, active, focus and capture windows afterwards; and what the calls that name a thread answer for one that ended, one that runs but made no USER call, and an id that never was (#873: EnumThreadWindows, GetGUIThreadInfo, PostThreadMessage, AttachThreadInput, GetKeyboardLayout, SetWindowsHookEx, GetThreadDesktop) | `crates/otw-win32-core/src/win32/testdata/threadend-windows.txt` (compared in `user/threadend_tests.rs`) |
