---
program: ncmouse1600.c
issues: [1600]
prints: "A plain window clicked, dragged and double-clicked on each part of its frame (menu bar, system menu icon, caption, edge, corner, caption buttons, maximized too), passing everything to DefWindowProc and eating WM_SYSCOMMAND; SC_MOVE | HTCAPTION sent from WM_LBUTTONDOWN; WM_SYSCOMMAND sent by the program: every message with its depth, wParam and lParam, then the window's rectangle"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/ncmouse1600-windows.txt
---

# ncmouse1600: `ncmouse1600.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `ncmouse1600.c` (`cl /nologo /W3 /MT ncmouse1600.c user32.lib gdi32.lib`, x64; workflow `ncmouse1600.yml` on branch `ci-1600`, Server 2025 and Server 2022 in a matrix) | `step NAME`, the window's rectangle, `msg DEPTH MESSAGE wParam lParam (+x,+y)` for the frame's mouse messages, WM_SYSCOMMAND (and `ret`), the menu and move/size loop's messages, then `after: RECT zoomed iconic` | `crates/otw-win32-core/src/win32/testdata/ncmouse1600-windows.txt` (Server 2025; 2022 differs only in the work area), replayed by `user::ncmouse_tests` |

Runs 51299927884 (did not build), 51300187887 (the icon missed: on
Windows 10 and later `rcTitleBar` begins after the icon), 51300657435
and 51301121610 (kept), 2026-12-23. What it settled:

- A press on the frame is WM_NCLBUTTONDOWN, whose DefWindowProc sends
  the window WM_SYSCOMMAND with the part in the low four bits and
  lParam the press's screen point: the menu bar SC_MOUSEMENU | HTMENU
  (F095), the icon SC_MOUSEMENU | HTSYSMENU (F093), the caption SC_MOVE
  | HTCAPTION (F012, maximized too), an edge or corner SC_SIZE | WMSZ
  (F002 right, F008 bottom right). DefWindowProc's WM_SYSCOMMAND starts
  the menu loop or the move/size loop; a window that answers it without
  DefWindowProc gets none of it (no WM_ENTERMENULOOP, no
  WM_ENTERSIZEMOVE), and then hears the release as WM_NCLBUTTONUP.
- The icon's menu is the system menu in the bar's ring: WM_ENTERMENULOOP,
  WM_INITMENU of the bar, WM_INITMENUPOPUP of the system menu (HIWORD
  1). Pressed again as a double-click while it is up: the loop ends and
  SC_CLOSE is posted with lParam 0; with WM_SYSCOMMAND eaten the second
  press is WM_NCLBUTTONDBLCLK HTSYSMENU and SC_CLOSE | HTSYSMENU (F063).
- The caption double-clicked: WM_NCLBUTTONDBLCLK HTCAPTION, SC_MAXIMIZE
  | HTCAPTION (F032), maximized SC_RESTORE | HTCAPTION (F122), also when
  the window eats WM_SYSCOMMAND (the first press's SC_MOVE then started
  nothing). A caption press without a move: WM_CAPTURECHANGED alone, no
  WM_ENTERSIZEMOVE.
- The caption buttons: WM_CAPTURECHANGED (lParam 0) when let go, then
  plain SC_MINIMIZE, SC_MAXIMIZE, SC_RESTORE or SC_CLOSE, lParam the
  press's point.
- SC_MOVE | HTCAPTION sent with lParam 0 from WM_LBUTTONDOWN (after
  ReleaseCapture), and WM_NCLBUTTONDOWN HTCAPTION sent with lParam 0,
  run the move loop from where the pointer is: dragged +30,+20, the
  window moves +30,+20.
- Sent by the program with the button up, SC_MOUSEMENU (F090, F093,
  F095, with lParam 0 or a point on the bar) gives WM_ENTERMENULOOP,
  WM_EXITMENULOOP, WM_EXITMENULOOP and opens nothing; SC_KEYMENU 0
  selects the bar; SC_CLOSE | 3 is WM_CLOSE, SC_MAXIMIZE | 2 maximizes.
