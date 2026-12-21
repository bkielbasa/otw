---
program: hfont1254.c
issues: [1254]
prints: "for six of OTW's TrueType faces in eighteen modes that scale without turning, at sixteen heights and widths: TEXTMETRIC, extents, GetTextExtentExPoint's extents, GetCharWidth32, GetCharABCWidths, GetGlyphOutline's GGO_METRICS, GetOutlineTextMetrics and the device box of the ink of TextOut"
kept_as:
  - crates/otw-win32-core/src/win32/gdi/testdata/hfont1254-windows.txt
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
- GetCharABCWidths: the device glyph's A and B scaled back halves up, C
  what the advance leaves.
- GetGlyphOutline answers in device pixels, the device font's glyph
  (DejaVu Sans with no height doubled: 'W' 16 by 12 advancing 17, MM_TEXT's
  16 pixel em). GetOutlineTextMetrics' sizes are the design at the
  logical em.
- The ink is the device font's as MM_TEXT draws it, upright where y is
  flipped.
- A world transform that scales x and y apart (1 by 3) does not make the
  font square on the device (hfont1228.c's 2 by 1 too: DejaVu Sans' average
  width stays 8 at 16); OTW leaves such transforms, turned and sheared
  ones, as they were.
