---
program: redraw2901.c
issues: [2901]
prints: "Painting while WM_SETREDRAW is off: per window told so (a popup, its child, its grandchild) and with the InvalidateRect before or after, the grandchild's WM_PAINTs, GetUpdateRect and IsWindowVisible after InvalidateRect, UpdateWindow, RedrawWindow(RDW_UPDATENOW) and a message loop, off and on again; `hide` rounds do the same with ShowWindow"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/redraw2901-windows.txt
---

# redraw2901: `redraw2901.c`

`cl /nologo /W3 /MT redraw2901.c user32.lib` (x64 and x86), workflow
`redraw2901.yml`, Server 2025 and Server 2022 in a matrix (run from the
throwaway branch `ci-2901`).

## Runs

- 52648500686 (2026-12-30): all four outputs the same.

## What Windows does

- While a window or one above it has had WS_VISIBLE taken by WM_SETREDRAW
  FALSE, InvalidateRect adds nothing to its update region, and neither
  UpdateWindow, RedrawWindow with RDW_UPDATENOW nor the message loop
  sends it WM_PAINT.
- WM_SETREDRAW FALSE drops an update already pending, of the window and
  of its children. TRUE invalidates nothing; the program's RedrawWindow
  paints.
- After ShowWindow hid and showed one of the three, the grandchild has an
  update pending (unlike after WM_SETREDRAW).

## Kept and replayed

- `crates/otw-win32-core/src/win32/testdata/redraw2901-windows.txt`:
  `crates/otw-win32-core/src/win32/user/redraw2901_tests.rs` replays the
  `redraw` rounds (32- and 64-bit).
