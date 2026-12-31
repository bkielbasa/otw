---
program: user940.c
issues: [940, 939, 938, 941, 953, 954]
prints: "who is told the mouse capture moved (#940): SetCapture of another window, of the same one and of none ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/user940-windows.txt
  - crates/otw-win32-controls/src/win32/testdata/user940-v6-windows.txt
---

# user940: `user940.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `user940.c` (built twice: plain, and with `/DV6` for comctl32 6's manifest as `user940v6.exe`, run as `user940v6.exe combo`) | who is told the mouse capture moved (#940): SetCapture of another window, of the same one and of none, ReleaseCapture, a hidden or disabled window's capture, a popup menu, the keyboard and mouse move/size loops and scroll bars held (SendInput); a list box's caret in single- and multiple-selection lists and a combo's list (#939); how high a combo box's list drops for the height it was made with, CB_GETMINVISIBLE and CB_SETMINVISIBLE (#938), the list window's parent and owner, an owner-drawn combo's WM_MEASUREITEM, the wheel sent and typed to a closed and a dropped combo (#941); the styles CreateWindowEx and SetWindowLong add (#953); WM_GETMINMAXINFO in a sizing drag, the keyboard Size and maximizing with seven answers (#954) | `crates/otw-win32-core/src/win32/testdata/user940-windows.txt` and `user940-v6-windows.txt` (Server 2025) |

Run 50496517569 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022 10.0.20348, `user940.c` built both ways, from a workflow of its own
on branch `ci-940` with both runners in a matrix): #938, #939, #940,
#941, #953 and #954. Server 2025's output is kept; Server 2022's differs
in the work area's height (728) and in the uninitialised item number an
owner-drawn fixed combo's second WM_MEASUREITEM carries. What it settled:

* SetCapture tells the window that had the mouse WM_CAPTURECHANGED with
  the new holder in lParam, after the capture moved; a window that takes
  it again is told too (lParam itself); SetCapture(0) is ReleaseCapture.
  A hidden window keeps it; a disabled one gets WM_CANCELMODE, whose
  DefWindowProc lets it go.
* A popup menu's owner has the capture from after WM_ENTERMENULOOP to
  before WM_EXITMENULOOP (the old holder told, lParam the owner; the
  owner told at the end, lParam 0). The move/size loop leaves GetCapture
  at none but tells the window WM_CAPTURECHANGED (lParam 0) at its end
  (and a caption drag once before it starts); SC_MOVE from the keyboard
  did nothing while a child of the window had the capture (why was not
  measured). A window's own
  scroll bar has the window hold the capture while it is pressed, a
  scroll bar control holds it itself; both let it go before SB_ENDSCROLL.
* A single-selection list box's LB_SETCARETINDEX moves the caret only
  while nothing is selected (0), else answers LB_ERR; LB_SETCURSEL -1
  leaves the caret where the selection was. A list of several selected
  moves the caret (and LB_GETCURSEL with it), LB_SETCURSEL answers
  LB_ERR there.
* Without comctl32 6 a combo made no higher than its field drops a list
  of no row, CB_GETMINVISIBLE and CB_SETMINVISIBLE answer 0; with it
  CB_GETMINVISIBLE is 30 and a list with items drops as many rows as it
  has, up to that (CB_SETMINVISIBLE changes it), whatever height the
  combo was made with; an empty one, and CBS_NOINTEGRALHEIGHT, as
  without it.
* The wheel turned over a closed combo is its Down or Up key (one item a
  notch); a dropped combo hands it to its list, which does nothing with
  it. An owner-drawn combo asks WM_MEASUREITEM for its field (item -1)
  as it is made, then once for its rows (fixed) or for each item added
  (variable). The dropped list is a WS_CHILD of the desktop, no owner.
* CreateWindowEx gives a window that is neither WS_POPUP nor WS_CHILD
  WS_CAPTION and WS_CLIPSIBLINGS, a WS_POPUP one WS_CLIPSIBLINGS, before
  WM_NCCREATE (whose CREATESTRUCT still says what was asked);
  WS_EX_WINDOWEDGE is there exactly when the style has WS_DLGFRAME or
  WS_THICKFRAME or the ex style WS_EX_DLGMODALFRAME, already in
  HCBT_CREATEWND's CREATESTRUCT (a top-level window without either gets
  it with its caption). SetWindowLong(GWL_STYLE) keeps WS_CLIPSIBLINGS
  on a top-level window; SetWindowLong(GWL_EXSTYLE) puts
  WS_EX_WINDOWEDGE by the same rule.
* The sizing drag and the keyboard Size send WM_GETMINMAXINFO once,
  after WM_SYSCOMMAND and before WM_ENTERSIZEMOVE, and hold the edge
  being dragged so the window stays between ptMinTrackSize and
  ptMaxTrackSize (the far edge stays). Maximizing sends WM_GETMINMAXINFO
  (every window, a WS_POPUP one too) and places the window at
  ptMaxPosition, ptMaxSize, held at WM_WINDOWPOSCHANGING like any
  placement; a top-level window that is not WS_POPUP and whose held
  rectangle starts at or above the screen's corner and is at least as
  large as the screen ends up over the work area with its frame outside
  it instead.
