---
program: fontink.c dwgdi.cpp
issues: [904, 903, 905, 884, 1763, 1766, 1775]
prints: "where GDI puts the ink of the same fonts (#904), loaded from fonts/: for 17 faces and 16 LOGFONT heights ..."
kept_as:
  - crates/otw-win32-core/src/win32/ttfont/testdata/fontnatural-windows.txt
  - crates/otw-win32-core/src/win32/ttfont/testdata/fontadv-windows.txt
  - crates/otw-win32-core/src/win32/ttfont/testdata/fontink-windows.txt
  - crates/otw-win32-core/src/win32/ttfont/testdata/fontoutline-windows.txt
  - crates/otw-win32-core/src/win32/ttfont/testdata/bold1763-windows.txt
  - crates/otw-win32-core/src/win32/ttfont/testdata/cleartype1766-windows.txt
  - crates/otw-win32-core/src/win32/ttfont/testdata/cleartype1775-windows.txt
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

Run 51411068667 (2026-12-23, Server 2025 and 2022 the same, branch
`ci-1766`, deleted): `fontink.exe FONTS cleartype1766` (#1763, #1766).
With only selawk.ttf of Selawik's files, Selawik at 600 and 700 is the
regular face made bold: tmWeight 700, every width a pixel wider, its
GGO_NATIVE outline widened (the points of every stretch running down
the page a pixel right) and its smoothed levels the regular ones each
with its left neighbour's added. With the other four files added, a
weight takes the nearest face not heavier than asked ("Selawik" at 600
is the regular face made bold, at 700 Selawik Bold), and a face two
hundred or more lighter than asked is made bold unless it is a bold one.
Kept as `ttfont/testdata/bold1763-windows.txt`, replayed by
`ttfont/bold_tests.rs`. ClearType (SPI_GETFONTSMOOTHINGTYPE 2, contrast
1200, orientation 1: RGB): DEFAULT_QUALITY draws as CLEARTYPE_QUALITY;
across, six samples a pixel, a subpixel taking the share of the six
samples of the pixel's width centred on it ('l' at -16: 2 4 6 | 5 3 1
sixths); up the page smoothed too; each channel blended with gamma 1.2
(every channel of smooth1756's seven colour pairs within 1); into a
32-bit DIB whose alpha is 0, 0x80 or 0xFF the same colours, the drawn
pixels' alpha left 0 (standard smoothing alike): no fall back to grey.
Selawik's ClearType pixels (`t`, `c`) and smooth1756's lfQuality 5 lines
kept as `ttfont/testdata/cleartype1766-windows.txt`, replayed by
`ttfont/subpixel_tests.rs` (#1766).

Run 51446012072 (2026-12-23, Server 2025 and 2022, branch `ci-1775`,
deleted): `fontink.exe FONTS cleartype1775` (#1775). Fifteen of OTW's
faces (Liberation Sans 400, 700 and italic, Liberation Serif and Mono,
DejaVu Sans 400 and 700, Sans Mono and Serif, Carlito 400 and 700,
Caladea, Gelasio, Inconsolata SemiExpanded, and Wine's Tahoma from
tahoma.ttf renamed "Tahomx" in its name table and added from memory, so
that Windows' own Tahoma is not drawn: GetFontData's size is the file's)
at -9 to -20 and 16, 'lHoemaWg1' and "AVATAR To office" by TextOutW,
black on white (and in three more colour pairs). DEFAULT_QUALITY draws
as CLEARTYPE_QUALITY in every face and size, and every one is ClearType,
also where `gasp` asks for neither smoothing nor grid-fitting
(Liberation at 9 to 17 pixels per em, Tahoma at 9 to 16); six samples a
pixel across with the same filter and gamma as Selawik's. Up the page
smoothed in the faces without programs (Tahoma) and where `gasp` has
GASP_SYMMETRIC_SMOOTHING (Carlito, Caladea, Gelasio, Inconsolata), not
in DejaVu and Liberation. DejaVu's programs run as ClearType runs them
(`tthint::Mode::ClearType`); Liberation's pixels are those of the
outline its programs fit for standard smoothing (why is open, #1203).
Server 2022 differs from 2025 only in DejaVu's glyphs. tahomabd.ttf at
700 drew as the regular face (not kept). Kept (lfQuality 5, -11, -13,
-14, -16, cropped to the ink) as `ttfont/testdata/cleartype1775-windows.txt`,
replayed by `ttfont/subpixel_hinted_tests.rs`.
