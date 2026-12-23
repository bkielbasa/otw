---
program: hfont1255.c
issues: [1255, 1269, 1476, 1473, 1486]
prints: "for the seven raster fonts, the TEXTMETRIC each height and width selects in MM_TEXT (and, run as `hfont1255.exe str1269`, stretched fonts' styles and ink, #1269; as `hfont1255.exe ita1476`, bold and italic raster fonts' TEXTMETRIC, extents, ABC widths, backgrounds and glyph ink, #1476; as `hfont1255.exe fon1473`, the fonts each raster face enumerates with their digitized aspect and the aspect of the fonts heights select, #1473; as `hfont1255.exe ovh1486`, where DrawText, the tabbed functions, ExtTextOut with lpDx and the classic controls count a raster font's tmOverhang, #1486), then in fourteen mapping modes and world transforms TEXTMETRIC, the extent, GetCharWidth32, GetTextFace and the device ink of a drawn string"
kept_as:
  - crates/otw-win32-core/src/win32/gdi/testdata/hfont1255-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/str1269-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/ita1476-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/fon1473-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/ovh1486-windows.txt
---

# hfont1255: `hfont1255.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `hfont1255.c` | For MS Sans Serif, MS Serif, Courier, System, Fixedsys, Terminal and Small Fonts: GetTextMetrics in MM_TEXT at lfHeight -60..100 and at lfWidth 1..40 (heights 0 and 32); then in MM_TEXT, isotropic modes of 2, 3, 1/2 and 2/3, anisotropic x only, y only and a y flipped, MM_LOMETRIC, MM_TWIPS, world transforms scaling by 2 and by 3 along x, turned by 30 and 90 degrees, at 18 heights and two widths: TEXTMETRIC, the extent of "Hello, World", GetCharWidth32 of 'W' and 'i', GetTextFace and the device bounding box of the ink of "Hello" drawn by TextOut into a 32-bit DIB (#1255) | `crates/otw-win32-core/src/win32/gdi/testdata/hfont1255-windows.txt` (replayed by `gdi/raster_tests.rs`) |

Run 50876637159 (2026-12-21, Windows Server 2025 and 2022, a workflow
with this step alone on branch `ci-1255`, 96 dpi); the two outputs are
the same line for line, Server 2025's is kept.

- A raster font is realized on the device: the height in device pixels
  (by the length of a logical unit up the page, rounded; no height is
  MM_TEXT's no height, the cell of 16) and the width in device pixels
  (along the page) select the font MM_TEXT selects for them. All 1477
  lines of the scaling modes that do not turn are that font with
  TEXTMETRIC scaled back to logical units, halves up, the descent the
  height less the ascent; the extent and GetCharWidth are its device
  ones scaled back as a whole (two metric-mode extents a unit lower,
  their unit not quite 96/254 of a pixel); the ink is MM_TEXT's at the
  device height, so it is drawn at the device size.
- MM_TEXT itself stretches a raster font by whole multiples, up and
  along, to come nearer a height or a width: MS Sans Serif's cell of 16
  is 32 at lfHeight 32 (twice, its average width 14), 13 is 26 and 39,
  20 is 40; a width of 11 or more doubles it along the page (average 14),
  18 triples it. OTW stretches them since #1269 (below).
- Turned by 30 degrees every raster font is Arial (GetTextFace says so,
  TMPF_TRUETYPE set); turned by 90 degrees it stays the raster font,
  its ink turned.

## The mapper's stretch (#1269)

Every `pick` line is one of the face's strikes stretched a whole number
of times up the page (1 to 8) and along it (1 to 5). The strikes (the
lines no stretch of a smaller one gives): MS Sans Serif 13 16 20 24 25 29
(two, internal leading 5 and 6) 36 37 46; MS Serif 10 11 13 16 19 20 21 23
27 (two) 33 35 43; Courier 13 16 20 25; System 16; Fixedsys 15; Small
Fonts 3 5 6 8 10 (two, 4 and 5 wide; the second only a width gives) 11
12 13. Terminal's lines are other strikes (#1455).

Round `wid1269` (`hfont1255.exe wid1269`: `font` and `pick` lines for MS
Sans Serif, MS Serif, Courier, System and Small Fonts at lfHeight -11,
-13, 8, 10, 12, 13, 14, 16, 20, 24, 26, 32 and 40 with lfWidth 1 to 30),
run 51176785123 (2026-12-22, Server 2025 and 2022 the same, branch
`ci-1269`), kept as `wid1269-windows.txt`.

Fitted to both (`gdi/strikes.rs`, replayed by `gdi/raster_tests.rs`):
each strike is tried 1 to 8 times up, along as many times (5 at most) or,
with a width, the multiple of its average nearest the width; the cost, in
tenths of a pixel, is 10 a pixel short of the height, 30 and 20 a pixel
over it, 6 + 2 x the stretch up for a stretch; with no width 25 for a
stretch along unlike the one up; with a width 5 a pixel of average short
of it, 6 and 4 a pixel over it, 44 and 10 a step for a stretch along
unlike the one up. The cheapest wins, the first of equals (smallest
strike, fewest times up). A negative height is held to the em at the
candidate's proportion (em x cell / (cell - internal leading)): the
System font's cell of 16 twice at -23, once at -22. With no width all but
30 of 966 lines (Courier from 58 up and at -58, fixed pitch; MS Serif at
-59 and 91, MS Sans Serif at 91, the System font at 92, 18 of Small
Fonts); with a width 2135 of 2430 (#1473; cell, internal leading and
average width compared). Under PROOF_QUALITY Windows
does not stretch (the stock ANSI_VAR_FONT, MS Sans Serif 12 by 9, is the
cell of 13 and 5 wide, raster1290.c round stock1425, where at
DEFAULT_QUALITY 12 by 9 is the cell of 16).

Round `str1269` (`hfont1255.exe str1269`; `str FACE h H w W style STYLE tm
... cw l W ext CX ink L T R B line L T R B rep NX NY MISS`), run
51175070181 (2026-12-22, Server 2025 and 2022 the same, a workflow with
this step alone on branch `ci-1269`), kept as `str1269-windows.txt` and
replayed by `gdi/stretch_tests.rs`: MS Sans Serif at 13, 16, 26, 32, 39,
64, no height with width 14 and 32 with width 21, Courier at 26 and the
System font at 32, plain, bold, italic, underlined and struck out.

- A stretch is the strike's pixels replicated, NX by NY each (0 pixels
  differ, plain, underlined and struck out); the underline and
  strikeout are the strike's rows stretched (2 deep at twice).
- Bold is emboldened after the stretch: a column more each character
  ('l' 4 at the cell of 13 twice is 5 bold, "Hello" 48 is 53), though
  tmAveCharWidth and tmMaxCharWidth are the bold strike's stretched (12
  and 24 of 6 and 12); tmOverhang 1.
- Italic is sheared after the stretch: tmOverhang is (tmHeight - 1) / 2
  (12 at 26, 15 at 32, 19 at 39).

## Bold and italic (#1476)

Round `ita1476` (`hfont1255.exe ita1476`; `ita FACE h H w W style STYLE
tm ... ext ... ext16 ... cw ... abc ... calc ... bg ... rbg ... right ...
cp ... ink ... line ...` and `dump` blocks of the ink, see the round's
comment), run 51189694175 (2026-12-22, Server 2025 and 2022 the same, a
workflow with this step alone on branch `ci-1476`), kept without the
dumps of "Hello" as `ita1476-windows.txt` and replayed by
`gdi/italic_tests.rs`: MS Sans Serif at 13, 16, 26, 32, no height with
width 14 and 32 with width 21, the System font at 16 and 32, Courier at
13 and 26, MS Serif at 13, 16, 26 and 32; regular, bold, italic, bold
italic, italic underlined and italic struck out.

- tmOverhang is 1 bold, (tmHeight - 1) / 2 italic, their sum bold
  italic; the System font, bold of its own, 0 bold and (tmHeight - 1) /
  2 italic. tmItalic is 255. Italic changes no width but the System
  font's: tmAveCharWidth and tmMaxCharWidth a column more, stretched
  (8 and 15 of 7 and 14, twice 16 and 30).
- GetTextExtentPoint32 and GetCharWidth32 count no overhang;
  GetTextExtentPoint (not ...32) and DrawText's DT_CALCRECT count it
  once (MS Sans Serif 13's "Hello", 24, is 30 italic; bold, 29, is 30).
  GetCharABCWidths does not fail on a raster font: A 0, B the width and
  C 0, italic B the width and (tmHeight - 1) / 2, C minus that (bold's
  column is in the width, not the overhang).
- The OPAQUE background is the extent and tmOverhang wide; TA_RIGHT puts
  the extent's end at the anchor, the background reaching the overhang
  past it; TA_UPDATECP moves the pen by the extent.
- The shear: row y of the cell (after any stretch) is drawn
  (tmHeight - 1) / 2 - y / 2 right, so the top row by the shear's
  overhang and every two rows one less (13: rows 2 and 3 by 5, row 10 by
  1). A stretch emboldened is sheared one more (26 bold italic: 11 on
  row 4, 10 italic); a strike emboldened not. Bold italic is the bold
  glyph sheared, but the column emboldening added (the bold glyph's
  last) is not drawn where the shear puts it on a multiple of 8 ('f' of
  13 on row 2, 'l' twice up on rows 18 and 19). All 84 italic and bold
  italic 'l', 'H' and 'f' are so, pixel for pixel.
- The underline is straight and as wide as the extent; the strikeout is
  as wide, moved right by half the strike's rows (before a stretch) from
  it to the ascent: MS Sans Serif 13's on row 8 one, 16's on row 9 two,
  Courier 13's on row 7 two, the same stretched.

## Round `fon1473` (#1473)

`hfont1255.exe fon1473` (`enum`, `asp` and `ansi` lines, described in the
source), run 51202673563 (2026-12-23, Server 2025 and 2022 the same, a
workflow with this step alone on branch `ci-1473`), kept as
`fon1473-windows.txt` and replayed by `gdi/raster_tests.rs`.

- EnumFontFamiliesExW gives each raster face's strikes from a 96 dpi and
  a 120 dpi file (tmDigitizedAspectX and Y 96 or 120): MS Sans Serif 13
  16 20 24 29 37 at 96, 16 20 25 29 36 46 at 120; MS Serif 13 16 19 21 27
  35 (and 10, 11) at 96, 16 20 23 27 33 43 at 120; Courier 13 16 20 at
  96, 16 20 25 at 120; System 16 (weight 700) and Fixedsys 15 at 96;
  Small Fonts 3 5 6 8 10 11 at 96, 3 6 8 10 12 13 at 120 (its 10s are 4
  and 5 wide, one in each file). Merged where alike they are exactly
  `strikes.rs`'s table.
- A stretched font's digitized aspect is its file's times the stretch
  along (X) and up (Y): MS Sans Serif's 16 twice is 192 192, Small Fonts'
  8 five times along and four up 480 384. OTW gives 96 96 always (#1494).
- Asked ANSI_CHARSET instead of DEFAULT_CHARSET, MS Sans Serif and Small
  Fonts at -13, 10, 12, 26 and 32 with widths 1 to 30 select what they
  select in round wid1269, all 300.

What the mapper does with a width (`strikes.rs`): the stretch along is
always the multiple of the strike's average nearest the width (1 to 5),
in all 2430 lines. Windows 3.x's penalty weights (Microsoft, "Windows
Font Mapping", Ron Gery, 1992, Table 1: height over 600 and 150 a pixel,
under 150 a pixel, width 50 a pixel, a stretch 50, 20 x (the multiples up
and along), an uneven stretch 4 x 100 x the larger over the smaller
multiple) give 2281 of the 2430 lines but lose 84 that OTW's fitted costs
give; refitted (and with a cost for Small Fonts' strikes under 6 rows)
they reach about 2385 and still lose 15 or more. A cost per strike, per
file (96 or 120 dpi) or per direction of an uneven stretch did not do
better. Kept: OTW's costs and 60 for a strike under 6 rows with a width,
2166 of 2430 (264 left, #1473), none lost.

## Where tmOverhang counts (#1486)

Round `ovh1486` (`hfont1255.exe ovh1486`; lines `ovh FACE h H style
STYLE KIND ...`, see the round's comment), runs 51211564637 and
51212092545 (2026-12-23, Server 2025 and 2022 the same, a workflow with
this step alone on branch `ci-1486`; the second adds the white
background of lpDx 2 more, 2 less and the last 20 more), kept without
the `ell` and `path` lines as `ovh1486-windows.txt` and replayed by
`gdi/overhang_tests.rs` and `controls/overhang_label_tests.rs`: MS Sans
Serif at 13 and 26 and the System font at 16 and 32; regular, bold,
italic and bold italic.

- DrawText's DT_CENTER and DT_RIGHT place a line by its extent and
  tmOverhang (MS Sans Serif 13 bold's "Hello", 29, ends 30 left of the
  right; centred in 200 or 201 it starts 85 in), each line of several
  its own; DT_LEFT at the left. DT_CALCRECT is the widest line's extent
  plus tmOverhang, once.
- DT_WORDBREAK breaks where the line and tmOverhang no longer fit:
  bold "Hello World", 66, breaks in 66 and not in 67; italic, 55, not
  in 61.
- DT_EXPANDTABS counts the overhang once in the line; its tabs stop at
  multiples of 8 tmAveCharWidth (40 for MS Sans Serif 13, 48 bold, 64
  for the System font italic). GetTabbedTextExtent and TabbedTextOut
  count no overhang and stop at 8 dialog base units (72 - 24 = 48;
  MS Sans Serif 26 italic and bold italic at 104, 13 units where
  regular has 12: #1498).
- ExtTextOut OPAQUE with lpDx: the background reaches the sum of lpDx
  or, where further, the last glyph's place plus its advance plus the
  shear's overhang, then the emboldening's column: MS Sans Serif 13
  italic "Hello" with lpDx its widths (24) 30, 2 more each (34) 38, 2
  less (14) 22, the last 20 more (44) 44; bold 30, 40, 22, 50; regular
  24, 34, 16, 44 (the last glyph's end there too). ETO_CLIPPED cuts the
  overhanging ink at the rectangle, ETO_OPAQUE fills the rectangle only.
- A classic push button and an SS_CENTER or SS_RIGHT static place their
  label as DrawText does, by the extent and the overhang: bold "Hello"
  from 35 in a button 100 or 101 wide (36 by the extent alone at 101),
  italic from 35, not 38. Twice up the cell is taller than the controls
  (24 and 20): those lines' origins are of cut ink and not replayed.
- DT_END_ELLIPSIS and DT_PATH_ELLIPSIS with DT_MODIFYSTRING: the lengths
  printed cannot tell a shortened string from a whole one (not kept;
  OTW has no ellipses: #1496).
- (#1498, from the same lines, no new run.) The tabbed functions'
  default stop is 8 x ((letters / 26 + 1) / 2), the letters "A-Za-z"
  measured as GetTextExtentPoint does, the overhang once: MS Sans Serif
  26 italic 646 + 12 = 658 gives 13 (104), regular 646 gives 12 (96),
  bold italic 698 + 13 gives 14 (112); at 13 italic 323 + 6 stays 6, and
  the System font 32 italic's 858 + 15 stays 17. All 16 fit.
- (#1495) The upright regular faces' "2 less" background (MS Sans Serif
  13: 16 for lpDx summing 14) is the same rule as the bold and italic
  faces': the last glyph's place plus its advance. The older lines of
  cell1360.c round 1391 agree for TrueType on scaled DCs (DejaVu Sans on
  3 by 2 with lpDx of 3s: the cell to the 'o's black box, 28, past the
  sum, 23).
