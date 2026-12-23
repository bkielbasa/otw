---
program: ncmouse1600.c
issues: [1600, 1615, 1616, 1617, 1639, 1640]
prints: "A plain window clicked, dragged and double-clicked on each part of its frame (menu bar, system menu icon, caption, edge, corner, caption buttons, maximized too), passing everything to DefWindowProc and eating WM_SYSCOMMAND; SC_MOVE | HTCAPTION sent from WM_LBUTTONDOWN; WM_SYSCOMMAND sent by the program: every message with its depth, wParam and lParam, then the window's rectangle. Round r1615: menus closing (bar popups, a submenu, the system menu, TrackPopupMenu), the caption moved 1 to 6 pixels or held, SC_MOUSEMENU sent with the button held or up. Round r1639: TrackPopupMenu's and TrackPopupMenuEx's answer and last error for every way a popup ends, and the menu WM_MENUSELECT names for the system menu's place"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/ncmouse1600-windows.txt
  - crates/otw-win32-core/src/win32/testdata/ncmouse1600-r1615-windows.txt
  - crates/otw-win32-core/src/win32/testdata/ncmouse1600-r1639-windows.txt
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
  F095, with lParam 0 or a point +54,+60 from the window's corner, in
  the client area: the probe found "item 0" before the window was put
  back) gives WM_ENTERMENULOOP, WM_EXITMENULOOP, WM_EXITMENULOOP and
  opens nothing; SC_KEYMENU 0 selects the bar; SC_CLOSE | 3 is WM_CLOSE,
  SC_MAXIMIZE | 2 maximizes.

## Round r1615 (#1615, #1616, #1617)

`ncmouse1600.exe r1615` (workflow copy with that argument on branch
`ci-1615`): the File popup gets a submenu (More > Deep), a tracked popup
(Alpha, Beta > Gamma); WM_MENUSELECT, WM_COMMAND and
WM_UNINITMENUPOPUP's lParam are logged too. Runs 51314453484 (its
#1617 points were in the client area, found before the window was put
back) and 51315190811 (kept), 2026-12-23, Server 2025 and 2022 the
same. What it settled:

- WM_UNINITMENUPOPUP (wParam the menu, lParam 0, the system menu
  0x20000000: MF_SYSMENU in the high word) as each popup closes, the
  innermost first: a submenu by Escape or Left, then WM_MENUSELECT of
  its item in the popup it came from; a bar's popup by Escape or a move
  along the bar, then WM_MENUSELECT of its bar item again ("0 90 bar",
  "0 2090" for the system menu's place); at the loop's end (Alt, an item
  chosen, a click elsewhere) all of them with nothing between, then
  WM_CAPTURECHANGED, WM_MENUSELECT 0 FFFF 0, WM_EXITMENULOOP, then the
  posted WM_COMMAND. TrackPopupMenu's own popup is told after
  WM_CAPTURECHANGED (its submenus before); WM_EXITMENULOOP has wParam
  1; with TPM_NONOTIFY only WM_CAPTURECHANGED and the closing
  WM_MENUSELECT. TrackPopupMenu returns 1 for a cancelled menu too.
- A caption press is a move only once the pointer goes 4 pixels
  (SM_CXDRAG, SM_CYDRAG) either way: 1 to 3, -3,-3 and +2,+2 start
  nothing (WM_CAPTURECHANGED alone), 4 to 6 do, the first WM_MOVING by
  all of it; or once it is held still 550 ms (450 ms is a click): then
  WM_ENTERSIZEMOVE, no WM_MOVING, and at the release WM_CAPTURECHANGED
  and WM_EXITSIZEMOVE.
- SC_MOUSEMENU (F090, F093, F095) with the button up, wherever the
  pointer is (client area, bar item, icon) and whatever lParam:
  WM_ENTERMENULOOP, WM_EXITMENULOOP, WM_MENUSELECT 0 FFFF 0,
  WM_EXITMENULOOP. With the button held: lParam's point on a bar item
  tracks the bar from it (F090 as F095), the pointer in the client area
  aside; lParam 0 (or off the bar) WM_ENTERMENULOOP, WM_INITMENU of the
  bar, WM_CAPTURECHANGED, WM_MENUSELECT 0 FFFF 0, WM_EXITMENULOOP, the
  release then the window's WM_LBUTTONUP.

## Round r1639 (#1639, #1640)

`ncmouse1600.exe r1639` (workflow copy with that argument on branch
`ci-1639`): run 51320944469, 2026-12-23, Server 2025 kept as
`ncmouse1600-r1639-windows.txt`, replayed by
`user::ncmouse_tests::r1639`; Server 2022 the same but for the last
error of the bar and of an empty menu tracked (2 on 2025, 0 on 2022).
What it settled:

- TrackPopupMenu and TrackPopupMenuEx without TPM_RETURNCMD return 1
  however the menu ends: an item chosen (by Enter or a click; its
  WM_COMMAND is posted, with TPM_NONOTIFY too), Escape, a click in the
  client area or on the menu bar (which then opens the bar's menu), a
  grayed item chosen and then Escape, EndMenu meanwhile, the owner
  destroyed meanwhile. With TPM_RETURNCMD the command or 0. The last
  error is 0 afterwards (it was set to 42 before).
- TPM_NONOTIFY still sends WM_MENUSELECT of the items selected.
- EndMenu returns 1 and leaves the last error; the loop then ends as
  any other (WM_CAPTURECHANGED, WM_UNINITMENUPOPUP, WM_MENUSELECT 0
  FFFF 0, WM_EXITMENULOOP).
- A second TrackPopupMenu while one is up returns 0,
  ERROR_POPUP_ALREADY_ACTIVE (1446), sending nothing.
- The owner destroyed meanwhile: the menu ends inside DestroyWindow,
  before WM_DESTROY (#1651).
- Refused, nothing sent, 0: menu 0 or 0x1234 ERROR_INVALID_MENU_HANDLE
  (1401); owner 0 or 0x1234 ERROR_INVALID_WINDOW_HANDLE (1400);
  TrackPopupMenuEx with a TPMPARAMS of cbSize 0 ERROR_INVALID_PARAMETER
  (87) (NULL is fine).
- A menu bar tracked opens as a popup and returns 1; an empty popup
  returns 0 even without TPM_RETURNCMD: WM_ENTERMENULOOP, WM_INITMENU,
  WM_INITMENUPOPUP, WM_CAPTURECHANGED, WM_EXITMENULOOP, then
  WM_UNINITMENUPOPUP, no closing WM_MENUSELECT.
- The system menu's place in the bar (by the arrow keys, F10 then
  Left, Alt+Space, the caption's icon): WM_MENUSELECT wParam 0 / 2090
  (a090 from the icon: MF_MOUSESELECT) names a menu of the window's own:
  one item, a popup whose submenu is GetSystemMenu's menu,
  GetMenuItemID -1, GetMenuState 790 (7 items, MF_POPUP | MF_HILITE);
  the same menu each time, still a menu after the loop, one per window.
  GetSystemMenu(hwnd, FALSE) returns the system menu before and after.
  A window without a bar is told that menu in WM_INITMENU too. Alt+Space
  opens the system menu in the bar's ring with Restore selected, as the
  keys along the bar do.
