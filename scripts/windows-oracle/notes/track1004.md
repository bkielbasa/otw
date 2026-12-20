---
program: track1004.c
issues: [1004]
prints: "how the trackbar paints (#1004): the parent's messages during a paint with and without TBS_TRANSPARENTBKGND ..."
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/track1004-windows.txt
  - crates/otw-win32-comctl/src/win32/testdata/track1004v6-windows.txt
---

# track1004: `track1004.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `track1004.c` (and built with `/DTRACK_V6`) | how the trackbar paints (#1004): the parent's messages during a paint with and without TBS_TRANSPARENTBKGND and the pixels it gets, the thumb in five states for seven styles, WM_PRINTCLIENT and WM_PAINT with a memory DC, and the tooltip's NM_CUSTOMDRAW as the trackbar and its parent get it | `crates/otw-win32-comctl/src/win32/testdata/track1004-windows.txt` and `track1004v6-windows.txt` (replayed by `trackbar/paint_tests.rs` and `tip_tests.rs`) |

Run 50509676969 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022 10.0.20348, a workflow of its own on branch `ci-1004`: `cl /nologo
/W3 track1004.c user32.lib gdi32.lib comctl32.lib` and the same with
`/DTRACK_V6 /Fetrack1004v6.exe`): #1004. Server 2025's output of both
builds is kept (Server 2022's is the same but for COLOR_HIGHLIGHT and
the tooltip's uninitialised uItemState). What it settled:

* Every paint sends the parent WM_CTLCOLORSTATIC (wParam a DC, lParam
  the trackbar) before NM_CUSTOMDRAW's CDDS_PREPAINT, in both versions;
  the brush it answers is not used (the background stays COLOR_BTNFACE).
* Version 6's TBS_TRANSPARENTBKGND asks the parent for its background
  after that: WM_ERASEBKGND (lParam 0), then WM_PRINTCLIENT (PRF_CLIENT),
  the DC's viewport origin moved by the control's place in the parent
  (-10,-10 for a control at 10,10); version 5 ignores the style.
* WM_PRINTCLIENT and WM_PAINT with a memory DC's handle draw the same
  pixels as the screen's, the parent asked as for a paint (with a DC of
  the control's own, not the one given); WM_PAINT with a DC leaves the
  window invalid.
* The tooltip's NM_CUSTOMDRAW (CDDS_PREPAINT, uDrawFlags 420 when it
  measures, 20 when it draws) goes to the trackbar, which passes it on to
  its parent (wParam and idFrom the trackbar) and answers 0 whatever the
  parent answered.
* Version 6's thumb: TUS_HOT under the pointer, TUS_PRESSED held,
  TUS_DISABLED, drawn as normal with the focus; the pointed parts are 11
  x 19, their last five lines 11, 9, 7, 5, 3 wide with end pixels half
  the thumb's colour and half what is under them; TBS_BOTH's block a
  pixel narrower and shorter than the thumb's rectangle; each centred in
  the rectangle. The channel and ticks do not change with the state. The
  focus rectangle is DrawFocusRect's (the edge's pixels with x + y odd
  inverted) in both versions.
