---
program: raster1290.c
issues: [1290, 1394, 1415]
prints: "for System, MS Sans Serif, Courier, MS Serif, Fixedsys and Terminal at six charsets: the font the mapper gives, and per call (TextOutW, ExtTextOutW with ETO_IGNORELANGUAGE and ETO_GLYPH_INDEX, DrawTextW, TabbedTextOutW, the extents, GetCharWidth32W, GetGlyphIndicesW, GetCharacterPlacementW, the A calls) whether each character the font lacks is its default character or linked; which code points make GDI link a line; round map1394: the face the mapper gives each raster name at nineteen charsets, heights, weights, italic, output precisions and qualities; round out1415: the face each lfOutPrecision 0 to 10 gives raster, TrueType and vector names, GetObject's LOGFONT of an HFONT, the stock fonts', NONCLIENTMETRICS' and EnumFontFamiliesExW's LOGFONTs"
kept_as:
  - crates/otw-win32-core/src/win32/gdi/testdata/raster1290-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/raster1290-chars-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/raster1290-scan-windows.txt
  - crates/otw-win32-core/src/win32/ttfont/testdata/map1394-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/out1415-windows.txt
---

# raster1290: `raster1290.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `raster1290.c` | For System, MS Sans Serif, Courier, MS Serif, Fixedsys and Terminal asked for at ANSI, DEFAULT, GREEK, RUSSIAN, EASTEUROPE and OEM charsets and lfHeight 0 and -11: GetTextFaceW, TEXTMETRICW's charset, first, last, default and break characters, GetTextCharsetInfo; then for 18 wide strings (Latin, Latin-1, Greek, Cyrillic, CJK, U+2022 and U+20AC, U+2605 and U+2192, U+FFFD, and mixes) the extents, GetCharWidth32W, GetGlyphIndicesW (GGI_MARK_NONEXISTING_GLYPHS), GetCharacterPlacementW, and per code unit what TextOutW, ExtTextOutW (plain, ETO_IGNORELANGUAGE, ETO_GLYPH_INDEX), DrawTextW and TabbedTextOutW draw (the default character, an antialiased glyph, other pixels, nothing); the same of TextOutA of bytes above 0x7F. `chars`: 72 sample code points alone and after an alpha. `scan`: every code point after an alpha, whether the alpha stays the default character (#1290) | `gdi/testdata/raster1290-windows.txt` (the raster fonts' blocks; the blocks the mapper gives Arial keep their `font` line), `raster1290-chars-windows.txt`, `raster1290-scan-windows.txt` (replayed by `gdi/mixed/links_tests.rs`) |

Runs 51070809830 (the strings), 51071462571 (`chars`) and 51071833975
(`scan`, all three rounds; 2026-12-22, Windows Server 2025 and 2022,
96 dpi, ACP 1252, OEMCP 437), a workflow with this step alone
(`raster1290.yml`) on branch `ci-1290`. Server 2025's output is kept;
2022's is the same but for the antialiasing of the TrueType fonts (the
cells' hashes) and a few code points the two link differently (2022
links U+2150 to U+2153 and U+2427 to U+2429, 2025 does not).

- The mapper gives the raster font at ANSI_CHARSET and DEFAULT_CHARSET
  (Terminal at DEFAULT_CHARSET and OEM_CHARSET); at any other charset
  it gives Arial (tmCharSet the asked one, TMPF_TRUETYPE, tmDefaultChar
  31). Followed since #1394 (round map1394 below).
- tmDefaultChar (W): MS Sans Serif 0x81, System, Courier, MS Serif and
  Fixedsys U+20AC (their byte 0x80, which they draw as the default
  character), Terminal 96. MS Sans Serif's default character has the
  pixels of its 0x95; its advance 4 in the cell of 16 and 3 in 13.
- TextOutW, ExtTextOutW and the extents map a wide string through
  Windows-1252 (Terminal too). A line links (every character the font
  lacks drawn from linked TrueType fonts, Greek and Cyrillic too) when
  one of its code points is of the `scan` runs (CJK, arrows, most
  symbols, complex scripts, every supplementary code point, the C0 and
  C1 controls but form feed, and U+2020 and U+2021, though the font has
  them); otherwise each character it lacks is its default character.
  "Ab αβγ cd" in MS Sans Serif's cell of 16: 9 8 3 4 4 4 3 7 8 (alpha,
  beta, gamma the default character); "Ab α 漢 cd": the alpha 9, linked.
  Not Latin Extended, Greek, Cyrillic, U+FFFD, the private use area.
  Terminal never links.
- ETO_IGNORELANGUAGE never links; ETO_GLYPH_INDEX of GetGlyphIndicesW's
  0xFFFF draws the default character (the same pixels as
  ETO_IGNORELANGUAGE).
- DrawTextW and TabbedTextOutW link every character the font lacks,
  whatever the line ("Ab αβγ cd" in MS Sans Serif: 63 for TextOutW's
  50), but in Terminal.
- GetCharWidth32W of any character the font lacks is the default
  character's width, linked or not; of a character of Windows-1252 its
  byte's (U+2022 0x95's).
- GetGlyphIndicesW: the byte, 0xFFFF for a character the font lacks
  (U+20AC in System 128, though it is the default character).
  GetCharacterPlacementW: such a character is glyph 32 with no width,
  linked or not, and so is the default character's own byte in System
  (U+20AC: 32, 0).
- The A calls draw the bytes in the font as they are (bytes of
  Windows-1253 or 1251 are Windows-1252's characters).

## Round map1394 (#1394)

Run 51097611059 (2026-12-22, Server 2025 and 2022, the step
`raster1290.exe map1394` alone on branch `ci-1394`); Server 2025's
output kept as `ttfont/testdata/map1394-windows.txt`, replayed by
`ttfont/raster_charset_tests.rs`. Server 2022's is the same but at
THAI_CHARSET, where a name no font has is Gulim there and Leelawadee UI
on 2025.

- The mapper gives a raster font only at ANSI_CHARSET and
  DEFAULT_CHARSET, and MAC_CHARSET too for MS Sans Serif, System and
  Small Fonts (not Courier, MS Serif, Fixedsys, Helv, Tms Rmn); Terminal
  at DEFAULT_CHARSET and OEM_CHARSET alone (at ANSI_CHARSET it is
  Arial). Helv and Tms Rmn answer GetTextFace with their own names.
- At any other charset the name is a name no font has: every line is
  the same as "No Such Face"'s at that charset, height, weight, italic,
  precision and quality (face, tmCharSet, tmPitchAndFamily,
  tmDefaultChar, the sizes, GetTextCharsetInfo): Arial at the European
  charsets and OEM_CHARSET, Wingdings at SYMBOL_CHARSET, MS PGothic,
  Gulim, SimSun, PMingLiU at the Asian ones. But Tms Rmn: Times New
  Roman where that is Arial (MAC_CHARSET, the European charsets,
  OEM_CHARSET), Segoe UI Variable Small at THAI_CHARSET; MS Serif, also
  a serif face, is Arial there. At MAC_CHARSET the TrueType font's
  tmCharSet is 0.
- Height (0, -11, -13, -16), bold, italic, the quality and the output
  precisions OUT_RASTER_PRECIS, OUT_TT_PRECIS and OUT_DEVICE_PRECIS do
  not change which; OUT_TT_ONLY_PRECIS makes every raster name Arial (Tms Rmn Times New Roman),
  at the five charsets tried (followed since #1415, round out1415 below).

## Round out1415 (#1415)

Run 51117862291 (2026-12-22, Server 2025 and 2022, the step
`raster1290.exe out1415` alone on branch `ci-1415`; the two outputs
are the same line for line). Server 2025's kept as
`gdi/testdata/out1415-windows.txt`, replayed by
`gdi/out_precision_tests.rs`.

- lfOutPrecision 0 to 6, 8 and 9 (and 11, 255) change nothing.
  OUT_TT_ONLY_PRECIS (7): every raster name (at every charset, Terminal
  at DEFAULT_CHARSET too) and the vector fonts (Modern, Roman, Script at
  DEFAULT_CHARSET) are a name no font has: Arial at ANSI, DEFAULT and
  EASTEUROPE_CHARSET; Tms Rmn Arial where it is itself without it,
  Times New Roman at EASTEUROPE_CHARSET as before. A TrueType name
  (Arial, Times New Roman, Courier New, Tahoma, MS Shell Dlg) is itself.
  OUT_PS_ONLY_PRECIS (10): on a screen DC every name is the System font
  itself (tmHeight 16, ascent 13, internal leading 3, average 7, max 14,
  weight 700, tmCharSet 0, tmPitchAndFamily 33) whatever the height,
  weight and charset asked.
- GetObjectW (92 bytes) and GetObjectA (60) give back every field as it
  was given: lfOrientation apart from lfEscapement, lfOutPrecision,
  lfClipPrecision, lfQuality and lfPitchAndFamily, values no constant
  has (precision 11 and 255, clip 0xFF, quality 255) and lfItalic 2,
  lfUnderline 255, lfStrikeOut 7 as they are (OTW gives those as 1).
- The stock fonts: OEM_FIXED_FONT Terminal 12 x 8 OEM_CHARSET, out 1,
  clip 2, quality 2, pitch and family 49; ANSI_FIXED_FONT Courier
  12 x 9, out 0, clip 2, quality 2, 1; ANSI_VAR_FONT MS Sans Serif
  12 x 9, 0 2 2 2; SYSTEM_FONT and DEVICE_DEFAULT_FONT System 16 x 7
  bold, 1 2 2 34; SYSTEM_FIXED_FONT Fixedsys 15 x 8, 1 2 2 49;
  DEFAULT_GUI_FONT MS Shell Dlg -11, every byte field 0.
- SPI_GETNONCLIENTMETRICS' five fonts and SPI_GETICONTITLELOGFONT:
  Segoe UI -12, DEFAULT_CHARSET, out 0, clip 0, CLEARTYPE_QUALITY,
  pitch and family 0.
- EnumFontFamiliesExW's LOGFONT: OUT_STROKE_PRECIS (3) for a TrueType
  and a vector font, OUT_STRING_PRECIS (1) for a raster one,
  CLIP_STROKE_PRECIS, DRAFT_QUALITY.
