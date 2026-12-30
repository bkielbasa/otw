---
program: place3020.c
issues: [3020]
prints: "for a window that is normal, maximized, minimized (from normal and from maximized), hidden, or hidden and maximized, and for each show command with WINDOWPLACEMENT's flags 0 and 2: where SetWindowPlacement leaves it, its IsWindowVisible, IsIconic and IsZoomed, GetWindowPlacement's answer, and where SW_RESTORE and SW_SHOWNORMAL put it after that; and the state and place a window has in each message of being maximized"
kept_as: []
---

# place3020: `place3020.c`

Built `cl /nologo /W3 place3020.c user32.lib`, x64, no manifest, by
`place3020.yml` on the throwaway branch `ci-3020` (deleted), Windows Server
2025 and 2022 in a matrix. Run 52721404879 (2026-12-30). 107 of the 108
lines are the same; in Server 2022's "minimized show 3 flags 0" the window
was a 160 x 39 icon's rectangle and not maximized, though the same call
with flags 2 maximized it. The answers are the table in
`crates/otw-win32-core/src/win32/user/placement_tests.rs`.

Why: Qt shows a window maximized and then calls SetWindowPlacement with the
place it has when restored; OTW moved the maximized window there.

Run 52737631525 (2026-12-30) added the "ask" lines, the same on both but
for the work area's height. In its table Server 2022 had two odd lines of
the same kind (a minimized window with flags 2 restored as an icon's
rectangle), Server 2025 none.

- A window being maximized is not maximized yet while it handles the first
  WM_GETMINMAXINFO: IsZoomed 0, no WS_MAXIMIZE, GetWindowPlacement's show 1
  (2 and iconic for a minimized one). From WM_WINDOWPOSCHANGING on, and in
  the WM_GETMINMAXINFO DefWindowProc sends out of it, it is, and
  GetWindowRect is still the old place. Audacity 4 answers
  WM_GETMINMAXINFO with its own place as ptMaxPosition, but only when it is
  maximized already; so the answer is never used on Windows.
- A WS_POPUP window with a caption, a sizing frame and both boxes fills the
  work area as an overlapped one does, its frame outside.
- SetWindowPlacement of a normal window to maximized places it at the
  rectangle first, then maximizes it.
- rcNormalPosition is where the window goes when restored, whatever it is
  now. A maximized window does not move.
- SW_HIDE, SW_SHOW and SW_SHOWNA leave a maximized window maximized and a
  minimized one minimized. SW_SHOWNORMAL, SW_SHOWNOACTIVATE and SW_RESTORE
  put it at the rectangle, one minimized from maximized too.
- WPF_RESTORETOMAXIMIZED in the flags, and it alone, says whether a window
  that is minimized after the call is maximized again by SW_RESTORE:
  without it one minimized from maximized is not, with it one that never
  was maximized is. It does nothing to a window that is not minimized.
