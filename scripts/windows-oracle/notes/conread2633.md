---
program: conread2633.c
issues: [2633]
prints: "what a console does with a read that is under way (ReadFile in line and raw mode, ReadConsoleInputW, _getch, fgets, with a line half typed) when its thread is terminated, its process exits or is killed, or it is cancelled and its process lives on or exits: how the read ends and what the next two ReadFiles get; and which of two readers gets the first line"
kept_as:
  - crates/otw-win32-core/src/win32/console/testdata/conread2633-windows.txt
---

# conread2633: `conread2633.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `conread2633.c` (`cl /nologo /W3 /MT conread2633.c`; workflow `conread2633.yml`, branch `ci-2633`, `windows-2025` and `windows-2022`, x64 and x86) | one block of lines per case (`HOW-KIND ...`) | `crates/otw-win32-core/src/win32/console/testdata/conread2633-windows.txt`, replayed by `console/made_again_tests.rs` |

Run 52444403936 (2026-12-29); the four outputs are the same. What it showed
is in the doc comment of `console/cancel.rs`:

- TerminateThread of the reading thread leaves the read with the console, as
  CancelSynchronousIo does: the next line (a text read) or record
  (ReadConsoleInputW, `_getch`) is lost.
- The end of the reading process takes it away, and what was half typed with
  it; also a read it had cancelled before.
- A cancelled `_getch` answers -1 with errno as it was, a cancelled `fgets`
  NULL with errno 22, `ferror` and no `feof`.
- Two readers get the lines in the order they came. The cases `order-file`
  are not replayed.
