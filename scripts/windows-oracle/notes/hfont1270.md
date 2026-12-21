---
program: hfont1270.c
issues: [1270]
prints: "for MS Sans Serif, System and Courier in MM_TEXT and six modes that scale without turning: the extents, per-character extents and widths and the device ink of TextOutW of wide strings mixing ASCII with characters the raster font lacks"
kept_as:
  - crates/otw-win32-core/src/win32/gdi/testdata/hfont1270-windows.txt
---

# hfont1270: `hfont1270.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `hfont1270.c` | For MS Sans Serif, System and Courier: in MM_TEXT at nineteen heights (those the scaled modes make on the device too), and in isotropic modes of 2, 3, 1/2 and 2/3, MM_LOMETRIC and a world transform scaling by 2 at lfHeight 0, -11, -16 and 13: for "Ab cd" and wide strings mixing ASCII with Greek, Cyrillic, CJK and symbols (and of those alone), TEXTMETRIC's height and ascent, GetTextExtentPoint32W, GetTextExtentExPointW's extents, GetCharWidth32W of each code unit and the device box of the ink of TextOutW at the logical origin, device (400, 400) (#1270) | `crates/otw-win32-core/src/win32/gdi/testdata/hfont1270-windows.txt` (replayed by `gdi/mixed_scaled_tests.rs`) |

Run 50887471432 (2026-12-21, Windows Server 2025 and 2022, a workflow
with this step alone on branch `ci-1270`, 96 dpi); the two outputs are
the same line for line, Server 2025's is kept.

- Windows links CJK and symbols in these raster fonts to a TrueType
  font, and draws Greek and Cyrillic as the raster font's default
  character (4 pixels wide in MS Sans Serif's cell of 16);
  GetCharWidth32W gives the default character's width for every one of
  them, linked or not.
- On a scaled DC the linked run scales with the mode: its ink is within
  a few pixels of MM_TEXT's at the device height (MS Sans Serif with no
  height doubled: "Ab 漢字 cd" inks 400 401 467 414, as MM_TEXT), and the
  extents are logical (34 of MM_TEXT's 68). The linked font is not quite
  the size MM_TEXT links at the device height (its extent scaled to the
  device is 0.87 to 1.6 times MM_TEXT's, most near 1; furthest at the
  small device heights of 1/2, where MM_TEXT's own linked run at
  lfHeight -6 and 7 is narrower than at -5 or 9), so OTW pins the rule, not
  Windows' numbers: the line is MM_TEXT's at the device height, scaled
  back.
- Where nothing is linked (Greek, Cyrillic, ASCII) the extent is
  MM_TEXT's at the device height scaled back, within a unit (#1255).
