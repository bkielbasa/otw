---
program: atexit2656.c
issues: [2656]
prints: "What MSVCRT.DLL does with the functions given to _onexit and atexit: the order, one given while they run, exit, _exit and _cexit inside one, _exit, _c_exit, _cexit, ExitProcess, NULL, ucrtbase's table beside it, and when a stream is written"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/atexit2656-windows.txt
---

# atexit2656: `atexit2656.c`

Built as `atexit2656.yml` says. Each case runs in a process of its own, a
copy of the program; its line is what it did and the exit code. Windows
Server 2025 and 2022, x64 and x86, on the throwaway branch `ci-2656`
(deleted). It prints codes, booleans and the order of calls to its own
functions only.

## Runs

- 52444876391 (2026-12-29): the first fifteen cases.
- 52445247290 (2026-12-29): all of them, all four alike. Kept as
  `atexit2656-windows.txt`.

## What it says

- The last given runs first; one given while they run runs next.
- `exit` inside one runs the rest, and the process ends with its code;
  `_exit` inside one runs none of the rest; `_cexit` inside one runs the
  rest and returns.
- **ExitProcess runs them too** (MSVCRT as it is told of the end), unless
  `exit`, `_exit`, `_cexit` or `_c_exit` was called; `exit` inside one then
  runs the rest, and the first exit code stays.
- `_cexit` returns, and another runs what was given since; `exit` after it
  too. `_c_exit` returns and runs none.
- `_cexit` writes no stream: the file is written as the process ends, after
  the functions. `_exit` leaves what they would have written, not what was
  in the buffer.
- `_onexit(NULL)` is NULL, `atexit(NULL)` -1; nothing is kept.
- A function given to ucrtbase's `_crt_atexit` is not run by MSVCRT's
  `exit`.
