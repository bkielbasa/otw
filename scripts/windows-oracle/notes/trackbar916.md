---
program: trackbar916.c
issues: [916]
prints: "the trackbar, msctls_trackbar32 (#916): every TBM_ message's answer and the state after it, the thumb's and ..."
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/trackbar916-windows.txt
  - crates/otw-win32-comctl/src/win32/testdata/trackbar916v6-windows.txt
---

# trackbar916: `trackbar916.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `trackbar916.c` | the trackbar, msctls_trackbar32 (#916): every TBM_ message's answer and the state after it, the thumb's and channel's rectangles for 19 styles and every height from 0 to 40, the keys in ten styles and extended styles, the wheel, presses at every pixel along and across, a held press, the thumb dragged pixel by pixel, buddies, the tooltip, NM_CUSTOMDRAW and pictures of the control; built twice, plain (comctl32 5) and with `/DTRACK_V6` (the version 6 manifest) | `crates/otw-win32-comctl/src/win32/testdata/trackbar916-windows.txt` (version 5) and `trackbar916v6-windows.txt` (version 6) |

Runs 50481584825, 50482317302 and 50483337421 (2026-12-19, Windows
Server 2025 10.0.26100.34034 and Server 2022 10.0.20348.6019, `cl /nologo
/W3 trackbar916.c user32.lib gdi32.lib comctl32.lib` and the same with
`/DTRACK_V6 /Fetrackbar916v6.exe`, x64, from a workflow of its own on
branch `ci-916`): #916, the trackbar. The last run's Server 2025 output
of the plain build is kept, and of the TRACK_V6 build as
`trackbar916v6-windows.txt` (#972, from the same run's artifact; the
earlier two found the probe's own mistakes and printed more sizes); Server 2022's differs in the times of
a held press and in which of the tooltip's notifications arrive.
`crates/otw-win32-comctl/src/win32/trackbar.rs` says what it settled and
the tests in `trackbar/` replay the file. Beyond that:

* The thumb's rectangle is the one of the last layout: TBM_SETPOS and
  the TBM_SETRANGE family with wParam FALSE leave it, and so does
  TBM_SETSEL. The control lays out on a redrawing message,
  TBM_SETTHUMBLENGTH, WM_SIZE and a change of style.
* TBM_GETTIC with index -1 reads before the array (a different number
  each run).
* A press on the channel pages again by a 500 ms timer and at each
  WM_MOUSEMOVE, and looks at where the pointer really is
  (GetCursorPos), not at the message: sent presses with the pointer
  elsewhere page once.
* With TBS_TOOLTIPS the tooltip's tool has uFlags 0x63 and the parent
  of the trackbar gets the tooltip's TTN_ notifications (-530, -521,
  -522) as the tip is shown and hidden.
* Version 6 (themed) lays out differently: the thumb is 19 long (22
  with TBS_BOTH), proportionally smaller in a low control,
  and the channel's rectangle follows it; a press on the thumb says no
  TB_THUMBTRACK until it moves; TBS_NOTIFYBEFOREMOVE sends
  TRBN_THUMBPOSCHANGING before each move by a key, a page or the thumb,
  and a nonzero answer keeps the position (the WM_HSCROLL of a key
  still follows). Everything else measured is the same as version 5.
