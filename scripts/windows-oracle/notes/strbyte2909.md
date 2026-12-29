---
program: strbyte2909.c
issues: [2909]
prints: "(#2909) what SHLWAPI's StrFormatByteSizeW, StrFormatByteSize64A and StrFormatByteSizeA write and return: sizes around every unit and digit boundary, negative ones, short buffers and the user's separators"
kept_as:
  - crates/otw-win32-core/src/win32/smallapi/testdata/strbyte2909-windows.txt
---

# strbyte2909: `strbyte2909.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `strbyte2909.c` (x64, MSVC, `shlwapi.lib user32.lib`; workflow `strbyte2909.yml`, branch `ci-2909`, `windows-2025` and `windows-2022`) | `n SIZE W "" A64 "" ret` (and `A` for a DWORD's size); `size SIZE ROOM ... error W A`; after `locale` the same with the user's separators changed (it changes them for the runner's user) | a selection, as `smallapi/testdata/strbyte2909-windows.txt` (replayed by `smallapi/shlwapi_size_tests.rs`), the `locale` lines rewritten to name the separators set |

## Runs

- 52626448107 (2026-12-29, Server 2025 and 2022, both the same): the kept run.

## What Windows does

- Up to 1023, and any negative number: "N bytes", ungrouped.
- Larger: the unit that keeps the whole part below 1000, three digits cut
  off, the user's decimal separator and grouping.
- A short buffer is filled with what fits; only the A functions set
  ERROR_INSUFFICIENT_BUFFER.
