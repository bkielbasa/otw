---
program: wrap897.c
issues: [897, 898, 899, 895]
prints: "a menu bar too narrow for its items (#897): the items' rectangles, the client area and WM_NCHITTEST in ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/wrap897-windows.txt
---

# wrap897: `wrap897.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `wrap897.c` | a menu bar too narrow for its items (#897): the items' rectangles, the client area and WM_NCHITTEST in windows of ten widths and four frames, a window too low for its rows, what AppendMenu, RemoveMenu, DrawMenuBar and SetMenu tell the window, the keys and the mouse across the rows, MF_MENUBREAK, MF_MENUBARBREAK and MF_HELP; a list view in list, icon and small-icon view (#898): the scroll bar styles, client area and GetScrollInfo item by item, every WM_HSCROLL / WM_VSCROLL code with the bar's nPos and nTrackPos before and after, a thumb dragged with SendInput, LVM_ENSUREVISIBLE, LVM_SCROLL, the wheel, a program's own SetScrollInfo, LVS_NOSCROLL; a tree view with a row wider than it (#899): the same for its horizontal bar, with TVS_NOHSCROLL, TVS_NOSCROLL, lines and full-row selection; a click into a WS_EX_NOACTIVATE window whose procedure is DefWindowProc, or answers WM_MOUSEACTIVATE with each of its four values (#895): every activation, focus, button and key message of the popup and its owner. Run as `wrap897.exe menu`, `lists`, `trees` and `activate` | `crates/otw-win32-core/src/win32/testdata/wrap897-windows.txt` (the four outputs one after the other) |

Run 50468784227 (2026-12-19, Windows Server 2025 10.0.26100.34034 and
Server 2022 10.0.20348.6019, `cl /nologo /W3 wrap897.c user32.lib
gdi32.lib comctl32.lib`, run as `wrap897.exe menu`, `lists`, `trees` and
`activate`, x64, no manifest (comctl32 version 5), from a workflow of its
own on branch `ci-897`): #897, #898, #899 and #895. Server 2025's output
is kept, the four parts in one file; Server 2022's differs by a pixel in
some label widths. (The kept file's "(SetActiveWindow(P) gives A)" lines
said the window's handle in that run; the program now prints its name.)
What it settled:

* A menu bar lays its items out left to right and starts a new row with
  the item that would end past the bar's right edge, and with one that
  has MF_MENUBREAK or MF_MENUBARBREAK; rows are 19 (SM_CYMENUSIZE), the
  bar its rows and one line, the client area under it (never less than
  0 high: the window's bottom frame cuts the bar). The first MF_HELP
  item and those after it that are in the last row are at the bar's
  right. WM_NCHITTEST says HTMENU over all of it, between the frames.
  The rows are laid out when the window's size changes, at SetMenu and
  at DrawMenuBar (WM_NCCALCSIZE, WM_WINDOWPOSCHANGED 0x0037, WM_SIZE):
  after AppendMenu alone GetMenuItemRect already says the new row and
  the client area has not moved. Right and Left go through the items in
  their order across the rows, then the system menu; a popup opens at
  its item's left, under its item's row. AdjustWindowRectEx counts one
  row.
* A list view in list view has no vertical bar; its columns are as many
  rows as fit above where the horizontal bar goes, whether it is there
  or not (4 of 16 in 96), and WS_HSCROLL comes with the first column
  that does not fit whole: SB_HORZ counts columns, a page the columns
  that fit whole. Large and small icons have WS_VSCROLL once an item
  ends below the client area: SB_VERT counts pixels to one past the
  last item's bottom (2 under its label), a page the client's height, a
  line 21 (half the icon spacing of 43) in both, a notch of the wheel 3
  lines or as many as a page has less one. In every view the list view
  takes the thumb's place from the bar (GetScrollInfo's nTrackPos, which
  is nPos while nobody drags), not from the message, and moves by what
  the bar's position changes by: after a program's own SetScrollInfo the
  two are apart and stay so. While a thumb is dragged nTrackPos goes
  with the pointer and nPos stays what the window last set.
  LVM_ENSUREVISIBLE scrolls the least; LVM_SCROLL takes pixels (a part
  of a column or row for a whole one in list and report view).
  LVS_NOSCROLL: no bar.
* A tree view has WS_HSCROLL while a row of those expanded into view, in
  sight or not, ends right of its client area: SB_HORZ 0 to the widest
  row's end less one, a page the client's width, a line 5 pixels, a
  page the client's width less 5; it takes the thumb's place from the
  message; it keeps its own position whatever a program's SetScrollInfo
  said; scrolling down keeps the place across; TVM_ENSUREVISIBLE brings
  a label that starts left of the client area back into it.
  TVS_NOHSCROLL: no horizontal bar (the WS_HSCROLL it was made with
  goes) and no scrolling sideways.
* WS_EX_NOACTIVATE makes no difference to a click: DefWindowProc
  answers WM_MOUSEACTIVATE with MA_ACTIVATE and the window is activated
  (WM_NCACTIVATE 0 and WM_ACTIVATE 0 to the active one, WM_NCACTIVATE 1
  and WM_ACTIVATE 2 to it, the focus, then the button), owned or not, a
  tool window or not, topmost, with a caption, clicked on a child. The
  style keeps it from being activated when it is shown by SW_SHOWNA and
  the like, and SW_SHOW activates it all the same. A window's own
  answer decides: 1 activates, 2 activates and keeps the press from it,
  3 does not activate (the keys stay with the active window), 4 neither.
  A press on the active top-level window itself sends no
  WM_MOUSEACTIVATE; one on a child of it does.
