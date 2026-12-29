---
program: leave2655.c leave2655dll.c
issues: [2655]
prints: "A thread that ends inside a callback (ExitThread, _endthreadex, _endthread, FreeLibraryAndExitThread, RtlExitUserThread, TerminateThread and NtTerminateThread on itself): its exit code, whether a DLL is told, what a sender, a hook, a timer, an APC, an INIT_ONCE, a mutex, the loader and the thread pool are left with; the first thread leaving so, with and without others; TerminateThread of a thread waiting or spinning in a callback"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/leave2655-windows.txt
---

# leave2655: `leave2655.c`, `leave2655dll.c`

Built as `leave2655.yml` says. `leave2655.exe` runs each case in a process
of its own, a copy of itself. Windows Server 2025 and 2022, x64 and x86, on
the throwaway branch `ci-2655` (deleted). It prints codes, booleans and
counts only.

## Runs

- 52445246954 (2026-12-29): did not compile (a name `winsock.h` has too).
- 52445631447 (2026-12-29): all cases, all four alike but for the order in
  which `send-queued`'s two senders print. Kept, shortened, as
  `leave2655-windows.txt`.

## What it says

- **However it leaves** (ExitThread, `_endthreadex`, `_endthread`,
  FreeLibraryAndExitThread, RtlExitUserThread), the thread alone ends, at
  once, with its code, DLLs told once; the process goes on.
  TerminateThread and NtTerminateThread on itself the same, no DLL told.
  Nothing of the program's runs on: no `__finally`, no handler, no second
  APC, no more of the enumeration. The same from an exception filter, a
  vectored handler and a `__finally` being unwound to.
- **A message being carried out**: the sender has 0 and its last error as
  it was, SendMessageTimeout 1 with a result of 0; what ReplyMessage gave
  before stands. A second sender waiting its turn has 0 as well. The
  thread's windows are gone. The same after a send of its own inside the
  procedure, out of a hook, and by TerminateThread from outside.
- **A hook** of the thread is gone with it: UnhookWindowsHookEx gives 0 and
  leaves the last error alone.
- **An INIT_ONCE** stays under way: the next InitOnceExecuteOnce waits for
  good.
- **A mutex** it held is abandoned (80).
- **A DllMain told DLL_PROCESS_ATTACH or DLL_PROCESS_DETACH** (`attach`,
  `free`): the loader is never let go of. The thread ends, but
  GetModuleHandle, LoadLibrary and every new thread wait for good. (Out of
  DLL_THREAD_ATTACH nothing is left held: `exit2620.c`, `in-leaves`.)
- **The first thread**: the process goes on while it has others, a sender
  to its window has 0, and it ends with the last thread's code; alone it
  ends the process with its own.
- **A thread pool's callback** (work, timer, timer queue, registered wait)
  may not: ExitThread there ends the process with c000071c. winmm's timer
  callback may; the timer then calls nobody any more.
- **TerminateThread** of a thread waiting or spinning in a callback ends it
  at once, no DLL told.
- `first-terminated` ends with exit code 0, not with d, the code of the
  thread the program saw last. Not looked into (threads of the system's own
  may have outlived it), and not kept.
