---
program: zorder1858.c
issues: [1858, 1859]
prints: "the desktop's Z order of two processes' windows after SetWindowPos(HWND_BOTTOM), SetWindowPos(hwnd, another process's window) and HWND_TOP, with the foreground and without, and what WindowFromPoint answers over another process's child window, window region and layered WS_EX_TRANSPARENT window"
kept_as: []
---

# zorder1858

| Program | Prints | Kept as |
| --- | --- | --- |
| `zorder1858.c` (`cl /nologo /W3 /MT zorder1858.c user32.lib gdi32.lib`, x64), run with no argument as process A; it starts itself as `zorder1858.exe b` for process B | one line per case: its name, `[...]` the Z order of the probe's windows from the top (`*` the foreground window) and `fg=`; for WindowFromPoint the point and the window it gave | inline, in `crates/otw-win32-core/src/win32/user/stacking_tests.rs` and `zorder_tests.rs` |

A has A1 (100,100) and A2 (150,150), 400 x 300, overlapped windows. B
has B1 (200,200) with a child button B1c at (250,150) of its client
area, B2 (250,250) with a window region of 0,0-100,100, and B3, a
layered WS_EX_TRANSPARENT popup at (300,120) 200 x 60 shown without
activation; B2 takes the foreground. The foreground lock timeout is left
as it is.

Run: 51522774584, 2026-12-24, Windows Server 2022 and 2025, the same; a
workflow of its own on branch `ci-1857` (deleted).

What it showed:

- Setup `[ B3 *B2 B1 A2 A1 ]`.
- WindowFromPoint from A: inside B2's region B2; in B2's rectangle but
  outside its region the window under it (B1), or B1's child B1c where
  it is; on B3 (layered, WS_EX_TRANSPARENT) the window under it (A2).
  B1c disabled: B1.
- SetWindowPos(HWND_BOTTOM) puts the window under every window of every
  process, with the foreground or without (`bg-a2-bottom
  [ B3 *B2 B1 A1 A2 ]`); the foreground window put there keeps the
  foreground and stays active (`fg-a2-bottom [ B3 B2 B1 A1 *A2 ]`).
- It stays at the bottom while another window of its process is
  activated (`fg-a1-activated [ *A1 B3 B2 B1 A2 ]`).
- SetWindowPos(hwnd, another process's window) puts it right under that
  window, without the foreground too, raising it past B's other window
  (`bg-a1-after-b2 [ B3 *B2 A1 B1 A2 ]`) or lowering the foreground
  window (`fg-a1-after-b1 [ B3 B2 B1 *A1 A2 ]`).
- SetWindowPos(HWND_TOP) without the foreground puts it right under the
  foreground window, not on top (`bg-a2-top [ B3 *B2 A2 A1 B1 ]`); so
  does SetForegroundWindow refused (`b1-foreground [ *A1 B1 B3 B2 A2 ]`).

OTW: `zorder::lowered` (the windows put at the bottom, under every
program's other windows), `zorder::under_other` (the program goes right
under the other window's program: the desktop draws a program's windows
together), `zorder::raise_under_foreground`, and `zorder::Hit` for
WindowFromPoint over another process's windows.
