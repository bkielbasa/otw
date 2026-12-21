---
program: hfont1181.c
issues: [1181]
prints: "TEXTMETRIC at lfHeight 0 next to -8..-24 and 8..32 for OTW's fonts, Windows' TrueType, raster and vector fonts and names no font has; 0 with a width, 0 in a doubling mapping mode; the stock fonts and the system metrics' fonts"
kept_as:
  - crates/otw-win32-core/src/win32/ttfont/testdata/hfont1181-windows.txt
---

# hfont1181: `hfont1181.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `hfont1181.c` | GetTextMetrics of 48 faces (13 of OTW's fonts, 17 of Windows' TrueType ones, MS Shell Dlg and MS Shell Dlg 2, ten raster names, the three vector fonts, no name and a name no font has) at lfHeight 0, at every em from 8 to 24 and every cell from 8 to 32, at 0 with lfWidth 4, 10 and 16 and at 0 in MM_ANISOTROPIC with two device units a logical one; then each stock font's and each system metric font's LOGFONT, face and TEXTMETRIC, and a new DC's own (#1181) | `crates/otw-win32-core/src/win32/ttfont/testdata/hfont1181-windows.txt` (replayed by `ttfont/height_tests.rs`) |

Run 50836403315 (2026-12-21, Windows Server 2022 and 2025, a workflow
with this step alone on branch `ci-1181`, 96 dpi); the two outputs are
the same line for line, Server 2025's is kept.

- A TrueType font with lfHeight 0 is the one lfHeight -16 selects: an
  em of 16 pixels (12 points at 96 dpi), TEXTMETRIC the same in all
  eight values for each of the 35 TrueType faces and the three vector
  fonts. Not a cell of 16: DejaVu Sans is 19 high, Liberation Sans 17,
  Carlito 19, Selawik and Segoe UI 21, Gelasio 26, Arial 18.
- No name and a name no font has are Arial, at that same em of 16.
- A raster font with lfHeight 0 is the size its cell of 16 selects: MS
  Sans Serif, MS Serif, Courier, Terminal, Small Fonts and the System
  font 16 high, Fixedsys 15. For MS Sans Serif, MS Serif and Small Fonts
  that is not the em of 16 (20, 19 and 20 high).
- A width with no height stretches the 16 pixel em: the cell stays, the
  average width is the one asked for.
- The 16 pixels are device units: in a mapping mode of two device units
  a logical one TEXTMETRIC is half (DejaVu Sans 10 high, Segoe UI 11).
- No stock font and no font of the system metrics has lfHeight 0: the
  stock fonts are Terminal 12, Courier 12 (a cell of 13), MS Sans Serif
  12 (13), System 16 bold (twice), Fixedsys 15 and MS Shell Dlg -11 (13
  high); caption, small caption, menu, status, message and icon title
  are all Segoe UI -12 (15 high). A new DC's font is the System font.

From `segoe1083.c`'s kept output (run 50798487350), read again for
#1181: outside Segoe UI's table of cells (below the 7 pixel em's 10,
above the 255 pixel em's 339) the cell is the design one at the height's
scale, but the em (TEXTMETRIC's internal leading, the average and
greatest widths) is the one whose own cell, rounded, is not higher than
the height: a cell of 6 is the 4 pixel em (4.51 scaled; 5 pixels per em
are 6.65 of cell) and 340 the 255 pixel one (256 are 340.5), where 344
is the 259 pixel em (258.63 scaled; 259 are 344.49). All 68 such heights
measured (3 to 9, 340 to 400) follow it. The fonts without a VDMX table
(`fontadv.c`) do not: Liberation Sans' cell of 14 is its 13 pixel em
(12.53 scaled), whose own cell is 14.52. One more font with the table
agrees in this run: Verdana's cell of 8, lower than its 8 pixel em's 10,
has an internal leading of 2 (the 6 pixel em; greatest width 12, where
the cell of 9 has 15), which the rule gives for a cell of about 1.21
em (Verdana's is 29 at 24 pixels per em): 6.6 scaled, and 7 pixels per
em are 8.5 of cell. No other font with the table has a measured cell
outside it where the two rules differ.
