---
program: hookmod.c hookdll.c
issues: [835]
prints: "which module handles SetWindowsHookEx takes: each kind of hook for every thread, the calling thread and ..."
kept_as:
  - crates/otw-win32-core/src/win32/user.rs
---

# hookmod: `hookmod.c`, `hookdll.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `hookmod.c` + `hookdll.c` (its hook DLL) | which module handles SetWindowsHookEx takes: each kind of hook for every thread, the calling thread and another one, with no module, the program's own EXE, a hook DLL, USER32, a DLL loaded as a data file and a handle that is no module's, the procedure in the EXE or in the DLL; which refusal comes first (no procedure, no such thread, no such module, no such kind) (#835) | inline, in `crates/otw-win32-core/src/win32/user.rs`'s `hook_refused` and its test |

Runs 50318464717 and 50319092095 (2026-12-18, Windows Server 2025
10.0.26100.34034, `cl /LD hookdll.c user32.lib`, `cl hookmod.c user32.lib`
and the same again with `/link /FIXED /DYNAMICBASE:NO`, `hookdll.dll`
copied to `hookdata.dll`, run as `hookmod.exe`, for x64 and x86
(`ilammy/msvc-dev-cmd` with each `arch`), from a workflow of its own on
branch `ci-835`): #835. A hook for every thread is refused with the
program's own EXE as its module as with none (ERROR_HOOK_NEEDS_HMOD, but
the low-level kinds), however the EXE is linked, and made with any loaded
DLL (the hook DLL, USER32) wherever its procedure is; a handle that is no
loaded module's (a data file's, a number) gives ERROR_MOD_NOT_FOUND
before anything else; 64-bit and 32-bit the same.
