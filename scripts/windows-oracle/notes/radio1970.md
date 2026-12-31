---
program: radio1970.c
issues: [1970]
prints: "The visual style's radio button and check box as Qt's windowsvista style draws them (#1970): for BUTTON's ..."
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/radio1970-windows.txt
---

# radio1970: `radio1970.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `radio1970.c` (`cl /nologo /W3 radio1970.c uxtheme.lib user32.lib gdi32.lib`, comctl32 6 in its manifest; workflow `radio1970.yml`) | The visual style's radio button and check box as Qt's windowsvista style draws them (#1970): for BUTTON's BP_RADIOBUTTON and BP_CHECKBOX in states 1 to 8, what Qt asks before drawing (IsThemeBackgroundPartiallyTransparent, GetThemePartSize TS_TRUE and TS_DRAW, TMT_BORDERONLY, TMT_TRANSPARENTCOLOR, the origins of TMT_CAPTIONMARGINS, TMT_GLYPHTYPE, TMT_BORDERSIZE and TMT_TRANSPARENTCOLOR, TMT_GLYPHTYPE, TMT_BGTYPE, GetThemeBackgroundRegion) and the pixels DrawThemeBackgroundEx leaves in a 13x13 32-bit top-down DIB section cleared to 0 and in one filled with opaque 0xFFF0F0F0. Run 51662337627 (2026-12-24, Server 2025 and 2022: the same answers, other pixels). Both parts 13x13 every way, partly transparent; BORDERONLY, TRANSPARENTCOLOR and GLYPHTYPE `E_NOTFOUND` (0x80070490, the out values untouched), BGTYPE 0, every origin PO_NOTFOUND (4); the region a 13x13 complex region (9 rectangles for the radio button, 5 for the check box). Into the cleared buffer the parts come with real, premultiplied alpha (the radio button: 113 pixels 255, 24 left 0, 32 between; the check box 149, 4, 16), into the opaque one every pixel stays 255 | `crates/otw-win32-core/src/win32/testdata/radio1970-windows.txt` (Server 2025, the answers and the alpha counts; no pixel rows) |
