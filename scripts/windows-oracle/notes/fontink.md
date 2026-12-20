---
program: fontink.c dwgdi.cpp
issues: [904, 903, 905, 884]
prints: "where GDI puts the ink of the same fonts (#904), loaded from fonts/: for 17 faces and 16 LOGFONT heights ..."
kept_as:
  - crates/otw-win32-core/src/win32/ttfont/testdata/fontnatural-windows.txt
  - crates/otw-win32-core/src/win32/ttfont/testdata/fontadv-windows.txt
  - crates/otw-win32-core/src/win32/ttfont/testdata/fontink-windows.txt
  - crates/otw-win32-core/src/win32/ttfont/testdata/fontoutline-windows.txt
---

# fontink: `fontink.c`, `dwgdi.cpp`

| Program | Prints | Kept as |
| --- | --- | --- |
| `fontink.c` | where GDI puts the ink of the same fonts (#904), loaded from `fonts/`: for 17 faces and 16 LOGFONT heights GetGlyphOutlineW(GGO_METRICS)'s origin and black box of ASCII in every lfQuality, GetCharABCWidthsW against them, the first and last inked column of TextOutW's and DrawTextW's two lines in each lfQuality, GGO_BITMAP's rows for three faces at three heights, and CLEARTYPE_NATURAL_QUALITY's widths at 46 heights (#903); run as `fontink.exe FONTS outlines` it prints, for every face and those heights, GGO_NATIVE's contours in 64ths of a pixel (lfQuality 3, and 4 where they differ: nowhere), GGO_BITMAP, GGO_GRAY4_BITMAP's and GGO_GRAY8_BITMAP's levels in lfQuality 4, and TextOutW's pixels of single characters. What it showed: the glyphs are drawn from the outline the font's instructions leave (the one the widths come from); without smoothing a pixel is on when its centre is in or on that outline, with the dropout rule SCANCTRL and SCANTYPE asked for (stubs: the H's stem ends between two columns stay empty; rule 0 for a font without programs), in a box of the pixels whose centres the outline's extent holds, cut off at the font's ascent and descent; with standard smoothing the same conversion runs four times as large (eight for GGO_GRAY8_BITMAP) on the outline fitted with GETINFO saying "smoothed" (Liberation Sans rounds its stems to quarter pixels then), a pixel's level being its parts that are on, and TextOutW darkens by about `1 - (1 - level/16)^(1/2.3)`; a font is smoothed only at the sizes its `gasp` table has GASP_DOGRAY for (Liberation Sans from 9 to 17 pixels per em is black and white in ANTIALIASED_QUALITY), while GASP_GRIDFIT changes nothing; the interpreter scales with halves rounded up, and a component's writes to the control values reach the components after it (Carlito's full stop). The default lfQuality there is ClearType, whose boxes and ink are wider (not drawn by OTW; in the raw output only). CLEARTYPE_NATURAL_QUALITY's widths (#903) are the design widths scaled to 64ths of a pixel and rounded up from 30 64ths by a font with instructions, from 32 by one without (Selawik), at a whole number of pixels per em also where the other qualities measure Selawik's cell heights at a fraction of one: all 74290 but DejaVu Sans' X at 24 pixels, 17 for its 16.44 | `crates/otw-win32-core/src/win32/ttfont/testdata/fontnatural-windows.txt` (the `n` lines, an `n = w` written out from `fontadv-windows.txt`), compared by `ttfont/advance_tests.rs`; `crates/otw-win32-core/src/win32/ttfont/testdata/fontink-windows.txt` (the boxes without smoothing and with standard smoothing, the lines' ink in both, the bitmaps: `scripts/windows-oracle/fontink.c`'s output through the filter described in `ttfont/ink_tests.rs`) and `fontoutline-windows.txt` (the outlines and the smoothed levels of three faces at three heights), compared by `ttfont/ink_tests.rs` |

Runs 50471923468 (2026-12-19, Windows Server 2025 and 2022, branch
`ci-904`; the same on both but one pixel of DejaVu Sans' `v` at 16) and
50474580775 (Server 2025, `fontink.exe FONTS outlines`): #904, with
`dwgdi.cpp` (#905), the natural widths (#903) and `edit884.c` (#884) in
the first.
