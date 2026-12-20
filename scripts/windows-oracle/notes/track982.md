---
program: track982.c
issues: [982]
prints: "the trackbar past trackbar916.c (#982): TBS_TOOLTIPS' tool (its flags and text) and every message and ..."
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/track982-windows.txt
  - crates/otw-win32-comctl/src/win32/testdata/track982v6-windows.txt
---

# track982: `track982.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `track982.c` (and built with `/DTRACK_V6`) | the trackbar past trackbar916.c (#982): TBS_TOOLTIPS' tool (its flags and text) and every message and notification between the tooltip, the trackbar and its parent while the thumb is dragged (both subclassed), the parent writing its own TTN_GETDISPINFOW text; which NM_CUSTOMDRAW items a whole repaint announces after each of 40 changes (and whether the change invalidated the control); the wheel with TBS_NOTIFYBEFOREMOVE | `crates/otw-win32-comctl/src/win32/testdata/track982-windows.txt` and `track982v6-windows.txt` (replayed by `trackbar/paint_tests.rs`, `tip_tests.rs` and `messages_tests.rs`) |

Run 50504414120 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022, a workflow of its own on branch `ci-982`: `cl /nologo /W3
track982.c user32.lib gdi32.lib comctl32.lib` and the same with
`/DTRACK_V6 /Fetrack982v6.exe`): #982. The Server 2025 output of both
builds is kept (Server 2022's differs only in TTN_GETDISPINFOW's lParam
and a press's timing). What it settled:

* TBS_TOOLTIPS' tool has flags 63 (TTF_IDISHWND | TTF_CENTERTIP |
  TTF_TRACK | 0x40) and LPSTR_TEXTCALLBACK. The tooltip's notifications
  go to the trackbar: it writes the position in TTN_GETDISPINFOW's
  szText and passes it on to its parent (the same block, wParam its
  own handle), whose own text then shows; TTN_SHOW and TTN_POP are
  passed on too. It sends TTM_TRACKACTIVATE at the press (then, in
  version 5, TB_THUMBTRACK), and TTM_TRACKPOSITION at the middle of the
  thumb's edge a pixel outside the control; the tip's window ends up
  centred there, its edge at the control's.
* NM_CUSTOMDRAW: a paint announces only the items drawn anew since the
  last one, none when nothing changed; TBM_SETPOS, TBM_SETRANGE,
  TBM_SETSEL and TBM_CLEARTICS with a redraw, TBM_SETTICFREQ, the keys
  and the thumb dragged draw at once (the control is valid afterwards);
  the same without a redraw leave all three items for the next paint;
  TBM_SETTIC, WM_ENABLE (channel and thumb in version 5, all in 6), the
  focus, a new size or style, WM_SYSCOLORCHANGE and WM_SETTINGCHANGE
  invalidate it (version 6 also WM_THEMECHANGED and the thumb pressed,
  which it says CDIS_SELECTED). CDDS_POSTPAINT has the thumb's item when
  the thumb was drawn anew, else item 0.
* The wheel never sends TRBN_THUMBPOSCHANGING, in either version, and a
  parent that would refuse changes nothing.
* (From trackbar916's pictures, read again: a WS_EX_LAYOUTRTL trackbar's
  pixels read through its mirrored DC are the plain picture's; there is
  no tick a pixel off.)
