---
program: ttscan1033.py
issues: [1033]
prints: "the TrueType scan conversion (#1033): four fonts it builds at 32 pixels per em, a font unit a 64th of a ..."
kept_as:
  - crates/otw-win32-core/src/win32/ttscan/testdata/ttscan1033-windows.txt
---

# ttscan1033: `ttscan1033.py`

| Program | Prints | Kept as |
| --- | --- | --- |
| `ttscan1033.py` (Python with fontTools, ctypes; no build; `ttscan1033-data.json`: the outlines OTW fits of six glyphs of the shipped fonts whose pixels differed, and 48 curves passing near a centre) | the TrueType scan conversion (#1033): four fonts it builds at 32 pixels per em, a font unit a 64th of a pixel, whose 2601 glyphs each put one thing on or beside a pixel centre (an edge, a corner or a flat stretch each way round, a curve through a centre at its middle and its quarters, curves a hair from one, the point between two control points, strokes between two centres under each dropout rule, the stub rules, two dropouts in one column, shipped glyphs moved by a 64th), and GGO_BITMAP's and GGO_GRAY2/4/8_BITMAP's rows of each. What it showed: a crossing that goes up starts ink at the first centre at or after it and one that goes down ends it at the last centre at or before it, so a contour with its ink on its left loses the centres on its edges; a flat stretch on a scan line counts where the contour turns right into and out of it; the point between two control points is their middle with the half rounded up, taken after the scaling for the levels; a curve is cut at its extremes into whole 64ths (each new point so far along from the one before, to the nearest) and followed exactly between; a centre exactly on a curve is on the chord's side; the smart rules take the middle of the two crossings as whole 64ths (a line's to the nearest); the columns' dropouts go from the top down and a dropout is skipped when its other pixel is on; the levels are the same conversion with the same dropout rule 2, 4 or 8 times as large; a glyph's own SCANCTRL and SCANTYPE are honoured, SCANTYPE 2, 3, 6 and 7 are no dropout control, and a font without programs gets rule 0. Not settled here: the whole 64th the smart rules take a curve's crossing for (the `e-amp` probes; `scan1033.py` below) | `crates/otw-win32-core/src/win32/ttscan/testdata/ttscan1033-windows.txt` (each probe's effective rule, contours, bitmap and 17 levels on one line; the 5 and 65 levels and the raw output are not kept), replayed by `ttscan::windows_tests` |

Run 50541743363 (2026-12-19, Windows 10.0.26100.34034, a trimmed copy of
this workflow on branch `ci-1033`: `python ttscan1033.py OUT.txt`):
`ttscan1033.py`'s first round (#1033).
