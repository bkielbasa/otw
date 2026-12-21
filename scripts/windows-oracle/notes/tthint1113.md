---
program: tthint1113.py ct1113.cpp
issues: [1113]
prints: "the TrueType interpreter under ClearType (#1113): a font tthint1113.py builds, one glyph per probe whose program reports what it sees (GETINFO's answers, the size, coordinates, each rounding, each move across before and after IUP, the minimum distance, MIRP's cut-in, DELTAP and DELTAC, the phantom points) as the heights of boxes, a base-64 digit each, and what ct1113.cpp reads of every glyph: GDI's ExtTextOut pixels in lfQuality 3 to 6 (per column and colour channel the topmost changed row, and the row above the baseline), GetCharABCWidthsI, DirectWrite's GetGdiCompatibleGlyphMetrics and its alpha textures in five rendering modes"
kept_as:
  - crates/otw-win32-core/src/win32/tthint/testdata/tthint1113-windows.txt
---

# tthint1113: `tthint1113.py`, `ct1113.cpp`

GetGlyphOutline(GGO_NATIVE) gives the black-and-white outline in every
lfQuality, so ClearType's fitting cannot be read from points. These
probes read it from pixels: a program splits each value into base-64
digits and makes one box per digit that many pixels tall (SCFS along y,
which ClearType leaves alone).

Build and run (a trimmed workflow with only this step, on a throwaway
branch):

    python -m pip install fonttools
    python tthint1113.py --list > out\probes.txt
    python tthint1113.py --font out\probe.ttf
    python tthint1113.py --font out\native.ttf native
    python tthint1113.py --font out\widths.ttf widths
    cl /nologo /EHsc ct1113.cpp dwrite.lib gdi32.lib user32.lib
    ct1113.exe out\probe.ttf OTWProbe1113 out\probes.txt > out\ct1113.txt
    ct1113.exe out\native.ttf OTWProbe1113N out\probes.txt > out\ct1113-native.txt
    ct1113.exe out\widths.ttf OTWProbe1113W out\probes.txt > out\ct1113-widths.txt

Runs 50807264340, 50807921013, 50808240386, 50809945232, 50812905054 and
50813973158 (2026-12-21, Windows 10.0.26100.34034, branch `ci-1113`,
`smoothing 1 2 1200 1`): six rounds of probes, each run with all the
earlier ones, which came out the same every time.

What they showed (GDI's CLEARTYPE_QUALITY and CLEARTYPE_NATURAL_QUALITY
and DirectWrite's four ClearType rendering modes agree on everything
but GETINFO):

- GETINFO: selector 64 gets bit 13 in every ClearType mode; 128 gets
  bit 14 in CLEARTYPE_QUALITY and GDI_CLASSIC (the black-and-white
  widths); 2048 gets bit 18 in GDI's two qualities and in DirectWrite's
  NATURAL_SYMMETRIC; 1024 gets bit 17 in DirectWrite's NATURAL and
  NATURAL_SYMMETRIC; 256, 512 and 4096 get nothing. Selector 32 gets
  bit 12 in lfQuality 4 only.
- MPPEM is the pixels per em along both axes; MPS is the size in points
  at 96 dpi (24 at 32 pixels, 10 at 13), in every mode, black and white
  too. GC gives the same coordinates as in black and white.
- Where the projection vector is not along y (along x, slanted; the
  freedom vector does not matter), ROUND, MDAP, MDRP, MIRP and MIAP
  round on a grid of a sixteenth of a pixel: RTG to the nearest 4
  64ths (halves up), RTHG to 2 more than a multiple of 4, RTDG to the
  nearest 2, RDTG down and RUTG up to 4. SROUND keeps its period in
  whole pixels.
- The minimum distance is half of SMD's there (32 for the default, 64
  for 128, 15 for 30, 21 for 43).
- MIRP's cut-in is a sixteenth of SCVTCI's there (a control value 4
  64ths from the distance is taken, 6 is not; 10 is with a cut-in of
  200) and holds without rounding too; MIAP's stays whole.
- MSIRP there does not take its distance: the point keeps its unfitted
  distance from the reference point (it follows a reference point that
  moved), is touched, and the reference points are set.
- DELTAP is not taken along x, nor along y unless a move along y
  touched the point and IUP along y has not run (IUP along x may have).
  DELTAC is taken. SHPIX, SCFS, MIAP, MDAP, ALIGNRP, SHP, SHC, IP,
  ALIGNPTS, ISECT and unrounded MDRP move as in black and white.
- The font whose `prep` runs INSTCTRL 3 with 4 keeps the black-and-white
  MSIRP and DELTAP, and its unrounded MIRP takes the control value; the
  grid, the minimum distance and the rounded MIRP's cut-in stay
  ClearType's.
- The advance point does not start on a whole pixel (96.875 pixels: 97
  in black and white), and the glyph is drawn from where the origin
  point ends, to the subpixel.
- In every mode: SHC touches the points it moves, SHZ does not.
- The rasteriser (the `f` probes, kept only as raw output): six samples
  across a pixel, each subpixel the mean of the three subpixels around
  it (a box one pixel wide is 55 aa ff aa 55 in DirectWrite's 3x1
  texture; coverage comes in sixths). GDI's pixels of black on white
  are darker by 36, 73, 111, 153, 197 and 255 for one to six sixths.

Not settled (#1203): with the black-and-white widths, a
glyph whose black-and-white advance is not its design advance is fitted
into it. A DELTAP of the advance point in the black-and-white program
makes IP between the origin and the advance, run before that DELTAP,
spread the points by the ratio of the two advances (`X.p`), while GC of
the advance point still reads the design's (`Ya`) and IP after the
DELTAP does nothing (`Yb`); an advance that only rounds does not spread
IP's points (`Yd`) but moves MIRP's from the origin 11 64ths (`Yf`).

Kept: `tthint1113-windows.txt`, the `cvt`, `p` and `a` lines of
`--list` and, decoded from the box heights of round six's output, `v`
(the font as it is), `vn` (`native`) and `vw` (`widths`, the `X` and
`Y` probes) lines: probe, mode (`x3` to `x6` GDI's lfQuality, `d2`
GDI_CLASSIC, `d3` GDI_NATURAL), values. Replayed by
`tthint::cleartype_tests::the_probes_are_windows`.
