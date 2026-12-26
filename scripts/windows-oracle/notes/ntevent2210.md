---
program: ntevent2210.c
issues: [2210]
prints: "(#2210) NtQueryEvent of manual and auto-reset events, set and not (EventType, EventState, the return length), wrong lengths, a wrong class, a NULL return length, a mutex, bad and NULL handles, handles opened with SYNCHRONIZE only and EVENT_QUERY_STATE only"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/ntevent2210-windows.txt
---

# ntevent2210: `ntevent2210.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `ntevent2210.c` (MSVC `/MT`, x64 and x86; workflow `ntevent2210.yml`) | What NtQueryEvent answers; the MSYS2 runtime's bash under mintty stopped at it. | `crates/otw-win32-core/src/win32/testdata/ntevent2210-windows.txt` (Server 2025 x64) |

## Runs

- Run 51835780658 (2026-12-25, branch `ci-2210`): did not build
  (EVENT_QUERY_STATE is not in the SDK's user-mode headers).
- Run 51835912268 (2026-12-25, branch `ci-2210`): Windows Server 2025
  and 2022, x64 and x86. The four outputs are the same.

## What it showed

- EventType 0 for a manual-reset event, 1 for an auto-reset one;
  EventState 1 or 0; 8 bytes returned; the query does not reset an
  auto-reset event.
- Any length but 8: STATUS_INFO_LENGTH_MISMATCH, nothing written; class
  1: STATUS_INVALID_INFO_CLASS; a NULL return length is fine.
- A mutex: STATUS_OBJECT_TYPE_MISMATCH; a bad or NULL handle:
  STATUS_INVALID_HANDLE; SYNCHRONIZE only: STATUS_ACCESS_DENIED.
