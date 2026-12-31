---
program: detach2879.c
issues: [2879]
prints: "What DLLs are told (DllMain, reason, whether lpReserved is NULL), whether their pages stay and whether they are found by name when a DLL is freed or loaded in another DLL's DLL_PROCESS_DETACH as the process ends, in a function the program gave to atexit, or with a thread still in it; where a DLL loaded in another's attach comes in that order; when the atexit functions of a DLL and of the program run; RtlDllShutdownInProgress and the exit code"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/detach2879-windows.txt
---

# detach2879: `detach2879.c`

Built as `detach2879.yml` says: the one source gives the program, the
program that imports `s` and `t` (`detach2879s.exe`) and each test DLL
(`a`, which imports `b`; `c`; `d`; `s`; `t`) by its defines, all against
the C run-time DLL (`/MD`), so that each DLL has an atexit table of its
own. `detach2879.exe` runs each case in a process of its own and ends one
that does not end in 20 s (exit code 4d). Windows Server 2025 and 2022,
x64 and x86, on the throwaway branch `ci-2879` (deleted). It prints codes,
booleans and the order of calls to its own DLLs only.

## Runs

- 52600397599 (2026-12-29): no result, a link error.
- 52600911373 (2026-12-29): the first seven cases; `thread` failed on x86
  (the probe looked up a decorated name), the rest alike on all four.
- 52601529845 (2026-12-29): every case, the four outputs identical. Kept
  whole, without its last line, as `detach2879-windows.txt`.

## What it says

- **FreeLibrary while the DLLs are told of the process's end** is TRUE and
  does nothing, however often: the DLL is not told, its pages stay an
  image's, GetModuleHandle finds it, the last error is untouched. One that
  was not told yet (`early`: initialised before the DLL that frees it) is
  told in its turn, lpReserved set. The same for the DLL itself and for
  one it imports (`self`), and with a thread still in the freed DLL
  (`thread`).
- **LoadLibrary there** works and the DLL gets its attach; freed again it
  stays, and it is never told of the end (`load`).
- **Before that**, in a function the program gave to atexit, FreeLibrary
  unloads as ever: lpReserved NULL, the DLLs only it held go with it, the
  pages are free, a second FreeLibrary is FALSE with 126 (`atexit`).
- **The order.** A DLL loaded in another's attach is initialised after it
  and told of the end before it (`in-attach-a`). For a DLL the program
  imports the same holds, and the one loaded in its attach comes before
  the imported DLLs initialised later: told after them (`in-attach-s`,
  `in-attach-t`).
- **atexit.** The program's functions run before any DLL is told
  (RtlDllShutdownInProgress still 0); a DLL's own run right after its
  DllMain returns from the detach, at the process's end and at a
  FreeLibrary alike. ExitProcess runs none of the program's.

## Kept

`detach2879-windows.txt` is replayed line for line by
`crates/otw-win32-crt/src/win32/ucrt/detach2879_tests.rs`, in a 64-bit and a
32-bit process (`thread` is compared with `early` there: the harness has
one thread).
