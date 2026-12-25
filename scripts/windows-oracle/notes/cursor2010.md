---
program: cursor2010.c
issues: [2010]
prints: "GetClipCursor unconfined, after ClipCursor of a rectangle and after ClipCursor(NULL), GetClipCursor(NULL), the virtual screen's metrics, and WindowFromPhysicalPoint next to WindowFromPoint (#2010)"
kept_as: []
---

# cursor2010: `cursor2010.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `cursor2010.c` (`cl /nologo /W3 cursor2010.c user32.lib`, x86 and x64) | the virtual screen; GetClipCursor's return, last error (0xDEAD before) and rectangle, unconfined, confined to 10,20,110,220 and freed; GetClipCursor(NULL); which window WindowFromPhysicalPoint and WindowFromPoint find, over a popup of its own, elsewhere and far off the screen | inline: the tests `the_cursor_is_confined_to_the_virtual_screen_when_nothing_confines_it` and `window_from_physical_point_is_window_from_point` in `crates/otw-win32-core/src/win32/smallapi/user32_tests.rs` |

Run: 51716400547 (2026-12-25, Windows Server 2025, x86 and x64 alike);
branch `ci-2010b` (deleted).

What it showed:

- Unconfined, GetClipCursor gives TRUE and the virtual screen
  (0,0,1024,768 on the runner), and leaves the last error as it was.
- After ClipCursor of a rectangle it gives that rectangle; after
  ClipCursor(NULL) the screen again.
- GetClipCursor(NULL): FALSE, ERROR_NOACCESS (998); no exception.
- WindowFromPhysicalPoint found what WindowFromPoint found at each point
  (the runner's desktop answered "another window" over the probe's own
  popup for both), and NULL for both far off the screen.
