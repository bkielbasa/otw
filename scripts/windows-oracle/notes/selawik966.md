---
program: selawik966.py
issues: [966]
prints: "fonts/selawk.ttf, a font without instructions, at the heights where OTW's boxes were a pixel off (cells of 16 ..."
kept_as:
  - crates/otw-win32-core/src/win32/ttfont/testdata/selawik966-windows.txt
---

# selawik966: `selawik966.py`

| Program | Prints | Kept as |
| --- | --- | --- |
| `selawik966.py` (Python, ctypes; no build) | `fonts/selawk.ttf`, a font without instructions, at the heights where OTW's boxes were a pixel off (cells of 16 and 20, ems of 24, 10, 12 and 9) in lfQuality 3 and 4: TEXTMETRIC, GGO_METRICS, GGO_NATIVE and GGO_BITMAP of U+0021..U+007E (#966). What it showed: the outline is drawn at the em rounded to a whole pixel (12 for the cell of 16, whose widths are at 12.03), each point to the nearest 64th, halves up, a composite's components each scaled on their own before their transform and offset (a mirrored `)` is not `(`'s points mirrored and then rounded); lfQuality 4 gives the same outlines | `crates/otw-win32-core/src/win32/ttfont/testdata/selawik966-windows.txt` (the `font`, `m`, `b` lines and lfQuality 3's `o` lines in 64ths), compared by `ttfont/ink_tests.rs` |
