---
program: susp642.c
issues: [642]
prints: "SuspendThread, ResumeThread, GetThreadContext and SetThreadContext on threads of the program itself (#642) ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/susp642-windows.txt
---

# susp642: `susp642.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `susp642.c` (`cl /nologo /W3 susp642.c`) | SuspendThread, ResumeThread, GetThreadContext and SetThreadContext on threads of the program itself (#642): suspend counts to MAXIMUM_SUSPEND_COUNT and past it, ResumeThread at the limit and of a thread not suspended, a spinning thread's context read twice while suspended, which fields GetThreadContext writes for each ContextFlags part, SetThreadContext with CONTEXT_INTEGER, no parts and CONTEXT_CONTROL (moved to another function, which then runs), both on a running thread, a thread that ended, bad handles, an event and the process pseudo handle, a thread created suspended, one suspending itself, one suspended in a wait on an auto-reset event, TerminateThread of a suspended thread, two threads suspending one at once | `crates/otw-win32-core/src/win32/testdata/susp642-windows.txt` (Server 2025 x64 whole, x86's differences), replayed by `nt6::minidump::tests` and `sync::suspend_tests` |

Runs 50556560737 and 50557164001 (2026-12-20, Windows Server 2025
10.0.26100 and 2022 10.0.20348, x64 and x86, a throwaway workflow on
branch `ci-642susp`): `susp642.c` (#642). The first round hung at its
"wait" part (a probe bug: SetThreadContext moved a thread still in the
loader's start); the second has every part. All four runs the same but
GetThreadContext and SetThreadContext of a thread that ended:
ERROR_GEN_FAILURE (31) for x64 and x86 GetThreadContext on Server
2025, ERROR_ACCESS_DENIED (5) for x86 SetThreadContext, and for x86
GetThreadContext on Server 2022.
