---
program: tabs980.c
issues: [980, 981]
prints: "what tabs968.c left open: a tab control's tabs under TCM_SETPADDING (#980) sent after the tabs (alone, after ..."
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/tabs980-windows.txt
  - crates/otw-win32-comctl/src/win32/testdata/tabs980v6-windows.txt
---

# tabs980: `tabs980.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `tabs980.c` (and built with `/DTABS_V6`) | what tabs968.c left open: a tab control's tabs under TCM_SETPADDING (#980) sent after the tabs (alone, after TCM_SETMINTABWIDTH, then a tab inserted, a label changed, a resize, WM_SETFONT, an image list) and before them (twenty paddings, then WM_SETFONT of three fonts, with an image list, TCS_BUTTONS, TCS_FIXEDWIDTH and owner-drawn tabs), with TCM_HITTEST along them; and a tracking balloon tooltip's size (#981) by its lines, its font, a title with and without an icon and TTM_SETMARGIN, beside the text's DT_CALCRECT and the title's extent in bold, and in version 6 the TOOLTIP theme's parts' fonts and content margins | `crates/otw-win32-comctl/src/win32/testdata/tabs980-windows.txt` and `tabs980v6-windows.txt` (replayed by the tests of `tabs.rs` and `tooltips/layout_tests.rs` there) |

Run 50504304986 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022 10.0.20348, a workflow of its own on branch `ci-980`: `cl /nologo
/W3 tabs980.c user32.lib gdi32.lib comctl32.lib` and the same with
`/DTABS_V6 /Fetabs980v6.exe`): #980 and #981. Its Server 2025 output of
both builds is kept (Server 2022's differs in one wrapped balloon's text
width). What it settled:

* TCM_SETPADDING only keeps the padding. Inserting (or deleting) a tab
  lays the tabs out again with its horizontal padding, each its label
  and twice the padding (an image and one more padding), but leaves the
  least width and the height; a new label (TCM_SETITEM), font (not the
  one it has: WM_SETFONT of SYSTEM_FONT to a control in it changes
  nothing) or image list works both out again too: six average widths
  and twice the padding, and the font's height and twice the vertical
  padding less 1 (no less than 2: 16 in DEFAULT_GUI_FONT for 0, 1 or
  2, 36 for 12), an image's and twice it less 3. TCM_SETMINTABWIDTH
  does so as well, at once in version 6, in version 5 when the tabs are
  next asked for (so tabs968's TCM_SETMINTABWIDTH -1 then
  TCM_SETPADDING 0, 0 left tabs without padding, 42 wide, 19 high). The
  label (and image) starts the padding in, no less than 2. Version 5 and
  6 agree but for TCM_SETMINTABWIDTH. Owner-drawn tabs are sized the
  same; TCM_HITTEST says TCHT_ONITEM all over them.

Run 50505513634 (the same images and branch, the probe with more titles
and, in the version 6 build, the TOOLTIP theme's fonts and margins) for
#981; its output replaced the first run's (the tabs' lines are the
same). What it settled:

* A balloon's text, title row and the margins above and below make a
  room `c` high; the window is `c` and 26 + ceil(c / 3) high, no more
  than `c` and 40 (a line of 15: 46, two 66, three 85, then 15 a line;
  in Tahoma 8, 10 high: 40, 53, 66, 80). It is 26 wider than the text
  or the title, the title's icon and the left and right margins.
  Version 5's title row is the font's height (16 with an icon of any
  size, when more) and 6, its title in the bold of the tip's font, the
  icon and 8 before title and text.
* Version 6's balloon is 25 + floor((c + 1) / 3) higher than its room,
  no more than 39, and 25 wider; its title is in the theme's
  TTP_BALLOONTITLE font, Segoe UI -16 (21 high, "Title" 29 wide), on a
  row 22 high whatever the tip's font, the icon 16 and 5 (TTI_*_LARGE:
  32 and 5) before title and text; TTM_SETMARGIN changes neither its size
  nor TTM_ADJUSTRECT. It broke one text at TTM_SETMAXTIPWIDTH 100 into
  lines 96 wide at most where DrawText's are 99.
