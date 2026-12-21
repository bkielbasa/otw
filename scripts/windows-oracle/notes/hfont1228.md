---
program: hfont1228.c
issues: [1228]
prints: "TEXTMETRIC and the extent of a string at lfHeight 0, -16 and 16 and at 0 with lfWidth 10 in 27 mapping modes and world transforms, for OTW's fonts, some of Windows' TrueType ones, the raster and a vector font"
kept_as:
  - crates/otw-win32-core/src/win32/ttfont/testdata/hfont1228-windows.txt
---

# hfont1228: `hfont1228.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `hfont1228.c` | GetTextMetrics and GetTextExtentPoint32 of "Hello, World" for 26 faces (13 of OTW's fonts, Segoe UI, Arial, Tahoma, Verdana, Courier New, seven raster fonts, Modern) at lfHeight 0, -16, 16 and at 0 with lfWidth 10, in MM_TEXT, MM_ANISOTROPIC with x and y scaled alike and apart (2, 3, 1.5, 1/2, 2/3, a y flipped), the five metric modes, and GM_ADVANCED world transforms (scaled, stretched, turned by 30 and 90 degrees, sheared, and one on top of a doubling mapping) (#1228) | `crates/otw-win32-core/src/win32/ttfont/testdata/hfont1228-windows.txt` (replayed by `ttfont/height_tests.rs`) |

Run 50866546863 (2026-12-21, Windows Server 2022 and 2025, a workflow
with this step alone on branch `ci-1228`, 96 dpi); the two outputs are
the same line for line, Server 2025's is kept.

- lfHeight 0 is 16 device pixels turned into logical units and rounded
  to a whole height, and the font is then the one that height selects:
  a TrueType or vector font's em, a raster font's cell. Two device
  units a logical one are an em of 8, three of 5 (16/3 rounded: so
  DejaVu Sans' greatest width there is 14, the 15 pixel em's 42 over
  3, not 45 over 3), two thirds of 11, MM_LOMETRIC (0.378 pixels a
  unit) of 42, MM_HIMETRIC of 423, MM_TWIPS of 240. Read off as
  TEXTMETRIC's height less its internal leading (TrueType, vector) or
  its height (raster; Fixedsys' cell of 16 is its 15 pixel face).
- The scale is that of a logical unit up the page on the device: x
  alone does not change the em (x2y1: DejaVu Sans 19 high, as in
  MM_TEXT), y alone does (x1y2: 10); a world transform counts with
  the mapping (w2 with x2: an em of 4); a turn does not (30 and 90
  degrees: an em of 16; turned by 90 and scaled 2 and 3, of 5); a
  shear by half is the y unit's length, 1.118 (an em of 14).
- A width given with no height: for a TrueType or vector font the same
  em, the average width the logical one asked for. A raster font's
  width picks its size too (Terminal with a width of 10 is 6 high in a
  doubling mode; MS Sans Serif turned by 90 degrees, scaled by 2 and 3,
  is its unscaled cell of 16).
- External leading and the average width are the design's at the
  logical em (the average at times a unit more: DejaVu Sans in
  MM_HIMETRIC 215, 214.4 at the em of 423); height, ascent and the
  internal leading are the device font's scaled back.
- Turned or sheared, a raster font is a TrueType one (its pitch and
  family say so) and its TEXTMETRIC is the turned cell's; so is a
  TrueType font's (DejaVu Sans turned by 30 degrees: 28 high, internal
  leading 12). OTW does not do either (it gives the upright cell).
- Explicit heights in a scaled mode are made on the device and their
  metrics scaled back (lfHeight -16 in a doubling mode: DejaVu Sans'
  extent 98 where MM_TEXT has 94, the 32 pixel em's advances halved);
  OTW makes every font in logical units, so its metrics there are those
  of the logical em, a unit off at small ems. Not #1228's.
