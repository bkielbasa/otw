---
program: track925.c
issues: [925, 922]
prints: "the smallest and largest size of a window (#925): SM_CXMINTRACK and the like, the size after CreateWindowEx ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/track925-windows.txt
---

# track925: `track925.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `track925.c` | the smallest and largest size of a window (#925): SM_CXMINTRACK and the like, the size after CreateWindowEx, SetWindowPos, MoveWindow, DeferWindowPos and SetWindowPlacement of 10 x 10 and 30000 x 30000 for 44 styles, and the messages (WM_GETMINMAXINFO, WM_WINDOWPOSCHANGING before and after DefWindowProc, HCBT_CREATEWND) under eight window procedures; MenuItemFromPoint over an open popup menu, a menu bar and menus that are not there (#922) | `crates/otw-win32-core/src/win32/testdata/track925-windows.txt` |

Runs 50481279292, 50481463548, 50481603954 and 50481905052 (2026-12-19,
Windows Server 2025 10.0.26100.34034 and Server 2022 10.0.20348.6019,
`cl /nologo /W3 track925.c user32.lib gdi32.lib`, run as `track925.exe`,
x64, from a workflow of its own on branch `ci-925` with both runners in
a matrix): #925 and #922. The last run's Server 2025 output is kept;
Server 2022's differs in the work area's height and in a popup menu's
widths and its separator's height. What it settled:

* A window's size is held when it has WS_THICKFRAME or is neither
  WS_POPUP nor WS_CHILD; a WS_POPUP or WS_CHILD window without a sizing
  frame, captioned or not, a tool window or not, takes any size and is
  sent no WM_GETMINMAXINFO.
* DefWindowProc's WM_WINDOWPOSCHANGING does it, for a placement without
  SWP_NOSIZE (also one that asks for the size the window has): it sends
  WM_GETMINMAXINFO and writes the held size into the WINDOWPOS. A
  window that answers WM_WINDOWPOSCHANGING itself, and
  SWP_NOSENDCHANGING, get the size asked for. MoveWindow,
  DeferWindowPos and SetWindowPlacement are held like SetWindowPos.
* WM_GETMINMAXINFO comes filled in: ptMaxSize the screen (a child's: its
  parent's client area) and the window's two frames, ptMaxPosition
  minus a frame, ptMinTrackSize SM_CXMINTRACK x SM_CYMINTRACK (136 x 39:
  a caption over a client area 120 wide) for a captioned window, the two
  frames for a tool window (16 x 16) and an uncaptioned one (14 x 14: a
  sizing frame without a caption is 7), ptMaxTrackSize SM_CXMAXTRACK x
  SM_CYMAXTRACK (the screen, two frames and 4: 1044 x 788).
  DefWindowProc changes nothing in it.
* The held size is no more than ptMaxTrackSize and no less than
  ptMinTrackSize, the smallest winning (at least 500 x 400 and at most
  150 x 120: 500 x 400), nor less than a floor the window cannot lower:
  136 x 39 for a window with either bit of WS_CAPTION (WS_POPUP |
  WS_THICKFRAME | WS_BORDER too), 42 x 39 for a tool window with a
  system menu and 20 x 39 without, 14 x 14 without a caption.
* CreateWindowEx sends WM_GETMINMAXINFO to the same windows, after
  HCBT_CREATEWND and before WM_NCCREATE (whose CREATESTRUCT still says
  the size asked for), and holds the size between what the window left
  there, with the two frames as the only floor: a window that says 20 x
  20 is made 20 x 20 and held to 136 x 39 at its first SetWindowPos; a
  tool window is made 16 x 16.
* MenuItemFromPoint: the item whose rectangle (GetMenuItemRect's) holds
  the point; an open popup menu's whatever the window given (its owner,
  none, the popup's own, the desktop), a separator and a grayed item
  like any other, -1 on the popup's edge; a menu bar's only for the
  window that has it; -1 for a popup menu that is not open, for no menu
  and for what is no menu.
