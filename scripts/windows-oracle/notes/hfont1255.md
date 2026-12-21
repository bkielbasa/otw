---
program: hfont1255.c
issues: [1255]
prints: "for the seven raster fonts, the TEXTMETRIC each height and width selects in MM_TEXT, then in fourteen mapping modes and world transforms TEXTMETRIC, the extent, GetCharWidth32, GetTextFace and the device ink of a drawn string"
kept_as:
  - crates/otw-win32-core/src/win32/gdi/testdata/hfont1255-windows.txt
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
  18 triples it. OTW's bitmap faces do not stretch (#1255 leaves it).
- Turned by 30 degrees every raster font is Arial (GetTextFace says so,
  TMPF_TRUETYPE set); turned by 90 degrees it stays the raster font,
  its ink turned.
