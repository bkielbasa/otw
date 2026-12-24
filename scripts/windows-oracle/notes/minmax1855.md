---
program: minmax1855.c
issues: [1855]
prints: "A window normal or maximized, minimized by SW_MINIMIZE, SW_SHOWMINIMIZED, SW_SHOWMINNOACTIVE and SW_FORCEMINIMIZE, then restored by SW_RESTORE, SW_SHOWNORMAL, SW_SHOW, SW_SHOWNA, SW_SHOWNOACTIVATE, OpenIcon and WM_SYSCOMMAND SC_RESTORE: its WS_VISIBLE, WS_MINIMIZE and WS_MAXIMIZE, IsIconic, IsZoomed, IsWindowVisible, GetWindowPlacement's flags and showCmd, whether its rect is the maximized one; a child's IsWindowVisible while it is minimized"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/minmax1855-windows.txt
---

# minmax1855: `minmax1855.c`

`cl /nologo /W3 /MT minmax1855.c` (x64 and x86), workflow
`minmax1855.yml`, Server 2025 and Server 2022 in a matrix (run from the
throwaway branch `ci-1855`).

## Runs

- 51544999553 (2026-12-24): all four outputs the same. Kept: Server
  2025's x64 output but `exit=`.

## What Windows does

- A minimized window keeps WS_VISIBLE: IsWindowVisible TRUE, its child's
  too, whichever command minimized it. Hidden while minimized
  (SW_HIDE), it is minimized and not visible; SW_SHOW shows it minimized.
- Minimized from maximized: WS_MINIMIZE alone (no WS_MAXIMIZE), IsZoomed
  FALSE, GetWindowPlacement flags WPF_RESTORETOMAXIMIZED (2), showCmd 2.
  A maximized window: flags 2, showCmd 3.
- SW_RESTORE, SW_SHOWNOACTIVATE and SC_RESTORE restore it maximized again
  (at the maximized rect); SW_SHOWNORMAL and OpenIcon at its normal size,
  the placement's flags still 2 (showCmd 1). SW_SHOW and SW_SHOWNA leave
  it minimized. From normal, every one of those but SW_SHOW and SW_SHOWNA
  restores it (SW_SHOWNOACTIVATE too).
- SW_SHOWNORMAL of a maximized window (never minimized): flags 0.
