---
program: unload2599.c unload2599dll.c
issues: [2599]
prints: "What a DLL and those it imports or forwards to are told (DllMain, TLS callbacks, reason, whether lpReserved is NULL, thread) as FreeLibrary, FreeLibraryAndExitThread, ExitProcess and TerminateProcess end them, and what GetModuleHandle, GetModuleFileName, GetProcAddress, GetModuleHandleEx, EnumProcessModules and VirtualQuery say of them meanwhile and afterwards: counts, shared and cyclic imports, loads and frees inside DllMain, a refused attach, pinned and statically imported DLLs, handles of no module, a replaced file, a forwarder's target, thread-local data, window classes, hooks, other threads"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/unload2599-windows.txt
---

# unload2599: `unload2599.c`, `unload2599dll.c`

Built as `unload2599.yml` says: the helper source gives each test DLL
(`stat`, `top`, `low`, `low2`, `cyca`, `cycb`, `inner`, `fwd`) by its
defines; `unload2599.exe` runs each case in a process of its own, a copy
of itself. Windows Server 2025 and 2022, x64 and x86, on the throwaway
branch `ci-2599` (deleted). It prints codes, booleans and the order of
calls to its own DLLs only.

## Runs

- 52416708084 (2026-12-29): no result, a link error of `fwd.dll`.
- 52417100317 (2026-12-29): every case; the four outputs are identical.

## What it says

- **The last FreeLibrary.** The DLL's TLS callbacks, then its DllMain get
  DLL_PROCESS_DETACH, lpReserved NULL, on the thread that frees it. Then
  each import only it held, in import order, is unloaded whole, memory
  too, before the next is told; the DLL's own memory goes last. While it
  is told it is out of the list of modules but still found by name,
  handle and address. DLLs that import each other go together, the last
  loaded first.
- **Afterwards** its handle is ERROR_MOD_NOT_FOUND (126) for every call,
  FreeLibrary's too; LdrUnloadDll gives C0000135; its pages are free.
- **In its detach** it cannot be loaded again (NULL, error 8), and freeing
  it is TRUE without effect. What DllMain answers is ignored.
- **A refused attach**: DllMain is told the detach first, then the TLS
  callbacks, then the imports go; error 1114.
- **Never unloaded**: pinned DLLs, those the program imports.
- **ExitProcess** tells every DLL still loaded, in the reverse of the order
  they were initialised: DllMain with lpReserved set, TLS callbacks with
  NULL. TerminateProcess tells none.
- **Threads**: DLL_THREAD_ATTACH in the order the DLLs were mapped (one
  before its imports), DLL_THREAD_DETACH in the reverse of the order they
  were initialised, TLS callbacks before DllMain in both.
  FreeLibraryAndExitThread's DLL gets the process detach there and no
  thread detach.
- **USER32**: its window classes and windows stay. A hook takes its DLL
  when it is first called, loading it again if it went before that, and
  holds it until UnhookWindowsHookEx.

The exit and thread cases are not kept as lines: OTW does not tell DLLs of
the process's or a thread's end yet.
