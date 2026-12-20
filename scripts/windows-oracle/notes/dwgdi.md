---
program: dwgdi.cpp
issues: [905]
prints: "the advances DirectWrite's GDI-compatible measuring gives the same fonts (#905) ..."
kept_as:
  - crates/otw-win32-dwrite/src/win32/dwrite/testdata/dwgdi-windows.txt
---

# dwgdi: `dwgdi.cpp`

| Program | Prints | Kept as |
| --- | --- | --- |
| `dwgdi.cpp` | the advances DirectWrite's GDI-compatible measuring gives the same fonts (#905): IDWriteFontFace::GetGdiCompatibleGlyphMetrics of ASCII for 17 font files at 31 sizes (whole, 10.5, 12.4, 12.5, 12.6, and 1.25, 1.5 and 2 pixels per DIP), GDI_CLASSIC and GDI_NATURAL, with GetGdiCompatibleMetrics and, at 16, the side bearings. What it showed: GDI_CLASSIC's advance is GDI's width (the one the font's instructions leave, `fontadv.c`) at the whole number of pixels per em nearest the size (12.5: 13), given back in design units of that whole size (so not whole pixels at a size that is not whole): all 50065 values; GDI_NATURAL's is GDI's CLEARTYPE_NATURAL_QUALITY width the same way (`fontink.c`'s `n` lines; all but Selawik's, a font without instructions, where 130 differ) | `crates/otw-win32-dwrite/src/win32/dwrite/testdata/dwgdi-windows.txt` (the `font`, `size` and `c` lines), compared by `dwrite::tests::gdi_classic_advances_are_windows` |
