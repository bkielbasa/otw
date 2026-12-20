---
program: tabs968.c
issues: [968, 969, 971]
prints: "a tab control's default tab sizes (#968): tabs labelled from 8 to 128 pixels wide in the default font, under ..."
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/tabs968-windows.txt
  - crates/otw-win32-comctl/src/win32/testdata/tabs968v6-windows.txt
---

# tabs968: `tabs968.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `tabs968.c` (and built with `/DTABS_V6`) | a tab control's default tab sizes (#968): tabs labelled from 8 to 128 pixels wide in the default font, under TCM_SETMINTABWIDTH and TCM_SETPADDING (after and before the tabs), WM_SETFONT of six fonts, image lists of four sizes, TCS_BUTTONS, TCS_FLATBUTTONS, TCS_BOTTOM, TCS_FIXEDWIDTH and TCS_FORCELABELLEFT, with TCM_HITTEST along them (an image's TCHT_ONITEMICON, #969); TCM_SETMINTABWIDTH's answers; and a tracking balloon tooltip's size by its text, title and margin, TTM_ADJUSTRECT, put past the screen's bottom (#971) | `crates/otw-win32-comctl/src/win32/testdata/tabs968-windows.txt` and `tabs968v6-windows.txt` (replayed by the tests of `tabs.rs` and `tooltips/layout_tests.rs` there) |

Runs 50496198507 and 50496630221 (2026-12-19, Windows Server 2025
10.0.26100.34034 and Server 2022 10.0.20348.6019, a workflow of its own
on branch `ci-968`: `cl /nologo /W3 tabs968.c user32.lib gdi32.lib
comctl32.lib` and the same with `/DTABS_V6 /Fetabs968v6.exe`): #968,
#969 and #971. The second run added the fonts' average widths, padding
set before the tabs and the balloons; its Server 2025 output of both
builds is kept (Server 2022's differs in one balloon's text width). What
it settled:

* A tab is its label's width and twice the horizontal padding (6), an
  image's width and one more padding, but never narrower than a minimum
  that follows the font: six of its average character widths and the
  padding twice (54 in the default font, 7 wide; 42 in
  DEFAULT_GUI_FONT and Tahoma 8, 5 wide; 36, 78 and 120 for 4, 11 and
  18). TCM_SETMINTABWIDTH answers that minimum at first (54 before any
  WM_SETFONT) and the last one set after; -1 brings the font's back,
  version 5 then answering the one set before, version 6 the font's.
* A tab is the font's height and 5 high, an image's and 3 when that is
  more (21 in the default font, 16 high; 35 with images 32 high). A
  TCS_FIXEDWIDTH tab with no TCM_SETITEMSIZE width is 96 wide in every
  font measured. TCS_BUTTONS buttons start at the top, are 3 higher and
  3 apart (TCS_FLATBUTTONS: 10).
* TCM_HITTEST says TCHT_ONITEMICON (2) on a tab's image, from one past
  its start for its width less one, as on the label.
* TCM_SETPADDING does not act as its arguments say (every value gave
  the same tabs; set after the tabs version 5 dropped the padding from
  the widths and version 6 changed nothing): left as it was (#980).
* A tracking balloon (version 5) is 26 wider than its line and 18
  higher and its stem; TTM_ADJUSTRECT puts 12, 9, 11 and 8 round a text
  rectangle; put with TTF_ABSOLUTE past the screen's bottom it stays
  there. Version 6's balloon is one smaller each way; two and three
  lines, a title and TTM_SETMARGIN make it higher than that rule says
  (#981).
