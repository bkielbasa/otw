---
program: raster1290.c
issues: [1290, 1394, 1395, 1415, 1425, 1427]
prints: "for System, MS Sans Serif, Courier, MS Serif, Fixedsys and Terminal at six charsets: the font the mapper gives, and per call (TextOutW, ExtTextOutW with ETO_IGNORELANGUAGE and ETO_GLYPH_INDEX, DrawTextW, TabbedTextOutW, the extents, GetCharWidth32W, GetGlyphIndicesW, GetCharacterPlacementW, the A calls) whether each character the font lacks is its default character or linked; which code points make GDI link a line; round map1394: the face the mapper gives each raster name at nineteen charsets, heights, weights, italic, output precisions and qualities; round out1415: the face each lfOutPrecision 0 to 10 gives raster, TrueType and vector names, GetObject's LOGFONT of an HFONT, the stock fonts', NONCLIENTMETRICS' and EnumFontFamiliesExW's LOGFONTs; round enum1427: EnumFontFamiliesExW, EnumFontFamiliesW and EnumFontsW callback by callback for 66 names and every family, and what the callback's return value does; round stock1425: each stock font's face, TEXTMETRIC and extents on a DC, and those of a font made of its own LOGFONT; round def1395: each raster face's default character at cells 8 to 58, TEXTMETRICA's and TEXTMETRICW's first, last, default and break characters, the widths and ink boxes of the default character, 0x95, 0x81 and 0x80"
kept_as:
  - crates/otw-win32-core/src/win32/gdi/testdata/raster1290-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/raster1290-chars-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/raster1290-scan-windows.txt
  - crates/otw-win32-core/src/win32/ttfont/testdata/map1394-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/out1415-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/enum1427-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/stock1425-windows.txt
  - crates/otw-win32-core/src/win32/gdi/testdata/def1395-windows.txt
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

## Round enum1427 (#1427)

`raster1290.exe enum1427`: runs 51149687386 and 51150451195 (the second
adds the other names OTW has a font for; 2026-12-22, Server 2025 and
2022), branch `ci-1427`, a copy of `raster1290.yml` with this step
alone. Server 2025's output, trimmed to the faces OTW has, is kept as
`gdi/testdata/enum1427-windows.txt` (replayed by
`gdi/enum_fonts_tests.rs`). Server 2022 has fewer families (no Segoe
Fluent Icons) and sets NTM_DSIG and NTM_TT_OPENTYPE on Segoe UI, which
2025's does not; the rest is the same.

- EnumFontFamiliesExW with a name at DEFAULT_CHARSET: each style the
  family has, in the order Regular, Bold, Bold Italic, Italic, once per
  charset the style's own fsCsb[0] gives (Arial's italics have no
  Arabic), in the order Western, Japanese, Hangul, Johab, GB2312, Big5,
  Hebrew, Arabic, Greek, Turkish, Baltic, Central European, Cyrillic,
  Thai, Vietnamese; Symbol for the symbol fonts. OEM_CHARSET is never
  among them; asked for, it is given to the styles of some fonts (Arial,
  Tahoma, Segoe UI, Consolas, Courier New) and not others (Calibri,
  Verdana, Georgia), not by fsCsb's OEM bit (Segoe UI and Calibri have
  the same 0x200001ff). At another charset each style that has it once.
- A TrueType face is enumerated at an em of 32 pixels: lfHeight its cell
  (Arial 36, Tahoma 39, Segoe UI 43), lfWidth its average width (Arial
  14, bold 15), the TEXTMETRIC that size's with tmCharSet the charset
  enumerated; ntmSizeEM, ntmCellHeight and ntmAvgWidth in design units.
  lfItalic and tmItalic 255. elfFullName the face's full name ("Arial
  Bold"; the regular's the family's, but Yu Gothic's "Yu Gothic
  Regular"), elfStyle its subfamily (Segoe UI Semibold's and Black's
  "Regular"), elfScript the charset's name ("Western", "OEM/DOS",
  "CHINESE_GB2312"). ntmFlags NTM_REGULAR, NTM_BOLD, NTM_ITALIC by the
  subfamily; a raster font's with NTM_NONNEGATIVE_AC.
- A raster font: each size of its files (MS Sans Serif 12, 13 x 5 to
  46 x 20; MS Serif 14; Small Fonts 12; Terminal 11 at OEM_CHARSET),
  font type 1, at its one charset. The vector fonts (Modern, Roman,
  Script): font type 0, OEM_CHARSET only.
- A FontSubstitutes name is enumerated under that name with its font's
  styles and full names (MS Shell Dlg: Microsoft Sans Serif; MS Shell
  Dlg 2: Tahoma; Helv: MS Sans Serif's sizes; Tms Rmn: MS Serif's).
  EnumFontFamiliesW and EnumFontsW of a family also give the charset
  substitutes (Arial CE, Arial CYR, Arabic Transparent...): not kept.
- EnumFontFamiliesW and EnumFontsW with a name: each style once at its
  first charset (a raster font each size); with NULL, each family once.
- An empty name to EnumFontFamiliesExW: every family, the raster fonts
  first (System, Terminal, Fixedsys, Courier, MS Serif, MS Sans Serif,
  Small Fonts), then Modern, Roman, Script, then the TrueType families;
  each once per charset it has (its first style that has it) at
  DEFAULT_CHARSET, once at another charset where a style has it.
- A callback returning 0 stops it and the call returns 0; otherwise the
  call returns the last callback's value (7, -1); 1 where no callback
  was made (a name no font has).

## Round stock1425 (#1425)

Run 51157194528 (2026-12-22, Server 2025 and 2022, the step
`raster1290.exe stock1425` alone on branch `ci-1425`; the two outputs
are the same line for line, and a memory DC's the screen DC's). Server
2025's kept as `gdi/testdata/stock1425-windows.txt`, replayed by
`gdi/out_precision_tests.rs`.

- What each stock font realizes to (GetTextFaceW; TEXTMETRICW height,
  ascent, descent, internal and external leading, average and maximum
  width; GetTextExtentPoint32W of "Hello, World" and "X"):
  OEM_FIXED_FONT Terminal 12 10 2 0 0 8 8, 96 and 8;
  ANSI_FIXED_FONT Courier 13 11 2 0 0 8 8, 96 and 8;
  ANSI_VAR_FONT MS Sans Serif 13 11 2 2 0 5 11, 58 and 7;
  SYSTEM_FONT and DEVICE_DEFAULT_FONT System 16 13 3 3 0 7 14 bold, 81
  and 9; SYSTEM_FIXED_FONT Fixedsys 15 12 3 3 0 8 8, 96 and 8;
  DEFAULT_GUI_FONT MS Shell Dlg 13 11 2 2 0 5 23, 58 and 7.
- ANSI_VAR_FONT's and ANSI_FIXED_FONT's LOGFONT says 12 high; they are
  the cell of 13, the smallest MS Sans Serif and Courier have (an
  lfHeight of -12 to 13 picks it: hfont1255.c).
- CreateFontIndirectW of a stock font's own LOGFONT (GetObjectW of the
  stock object) realizes to the same font as the stock object, every
  value the same.

## Round def1395 (#1395)

Run 51232253089 (2026-12-23, Server 2025 and 2022, the step
`raster1290.exe def1395` alone on branch `ci-1395`; the two outputs are
the same line for line). Server 2025's kept as
`gdi/testdata/def1395-windows.txt`, replayed by
`gdi/default_char_tests.rs`.

- TEXTMETRICA's first, last, default and break characters: MS Sans
  Serif 32 255 129 32 (bold too); System, Courier, MS Serif, Fixedsys
  and Small Fonts 32 255 128 32, but Courier's strike of 25 32 255 64 32;
  Terminal 0 255 96 0 (strikes 8 and 16 and their stretches), 1 254 32
  32 (12 and 24), 0 255 31 31 (18 and its stretches). TEXTMETRICW's are
  those bytes in code page 1252 (0x80 is 8364, 0x81 129) but the last,
  8482 (U+2122, 0x99's, the greatest character of the bytes) in every
  face, Terminal too.
- MS Sans Serif draws a character it lacks (TextOutW of U+03B1) with the
  pixels of its 0x95: GetCharWidth32W of U+03B1, U+2022 and U+0081 and
  GetCharWidthA of 0x81 and 0x95 are the default width, 3 at the cell of
  13, 4 at 16, 5 at 20, 6 at 24 and 25, 8 at 29 and 36, 11 at 37 and 46
  (its strikes), and the strike's stretched (6 at 26, 8 at 32, 9 at 39,
  10 at 40, 12 at 48 and 52, 16 at 58); bold a pixel more (GetCharWidthA
  a pixel more again, the overhang). Its ink box, from the origin (left
  top right bottom): 1 3 3 12 at 13, 1 3 3 13 at 16, 1 4 4 16 at 20, 1 5
  5 19 at 24, a 2 by 2 dot (2 18 4 20) at 25, 2 6 6 23 at 29, a dot at
  36 (3 26 6 29), 3 6 8 29 at 37, the strike's stretched with it; bold a
  column wider at the right. TextOutA of 0x81 (its
  tmDefaultChar) and of 0x8D, 0x8F, 0x90 and 0x9D draws nothing, the
  default width.
- The System font's default character (0x80) is 4 wide, ink 1 4 3 13;
  TextOutA draws it for 0x7F and every byte of 0x80-0x9F but the five
  undefined ones (which draw nothing) and 0x91 and 0x92. Its 32 and 48
  are the 16 stretched.
- MS Serif's and Small Fonts' cell of 11: the default character 2 wide,
  ink 1 3 2 10, their 0x95 3 (1 5 3 7). Courier's and Fixedsys' default
  character is the cell's width; Courier's at 25 is '@'.

## Rounds fix1455 and fix1455b (#1455, #1514)

Run 51237736581 (2026-12-23, `raster1290.exe fix1455`) and run
51239361712 (`raster1290.exe fix1455b`), each on Server 2025 and 2022
from a throwaway branch `ci-1455`; the two outputs of each are the same
line for line. Server 2025's kept as `gdi/testdata/fix1455-windows.txt`
and `gdi/testdata/fix1455b-windows.txt`, replayed by
`gdi/fixed_tests.rs` and `gdi/default_char_tests.rs`.

- EnumFontFamiliesExW gives Terminal (OEM_CHARSET) eleven strikes, in
  this order: 12 by 8, 6 by 4, 12 by 5, 8 by 6 (tmWeight 700), 12 by 7
  (ascent 9), 18 by 10, 16 by 12, 8 by 16, 8 by 8, 12 by 16 and 12 by 8
  again; none has internal leading or an overhang. Their digitized
  aspects are 96 96 but 48 160, 48 80, 72 192 and 72 96 for the last
  four, which no height alone selects, only a width. Courier's are 13,
  16, 20 (96 dpi), 16, 20 and 25 (120 dpi), ascents 11, 13, 16, 20;
  Fixedsys' one 15 by 8, ascent 12, internal leading 3.
- With no width Terminal's mapper gives the 6 by 4 at 1 to 7 (never
  stretched), the 8 by 6 at 8 to 11, the 12 by 8 at 12 to 15, the 16 by
  12 at 16 and 17 (and no height), the 18 by 10 at 18 to 23, then
  stretches of them as many times each way, at most 5 (24 the 12 twice,
  31 the 16 twice, 36 the 18 twice, 40 the 8 five times, 46 the 16
  three times, 53 the 18 three times, 60 the 12 five times, 100 the 18
  five times); a negative height the same as the positive one.
- Bold (lfWeight 700) is the strike emboldened as MS Sans Serif's: the
  average and greatest width a pixel more, tmOverhang 1, the extent of
  each character a pixel more and GetCharWidthA two; stretched, the
  widths the bold strike's stretched and a pixel more. Terminal's 8 by 6
  is the same regular and bold (700, overhang 0).
- Every byte of these faces has the strike's one width (GetCharWidthA of
  'A', 'i', 'W', 0x01, 0xB0, 0xDB, 0x80).
- TextOutA of Terminal's tmDefaultChar 31 draws nothing; a character it
  lacks (TextOutW of U+03B1) is drawn as a box where that is 31 (0 3 5 8
  in the 12 by 5, 0 1 7 9 in the 12 by 7, 1 4 9 12 in the 18 by 10), the
  grave accent where 96, nothing where 32. The 8 by 8, 8 by 16 and 12 by
  16 have the 12 by 8's characters, TEXTMETRICA 1 254 32 32.
