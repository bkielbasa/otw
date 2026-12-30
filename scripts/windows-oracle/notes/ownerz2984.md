---
program: ownerz2984.c
issues: [2984]
prints: "the Z order of an owner, its owned windows and an unrelated window after SetWindowPos (with and without SWP_NOOWNERZORDER), BringWindowToTop, SetActiveWindow and SetWindowLongPtr(GWLP_HWNDPARENT)"
kept_as:
  - crates/otw-win32-core/src/win32/user/testdata/ownerz2984-windows.txt
---

# ownerz2984

| Program | Prints | Kept as |
| --- | --- | --- |
| `ownerz2984.c` (`cl /nologo /W3 /MT ownerz2984.c user32.lib`, x64) | one line per case: its name and `[...]` the Z order of the probe's windows from the top | `crates/otw-win32-core/src/win32/user/testdata/ownerz2984-windows.txt` |

O, X and Y are unowned overlapped windows, D and E are owned by O, G by
D. Shown without activation in the order O, D, E, G, X, Y.

Run: 52678638738, 2026-12-30, Windows Server 2022 and 2025, the same;
branch `ci-2984` (deleted), workflow `ownerz2984.yml`. The line
`owner-under-y` says nothing: the probe passed a window it had already
destroyed (error 1400), and it is not kept.

What it showed:

- An owner and its owned windows move together, whichever of them is
  moved: each window's owned above it, siblings in the order they had.
- The branch of the window moved goes highest when it goes up and lowest
  when it goes down or under one of its own group.
- SWP_NOOWNERZORDER moves the window alone, above or below its owner.
- Setting an owner of a window on show moves nothing until the next move.
