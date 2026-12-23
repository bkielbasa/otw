---
program: hfont1254.c
issues: [1254, 1281, 1354, 1283, 1374, 1282, 1440]
prints: "for six of OTW's TrueType faces in eighteen modes that scale without turning, at sixteen heights and widths: TEXTMETRIC, extents, GetTextExtentExPoint's extents, GetCharWidth32, GetCharABCWidths, GetGlyphOutline's GGO_METRICS, GetOutlineTextMetrics and the device box of the ink of TextOut"
kept_as:
  - crates/otw-win32-core/src/win32/gdi/testdata/hfont1254-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/hfont1281-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/hfont1354-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/hfont1374-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/hfont1282-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/hfont1440-windows.txt
---

# hfont1254: `hfont1254.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `hfont1254.c` | For DejaVu Sans, DejaVu Serif, Liberation Sans (400 and 700), Carlito and Selawik, loaded from OTW's `fonts/` with AddFontResourceEx: in MM_TEXT, isotropic mapping modes of 2, 3, 1/2, 2/3 and 3/2, anisotropic 2 by 3, 3 by 2, 1 by 2, 2 by 1 and a y flipped, MM_LOMETRIC, MM_HIMETRIC, MM_LOENGLISH, MM_TWIPS, world transforms scaling by 2, by 1 and 3, by 1/2; at lfHeight 0, -7, -8, -11, -13, -16, -20, -37, 8, 11, 13, 16, 24 and (height, width) (0, 10), (-16, 10), (16, 7): TEXTMETRIC, GetTextExtentPoint32 of "Hello, World" and of a 64 character line, GetTextExtentExPoint's extents, GetCharWidth32 and GetCharABCWidths of 'W' and 'i', GetGlyphOutline(GGO_METRICS) of 'W' with the identity MAT2, GetOutlineTextMetrics' sizes and the device box of the ink of "Hello" drawn by TextOut at device (400, 400) (#1254) | `crates/otw-win32-core/src/win32/gdi/testdata/hfont1254-windows.txt` (replayed by `gdi/truetype_scaled_tests.rs`) |

Run 50881566649 (2026-12-21, Windows Server 2025 and 2022, a workflow
with this step alone on branch `ci-1254`, 96 dpi). Server 2025's output
is kept; 2022's differs in 28 lines, all GetGlyphOutline's box of 'W'
in the fonts of one or two device pixels that MM_HIMETRIC and MM_TWIPS
make of the explicit heights.

- A TrueType font on a DC that scales without turning is made on the
  device, square there: an em height (negative) is the em times the
  length of a logical unit up the page, rounded; a cell height
  (positive) is that cell unrounded, as the 16.16 scale it makes
  (DejaVu Sans at 16 where a unit is two thirds of a pixel: the cell of
  10.67, 10 pixels high, 15 logical units); a width is the width along
  the page in pixels, rounded.
- TEXTMETRIC is the device font's scaled back: the height and the ascent
  each halves up, the descent the height less the ascent, the internal
  leading the device cell over the em asked for (unrounded) scaled
  back, the external leading and the average width the design's at the
  16.16 scale scaled back, the greatest width the device one scaled back.
- GetTextExtentPoint32 and GetTextExtentExPoint's extents are the device
  advances summed and scaled back as they go, halves up; GetCharWidth32
  is a device advance scaled back.
- GetCharABCWidths: the device glyph's left and right edges scaled back
  halves up, A the left, B the distance between them, C what the
  advance leaves ('W' of DejaVu Sans at 24 doubled: 1 39 1 advancing 41
  on the device, 1 19 1; at -16 tripled 1 45 1 advancing 47, 0 15 1).
  Fitted offline against GetGlyphOutline's 'W' (#1283): every one of
  the 1440 lines of this round that scale along the page and the 588 of
  round 1281; A and B scaled back each fit 1416 and 535.
- With lfWidth given, tmMaxCharWidth is the head box at the width's own
  16.16 scale (the width on the device, unrounded, over xAvgCharWidth),
  scaled back halves up (#1283, also against hfont1228.c: 586 lines);
  MM_TEXT too (DejaVu Sans with a width of 10: 55, not the 16 pixel em
  stretched, 56).
- GetGlyphOutline answers in device pixels, the device font's glyph
  (DejaVu Sans with no height doubled: 'W' 16 by 12 advancing 17, MM_TEXT's
  16 pixel em). GetOutlineTextMetrics' sizes are the design at the
  logical em.
- The ink is the device font's as MM_TEXT draws it, upright where y is
  flipped.
- A world transform that scales x and y apart (1 by 3) does not make the
  font square on the device (hfont1228.c's 2 by 1 too: DejaVu Sans' average
  width stays 8 at 16): round 1281 below. OTW leaves turned and sheared
  transforms as they were.

## Round 1281

`hfont1254.exe FONTS 1281`: DejaVu Sans and Liberation Sans under world
transforms of (2, 1), (1, 2), (1, 3), (3, 1), (2, 3), (3, 2), (1.5, 1),
(1, 1.5), (1/2, 1), (2, -1), (2, -2), (-2, 1), GM_ADVANCED with an
identity world transform on mappings of 2 by 1, 1 by 3, 2 by -2 and
MM_LOMETRIC, and world transforms on mappings that scale the other way,
at 21 heights and widths. Run 51016820799 (2026-12-22, Windows Server
2025 and 2022, a workflow with this step alone on branch `ci-1281`, 96
dpi); the two outputs are the same line for line, Server 2025's is kept
as `crates/otw-win32-core/src/win32/gdi/testdata/hfont1281-windows.txt`
(replayed by `gdi/truetype_scaled_tests.rs`).

- In GM_ADVANCED a TrueType font is not square on the device but
  stretched as a logical unit is, by the world transform and the mapping
  alike (a mapping of 2 by 1 with no world transform answers as a world
  transform of 2 by 1; a world transform of 2 by 1 on a mapping of 1 by 2
  as an isotropic 2). GM_COMPATIBLE's mappings make it square.
- Its em is the one up the page, as where it is square, and TEXTMETRIC
  is that font's scaled back: DejaVu Sans at -16 under (1, 3) is MM_TEXT's
  19 15 4 3 0 8 45 (the 48 pixel em's cell over 3), with no height the
  em of 5 (6 5 1 1 0 3 14).
- Its advances are the design widths at the em along the page, rounded
  on the device, never fitted to the grid, and scaled back as the line
  goes: "Hello, World" at -16 is 97 under (1, 3), (1, 2) and (1, 1.5)
  (the design widths at 16 pixels, where the fitted 16 pixel em has 94),
  98 under (2, 1) (the design at 32, halved), 99 under (1.5, 1), 98 under
  (1/2, 1) (the design at 8, doubled). A cell height's em is the 16.16
  scale's, unrounded (16 under (2, 1): the em of 13.74 twice as wide,
  85), and so is an em height's on the device (no height under (1, 1.5):
  the em of 11, 16.5 pixels high, 67).
- GetGlyphOutline's box is the design outline stretched on the device
  ('W' at -16 under (1, 3): 16 by 35, advancing 16).
- Flipped (round 1354 below): y flipped by the world transform or an
  anisotropic mapping draws the text upside down above its origin and
  GetGlyphOutline answers it flipped; MM_LOMETRIC's y draws it upright.
  Where x and y scale alike and y is flipped the font is not fitted
  either ((2, -2) with no height: 49 long, where (2, 2) has 47), nor in
  MM_LOMETRIC (-37: 230 where GM_COMPATIBLE has 214). x flipped mirrors
  it.

## Round 1354

`hfont1254.exe FONTS 1354`: round 1281's lines for DejaVu Sans and
Liberation Sans under world transforms of (1, -1), (-1, 1), (-2, 2),
GM_ADVANCED with an identity world transform on an anisotropic mapping
of 1 by -1, of 96 by -96 over 254 (MM_LOMETRIC's scale), of -2 by 2, a
window of 1 by -1 on a viewport of 2 by 2, an isotropic mapping of 2 by
-2 and MM_LOENGLISH, (2, -2) on a mapping of 1 by -1, and MM_LOMETRIC
under world transforms of (1, -1) and (-1, 1); then, for DejaVu Sans at
no height and -16 in those and round 1281's flipping modes, the picture
of "Hello" (each row's darkness), the box of its OPAQUE cell and of its
ink with TA_BASELINE. Run 51026935224 (2026-12-22, Windows Server 2025
and 2022, a workflow with this step alone on branch `ci-1354`, 96 dpi);
the outputs are the same line for line, Server 2025's is kept as
`crates/otw-win32-core/src/win32/gdi/testdata/hfont1354-windows.txt`
(replayed by `gdi/truetype_flip_tests.rs`).

- GM_ADVANCED flips the text across where the world transform's x scale
  or an isotropic or anisotropic mapping's (its window's or viewport's)
  is negative, up the page likewise for y, two flips undoing each other
  ((2, -2) on a mapping of 1 by -1 is upright and fitted, 47 long). The
  fixed mapping modes' y up the page does not flip it: MM_LOMETRIC draws
  upright where an anisotropic mapping of the same scale draws upside
  down; a world flip on MM_LOMETRIC flips it.
- Flipped text is the upright text mirrored about the point it is drawn
  at, to the pixel ((2, 1)'s "Hello" mirrored up is (2, -1)'s but for one
  pixel of 370); upside down at TA_TOP it lies above that point, at
  TA_BASELINE below it.
- Flipped, the font is never fitted to the grid: its advances are the
  design widths rounded at the em asked for on the device, unrounded
  (lfHeight -12 in MM_LOMETRIC flipped: the em of 4.54 pixels, 69
  logical units long), its TEXTMETRIC, extents and ABC widths those of
  that font upright; GetGlyphOutline answers the glyph mirrored ('W' at
  -16 under (-2, 1): from (-31, 12), advancing -32).
- The OPAQUE cell is a pixel wider than the text at each end ((2, 1):
  399 to 483 for text from 400), flipped one more at its right. Not
  GM_ADVANCED's: the runner smooths the default quality with ClearType,
  whose cell is wider so in GM_COMPATIBLE too; grayscale and
  non-antialiased text's is the text's (cell1360.c, #1360).
- Upright in GM_ADVANCED, MM_LOENGLISH and MM_LOMETRIC's advances from
  about 14 pixels up are the design's at the em unrounded (MM_LOENGLISH's
  -16, the em of 15.36: 96; MM_LOMETRIC's -37, 13.98: 230), below it
  fitted at the em rounded. No height in MM_LOMETRIC is 42 logical units
  (12 points, rounded), the em of 15.87 pixels (Liberation Sans flipped:
  230 long, where 16 pixels would give 233).

## Round 1374

`hfont1254.exe FONTS 1374`: DejaVu Sans, Liberation Sans, Carlito,
Caladea and Selawik under world transforms that turn by 30, 45, 90, 180,
270 and 330 degrees, turn doubled, scale by 2 by 3 (or 2 by 1, 1 by 2)
before and after a turn, shear x by a half and a quarter and y by a
half, a turn on an anisotropic mapping of 2, and escapements of 90 and
30 degrees in GM_COMPATIBLE, GM_ADVANCED, on a scale of 2 by 3 and on a
turn they undo; at sixteen heights and widths, round 1254's lines (the
font lines without the face got). Run 51071273706 (2026-12-22, Windows
Server 2025 and 2022, a workflow with this step alone on branch
`ci-1374`, 96 dpi); the outputs are the same line for line, Server
2025's is kept as
`crates/otw-win32-core/src/win32/gdi/testdata/hfont1374-windows.txt`
(replayed by `gdi/truetype_turned_tests.rs`).

- The font's turn is the transform's and the escapement's together:
  an escapement of 90 degrees on a turn of 90 is upright (DejaVu Sans
  at -16: MM_TEXT's 19 15 4 3, 94 long); an escapement alone in
  GM_COMPATIBLE turns it as a world transform does.
- Turned or sheared, the font is made on the device: its em is the
  height times the length of a logical unit up the font, its stretch a
  logical unit's along its baseline; no height is still 16 pixels up the
  page (a scale of 2 by 3 with an escapement of 90 degrees: the em of 5).
  A turn of 180 degrees is a flip (round 1354).
- It is never fitted. Turned by a right angle its advances are the
  design widths at that size each rounded to a pixel for most fonts
  and sizes (DejaVu Sans at -16: 97; 47 of 65 lines, Carlito and
  Selawik some a pixel longer); at other angles and sheared they are
  rounded to a sixteenth of a pixel and the line scaled back as it goes
  (98; 267 of 325 lines). GetCharWidth32 there is the advance unrounded,
  scaled back (DejaVu Sans' 'i' at -16 doubled and turned by 30: 4, the
  32 pixel em's 8.89 halved).
- TEXTMETRIC's ascent and descent are a cell of the turned font's own:
  turned by a right angle the Windows ascent and descent, at other
  angles or sheared the design box's (head yMax, yMin), each on the
  device plus about 28/2048 of the em, rounded up (fitted: 1568 of 1625
  ascents and descents), then scaled back as the upright font's
  (DejaVu Sans at -16: 20 16 4 4 turned by 90, 28 20 8 12 by 30, 29 21 8
  13 sheared by a half, where its em is 17.9 pixels). The widths,
  external leading and GetOutlineTextMetrics are the upright font's.
- GetGlyphOutline answers the device glyph as the DC turns it ('W' at
  -16 doubled and turned by 30: 33 by 33, advancing (27, 16)).

## Round 1282

`hfont1254.exe FONTS 1282`: round 1254's six faces at sizes of a device
pixel or two: MM_TEXT at heights of -4 to 5 (and -1, -2 and 2 with
widths); a logical unit of a tenth of a pixel (em heights of -1 to -30,
cells of 1 to 40, widths of 1 to 40 at -10, -16 and 16, widths of 10 and
20 at -5 to -9); a hundredth (ems of 1.30 to 1.70 pixels, cells of 1.44
to 3, a width of a pixel at ems of 0.6 to 1 and cells of 0.7 to 1.3);
MM_HIMETRIC, MM_TWIPS and MM_HIENGLISH at -16 and 16 with widths, and at
-40 to -60 and 40 to 80; round 1374's lines. Runs 51138058435 and
51138561804 (2026-12-22, Windows Server 2025 and 2022, a workflow with
this step alone on branch `ci-1282`, 96 dpi; the second added the widths
at the smallest ems); the outputs are the same but for GetGlyphOutline's
box of 'W' at the 2 pixel em (2 by 1 on Server 2025, 2 by 2 on 2022).
Server 2025's second is kept as
`crates/otw-win32-core/src/win32/gdi/testdata/hfont1282-windows.txt`
(replayed by `gdi/truetype_small_tests.rs`).

- An em under a pixel and a half on the device, asked for (lfHeight
  negative) or made by a cell (positive, at the cell's 16.16 scale), is
  the 2 pixel em: its cell, internal leading, widths and advances are
  the 2 pixel em's, in MM_TEXT too (lfHeight -1, 1 and -2 are one font).
  At 1.5 pixels and over the em is the one asked for (DejaVu Sans at -15
  where a unit is a tenth of a pixel: 10 10 0 -5, a pixel high).
- A width given grows with the em, its 16.16 scale by the ratio of the
  ems' scales, rounded (DejaVu Sans of -16 and 5 in MM_TWIPS: 40 for 21,
  an average width of 10 twips). Where the average width at the em asked
  for is under half a pixel, the width is left out and the font is the
  square 2 pixel em (MM_HIMETRIC's -16 with any width; DejaVu Sans
  leaves it out at the em of 0.95 pixels, 0.481 wide, and keeps it at 1,
  0.507; Liberation Sans, wider, leaves it out at 0.85, 0.493, and keeps
  it at 0.9).
- The internal leading is the cell over the em as its 16.16 scale keeps
  it (-152 where a unit is a hundredth: 100 high, the em of 49/32 pixels
  153 units, -53; -150: -50).
- Widths of about a tenth of a pixel make a cell of their own (DejaVu
  Sans at -10 tenths with a width of 1: 20 10 10 0, at -16: 30 20 10 14)
  and draw nothing (round 1440, #1440).

## Round 1440

`hfont1254.exe FONTS 1440`: DejaVu Sans, Liberation Sans, Carlito and
Selawik where a logical unit is a hundredth of a pixel, at lfHeight
-100, -160, 160, -300, -1000 and -3000 with lfWidth 5 to 40 (0.05 to
0.40 pixels), the fields of round 1254's lines. Run 51237115782
(2026-12-23, Windows Server 2025 and 2022, a workflow with this step
alone on branch `ci-1440`, 96 dpi); the outputs are the same but for
GetGlyphOutline's box of 'W' at the 2 pixel em. Server 2025's is kept
as `crates/otw-win32-core/src/win32/gdi/testdata/hfont1440-windows.txt`
(replayed by `gdi/truetype_small_tests.rs`).

- A width makes a cell of its own where its 16.16 scale (the width on
  the device over the design's average width, grown with the em as
  round 1282 found) is 16 or less: DejaVu Sans at 0.26 pixels (16.4)
  and not at 0.27 (17.05), at every em; at the em of a pixel, grown to
  2, at 0.13 (8, 16 grown) and not at 0.14 (9, 18).
- That cell is the Windows ascent and descent at the 16.16 scale of the
  em asked for (before it grows), in 64ths of a pixel cut down, each
  with a 64th of that em more (cut down), rounded up: DejaVu Sans of
  -3000 29 and 8 (27.85 and 7.07; its own 28 and 7), Carlito 30 and 9
  (28.56, 8.06), Selawik 33 and 8 (32.37, 7.53); a whole margin of
  28/2048 or 32/2048 of the em does not fit both those and MM_TWIPS'
  em of 1.0625 pixels (DejaVu Sans 1 and 1, 0.986 up).
- The internal leading, the average and the greatest width are any
  width's; at such widths most advances are 0 and "Hello" draws
  nothing.
