---
program: ftable2707.c
issues: [2707]
prints: "which function table entries RtlLookupFunctionEntry finds, and what the calls answer, as a plain (RtlAddFunctionTable) and a growable table is added, added twice, grown, shrunk, looked up past its range and deleted by its handle or its address (x64)"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/ftable2707-windows.txt
---

# ftable2707: `ftable2707.c`

`cl /nologo /W3 /MT ftable2707.c`, x64, workflow `ftable2707.yml`, from the
throwaway branch `ci-2707` (deleted). Kept: Server 2025's lines but the last
case and the exit code; Server 2022 printed the same.

## Runs

- 52466502373 (2026-12-29): ended at the second delete of a growable table
  (exit code 0xC00000FF).
- 52466874085 (2026-12-29): ended at a grow to fewer entries (exit code
  0xC000000D).
- 52467232915 (2026-12-29): the output kept.

## What Windows does

- A deleted table is not looked up again. A plain table added twice is found
  until it was deleted twice; a delete that finds no table answers 0.
- RtlDeleteFunctionTable given a growable table's address deletes it and
  answers 1. RtlDeleteGrowableFunctionTable of its handle afterwards raises
  STATUS_BAD_FUNCTION_TABLE (0xC00000FF).
- A growable table's entry is found once the count covers it, and not when
  the address looked up is past the range's end.
- RtlGrowFunctionTable to fewer entries raises STATUS_INVALID_PARAMETER
  (0xC000000D) and changes nothing.

## Not settled

The last case adds a second growable table whose range overlaps the
first's. Its entry was not found and the grow of its handle ended the probe
(0xC0000005), so the add most likely refused it; its status was not printed.
OTW takes such a table.
