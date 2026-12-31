---
program: ncmouse1600.c
issues: [1600, 1615, 1616, 1617, 1639, 1640, 1651, 1663, 1664, 1687, 1696]
prints: "A plain window clicked, dragged and double-clicked on each part of its frame (menu bar, system menu icon, caption, edge, corner, caption buttons, maximized too), passing everything to DefWindowProc and eating WM_SYSCOMMAND; SC_MOVE | HTCAPTION sent from WM_LBUTTONDOWN; WM_SYSCOMMAND sent by the program: every message with its depth, wParam and lParam, then the window's rectangle. Round r1615: menus closing (bar popups, a submenu, the system menu, TrackPopupMenu), the caption moved 1 to 6 pixels or held, SC_MOUSEMENU sent with the button held or up. Round r1639: TrackPopupMenu's and TrackPopupMenuEx's answer and last error for every way a popup ends, and the menu WM_MENUSELECT names for the system menu's place. Round r1651: a menu's owner destroyed while the menu is up (a popup, a bar's, the system menu; from a posted message, a timer, WM_ENTERIDLE, WM_INITMENUPOPUP, WM_MENUSELECT, WM_COMMAND; its parent or owner window destroyed; its thread ending), each message with its window; TrackPopupMenuEx's TPMPARAMS cbSize other than 0 and 20. Round r1664: what the menu loop (popup, bar, system menu), the move and size loops (keys, caption, edge), a scroll bar's loop and DragDetect do with the thread's posted messages, thread messages, timers, paints, messages sent from another thread, posted keys and WM_QUIT, and what a WH_MSGFILTER hook is shown and can take. Round r1696: the same for a scroll bar's thumb, a scroll bar control's thumb and arrow, the caption held still (maximized too), a caption button held, DoDragDrop, a list view's drag detection and marquee, a tree view's, a trackbar's and a header's; the hook and the closing WM_MENUSELECT of a destroyed owner's menu and of SC_MOUSEMENU; the order GetMessage and PeekMessage give the thread's messages in (posted to its windows and to it, filters, PM_QS_*, sent, input, WM_QUIT, paints, timers)"
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/ncmouse1600-windows.txt
  - crates/otw-win32-controls/src/win32/testdata/ncmouse1600-r1615-windows.txt
  - crates/otw-win32-controls/src/win32/testdata/ncmouse1600-r1639-windows.txt
  - crates/otw-win32-controls/src/win32/testdata/ncmouse1600-r1651-windows.txt
  - crates/otw-win32-controls/src/win32/testdata/ncmouse1600-r1664-windows.txt
  - crates/otw-win32-controls/src/win32/testdata/ncmouse1600-r1696-windows.txt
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
  before WM_DESTROY (#1651; round r1651 below).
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

## Round r1651 (#1651)

`ncmouse1600.exe r1651` (workflow copy with that argument on branch
`ci-1651`): run 51331086673, 2026-12-23, Server 2025 kept as
`ncmouse1600-r1651-windows.txt`, replayed by
`user::ncmouse_tests::r1651` (all but the thread's steps, #1663);
Server 2022 the same but for the order of the main window's activation
messages as the thread's window goes. Each line names the window it
went to; the destroy's own messages (hiding, activation, focus,
WM_DESTROY, WM_NCDESTROY, WM_PARENTNOTIFY) are logged too. What it
settled:

- DestroyWindow of a menu's owner ends the menu first thing, before its
  parent's WM_PARENTNOTIFY, before it is hidden (WM_WINDOWPOSCHANGING
  97) and hands the activation on: the owner hears WM_CAPTURECHANGED 0,
  WM_UNINITMENUPOPUP of each popup open, the innermost first (ctxsub
  then ctx; more2 then file2; the system menu with lParam 20000000),
  WM_MENUSELECT 0 FFFF 0 and WM_EXITMENULOOP (1 for TrackPopupMenu, 0
  for a bar's loop). With TPM_NONOTIFY only WM_CAPTURECHANGED and the
  closing WM_MENUSELECT. The same whether the DestroyWindow comes from a
  posted WM_APP, WM_COMMAND, the owner's WM_TIMER, WM_ENTERIDLE or
  WM_MENUSELECT, for a popup tracked (w2 active or not, its system menu
  tracked), the bar alone (F10), the bar's popups (File, More > Deep)
  and the system menu (Alt+Space, the icon; with a bar and without).
  (Unlike a loop ending by itself, the capture goes before the popups'
  WM_UNINITMENUPOPUP.) TrackPopupMenu returns 1, with TPM_RETURNCMD 0.
- Destroyed in WM_INITMENUPOPUP: WM_CAPTURECHANGED, WM_MENUSELECT 0 FFFF
  0, WM_EXITMENULOOP, no WM_UNINITMENUPOPUP; TrackPopupMenu returns 0
  without TPM_RETURNCMD too.
- The owner a child of the window destroyed: nothing is sent for the
  menu (the child hears only WM_DESTROY and WM_NCDESTROY after its
  parent's WM_DESTROY); TrackPopupMenu returns 1. The child itself
  destroyed: the menu ends before WM_PARENTNOTIFY.
- The owner owned by the window destroyed: that window is hidden, then
  the owner's DestroyWindow ends the menu as above.
- Another window destroyed: the menu stays up.
- The owner's thread ending (ExitThread from WM_APP, TerminateThread):
  nothing is sent to its window, which is gone afterwards; a menu tracked
  afterwards on the main thread works (#1663).
- The menu loop dispatches the owner's posted messages and timers
  (#1664; round r1664 below).
- TrackPopupMenuEx with a TPMPARAMS cbSize of 1, 4, 16, 19, 21, 24, 40,
  0x7FFFFFFF or 0xFFFFFFFF: 0, ERROR_INVALID_PARAMETER (87), nothing
  sent; only 20 is taken.

## Round r1664 (#1664, #1663)

`ncmouse1600.exe r1664` (workflow copy with that argument on branch
`ci-1664`): runs 51337067752 (the first 14 steps) and 51338294033 (kept,
all 17), 2026-12-23, Server 2025 kept as `ncmouse1600-r1664-windows.txt`,
replayed by `user::ncmouse_tests::r1664`; Server 2022 the same but for
where a timer fell among the posted messages and the thread timer's id.
The probe has a window procedure of its own for the round, a
WH_MSGFILTER hook on the main thread (`filter CODE WINDOW MESSAGE`), and
logs a line once (one that repeats the last is left out). What it
settled:

- The menu loop (a popup tracked, the bar by F10 or a click, the system
  menu by Alt+Space) hands out the thread's messages while it is up: a
  message posted to the owner or to another window of the thread goes to
  the hook (MSGF_MENU, 2) and then to its window, at the loop's depth; a
  message posted to the thread goes to the hook only; the windows'
  timers and a thread timer's TIMERPROC are called; windows invalidated
  get WM_PAINT; a message another thread sends is carried out. Messages
  posted before TrackPopupMenu come right after WM_INITMENUPOPUP, before
  the first WM_ENTERIDLE, in the order they were posted.
- WM_ENTERIDLE (wParam 2, lParam the last popup's window, 0 with the bar
  alone) comes whenever the loop has nothing left after taking a posted
  message, an input event or anything the hook took; not after a timer,
  a paint or a sent message dispatched.
- WM_KEYDOWN posted to the owner is the loop's input: Down selects the
  first item (WM_MENUSELECT c9 80), Escape closes the popup. WM_QUIT
  posted to the thread goes to the hook and is gone: the menu stays up,
  and none waits after TrackPopupMenu.
- The hook answering nonzero keeps a posted message or a timer from its
  window (WM_ENTERIDLE follows it), keeps a posted key from the loop, and
  keeps each WM_MENUSELECT (the hook is shown every WM_MENUSELECT the
  loop sends, before it is sent) from the owner.
- The move and size loops hand them out too: MSGF_MOVE (3) for the
  caption dragged, MSGF_SIZE (4) for an edge dragged and for SC_MOVE and
  SC_SIZE by the keys. Their own input (Escape, the release) is not
  shown to the hook (#1688). A window sized by the mouse got its
  WM_PAINT after the loop (#1693).
- A scroll bar's arrow held: the same, MSGF_SCROLLBAR (5); its own
  repeat timer (0xFFFE) goes to the hook and makes WM_VSCROLL 1; its
  WM_LBUTTONUP has wParam 0. The press went out as WM_SYSCOMMAND (wParam
  & 0xFFF0 0xF080) first (#1692).
- DragDetect hands out nothing: the posted messages and timers come
  from the program's own loop after it returns 1.

## Round r1696 (#1696, #1687)

`ncmouse1600.exe r1696` (built with `ole32.lib uuid.lib comctl32.lib`
too; workflow copy with that argument on branch `ci-1696`): runs
51350920258 (all but the last nine steps) and 51351884421 (kept, all
42), 2026-12-23, Server 2025 kept as `ncmouse1600-r1696-windows.txt`,
replayed by `user::ncmouse_tests::r1664::r1696` (the list view's steps
by comctl32's `tests::list_loops`); Server 2022 the same but for the
thread timer's id, the order w2 and win are painted in and a list view's
own timers. The steps use round r1664's window procedure, hook, posts,
timers and log, a send from the helper by SendMessageTimeout (3 s), and
mark a press the program's loop gave a control (`press left
dispatched`, `press returned`). What it settled:

- A scroll bar's thumb dragged (the window's own bar): the thread's
  posted messages, timers, paints and sent messages are handed out past
  the hook with MSGF_SCROLLBAR (5), a thread message to the hook alone;
  the release is shown to the hook. A scroll bar control's thumb and
  held arrow do the same in the control's own loop (OTW's control has
  neither, #1723).
- The caption pressed and held still: until it is the move loop (500
  ms, or a move of 4) a SendMessage from another thread is answered and
  nothing else; WM_CAPTURECHANGED (lParam 0) comes when that wait ends,
  then WM_ENTERSIZEMOVE and the loop hands out everything with MSGF_MOVE
  (3). A maximized window's caption held still begins the loop too
  (WM_ENTERSIZEMOVE, MSGF_MOVE, WM_CAPTURECHANGED and WM_EXITSIZEMOVE at
  the release), the window staying maximized.
- A caption button held (Close let go on it, Maximize moved off): a
  SendMessage is answered meanwhile, nothing else is (no hook); the
  posted messages, paints and timers come from the program's loop after
  WM_CAPTURECHANGED and the WM_SYSCOMMAND.
- DoDragDrop: the messages posted to the thread's windows, its timers (a
  TIMERPROC called), paints and sent messages are carried out, none
  shown to the hook; a message posted to the thread is gone;
  QueryContinueDrag is asked again after each; GiveFeedback (no target)
  only once, after the first. WM_KEYDOWN Escape posted to the window is
  the drag's input (QueryContinueDrag's fEscapePressed 1, then
  DRAGDROP_S_CANCEL 40101); WM_QUIT posted to the thread ends it at once
  with E_FAIL (80004005) and is posted again (the program's loop gets it,
  wParam 7). Let go: DRAGDROP_S_DROP (40100), effect 0. With the pointer
  still, QueryContinueDrag comes about every 50-80 ms (`qcd-stats`, not
  replayed).
- comctl32 (version 5, no manifest): a list view's drag detection of an
  item (either button) or of empty space hands out everything past the
  hook with MSGF_COMMCTRL_BEGINDRAG (0x4200), its marquee with
  MSGF_COMMCTRL_DRAGSELECT (0x4202), before LVN_BEGINDRAG,
  LVN_BEGINRDRAG or the marquee's end. A tree view's drag detection the
  same with 0x4200 before TVN_BEGINDRAG (OTW's tree view detects no drag,
  #1724). A trackbar's thumb and a header's divider run no loop (the
  press returns at once; the program's loop carries on).
- The hook is shown the closing WM_MENUSELECT (0 ffff 0) of a menu whose
  owner is destroyed while it is up, and of SC_MOUSEMENU sent with the
  button up, with MSGF_MENU (2), as every other of the loop's.
- #1687, the thread's own GetMessage and PeekMessage: what other threads
  sent is carried out first; then the messages posted to the thread and
  to its windows in one order, the order they were posted (filtered by
  window: that window's; by (HWND)-1: the thread's; by range: those in
  it, in that order); then WM_QUIT (PostQuitMessage), but only once no
  posted message is left at all, whatever the call's filter (after
  messages posted after it; with the window's filter too, once nothing
  else is posted; not with (HWND)-1 or another window while one waits);
  then input (keys typed before the posts come after them, and after
  WM_QUIT); then WM_PAINT; then WM_TIMER (the thread's TIMERPROC timer
  too, for a call by range). PM_QS_INPUT gives input only, PM_QS_PAINT
  WM_PAINT only, PM_QS_POSTMESSAGE the posted messages, WM_QUIT and
  WM_TIMER, PM_QS_SENDMESSAGE nothing; sent messages are carried out
  whatever the flags, and a call with PM_QS_PAINT that carried one out
  gave nothing.
