---
program: frame883.c
issues: [883, 881, 882]
prints: "the frame's system metrics, AdjustWindowRectEx and the real client area of each kind of frame, the caption ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/frame883-windows.txt
---

# frame883: `frame883.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `frame883.c` | the frame's system metrics, AdjustWindowRectEx and the real client area of each kind of frame, the caption buttons' places and WM_NCHITTEST along the caption, a menu bar's item rectangles (#883); a list view's and a tree view's own scroll bars: the style bits, the client area, GetScrollInfo and GetScrollBarInfo as rows, columns and the size change (#881); the messages of a destroyed window's children, of a child shown or moved in a hidden window, and of an activation by SetActiveWindow, SetForegroundWindow, SetFocus, BringWindowToTop, SetWindowPos and a click (SendInput; #882) | `crates/otw-win32-core/src/win32/testdata/frame883-windows.txt` |

Runs 50393033639 and 50393678413 (2026-12-18, Windows Server 2025
10.0.26100.34034 and Server 2022 10.0.20348.6019, `cl /nologo /W3
frame883.c user32.lib gdi32.lib comctl32.lib`, run as `frame883.exe >
frame883.txt`, x64, no manifest (comctl32 version 5), from a workflow of
its own on branch `ci-883`): #883, #881 and #882. The first run never
ended: its click on a caption sent the press and waited to send the
release, and DefWindowProc's WM_NCLBUTTONDOWN waits in a loop of its own
for that release; the program now sends the two in one SendInput and has
a watchdog thread. The second's Server 2025 output is kept; Server 2022's
differs in the height of the taskbar (40 against 48: SM_CYFULLSCREEN,
SM_CYMAXIMIZED) and by a pixel in three text widths. What it settled:
SM_CYCAPTION 23, SM_CYMENU 20, SM_CXSIZE 36 x SM_CYSIZE 22, the small
caption the same height with buttons 22 x 22, SM_CXMENUSIZE 19,
SM_CXMENUCHECK 15, SM_CXSIZEFRAME 4 and SM_CXPADDEDBORDER 4; every
captioned window, sizable or not, a tool window too, has a frame of 8 and
its client area at 8,31 (51 with a menu bar), a WS_THICKFRAME popup 7, a
dialog frame 3; a menu bar's items are 19 high and their text and 14
wide, and a bar too narrow wraps into rows of 19. A report list view sets
WS_VSCROLL when its rows no longer fit (5 rows of 16 under a header of 19
in 96) and WS_HSCROLL when its columns are wider than its client area,
clears them when they do, clears the ones it was made with, and has none
with LVS_NOSCROLL; SB_VERT counts rows, SB_HORZ pixels (a line 6); a
program's own SetScrollInfo moves the bar and not the list; WM_VSCROLL
SB_THUMBTRACK takes the position from the bar, not from the message (a
tree view takes the message's). LVS_LIST scrolls sideways by columns,
LVS_ICON and LVS_SMALLICON down by pixels. A tree view the same with rows
of 18 and a horizontal bar in pixels (a line 5). DestroyWindow sends
WM_DESTROY to the window and then to every window inside it, parents
first and the child made last first, then WM_NCDESTROY children first,
with nothing else for the windows inside and no WM_PARENTNOTIFY; an owned
popup goes whole before its owner's WM_DESTROY; a child in a hidden
window gets WM_SHOWWINDOW alone; a window nobody sees is moved with
SWP_NOREDRAW added (001c). Every activation sends the window
WM_WINDOWPOSCHANGING 0003 after the other window's WM_NCACTIVATE and
WM_ACTIVATE 0, and WM_WINDOWPOSCHANGED 1803 when it came above another
window; a click sends WM_PARENTNOTIFY to the parent, then
WM_MOUSEACTIVATE (in the active window too), and WM_ACTIVATE 2.
