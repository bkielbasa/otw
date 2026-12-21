---
program: hfont1252.c
issues: [1252]
prints: "The face GetTextFace answers and TEXTMETRIC at lfHeight 0, -11, -16 and 13 for no name and a name no font has with twelve lfPitchAndFamily values and nineteen charsets, and for MS Shell Dlg and the vector fonts with each charset"
kept_as:
  - crates/otw-win32-core/src/win32/ttfont/testdata/hfont1252-windows.txt
---

# hfont1252: `hfont1252.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `hfont1252.c` | GetTextFace and GetTextMetrics (with tmCharSet) for an empty face name and "No Such Font 1252" with lfPitchAndFamily 0, FF_ROMAN, FF_SWISS, FF_MODERN, FF_SCRIPT, FF_DECORATIVE, FIXED_PITCH, VARIABLE_PITCH and four mixes, with each of nineteen charsets, at lfHeight 0, -11, -16 and 13; then MS Shell Dlg, Modern, Roman and Script with each charset. Only Windows' own fonts (#1252) | `crates/otw-win32-core/src/win32/ttfont/testdata/hfont1252-windows.txt` (replayed by `ttfont/mapping_tests.rs`) |

Run 50870800072 (2026-12-21, Windows Server 2025 and 2022, a workflow
with this step alone on branch `ci-1252`, 96 dpi). Server 2025's output
is kept; 2022's differs in 95 of the 532 cases (380 of the 2128 lines,
each case at four heights), all of them fonts one version has and the
other not (below).

- No name and a name no font has are the same in every case, and the
  face does not depend on the height. All are TrueType.
- At ANSI and DEFAULT_CHARSET: Arial; Times New Roman for FF_ROMAN
  (with or without VARIABLE_PITCH); Courier New for FIXED_PITCH (with
  any family; Server 2022 gives Consolas for FIXED_PITCH | FF_ROMAN)
  and for FF_MODERN with no pitch; FF_MODERN with VARIABLE_PITCH is
  Arial. FF_SWISS, FF_SCRIPT and FF_DECORATIVE are Arial.
- Other Latin charsets (MAC, GREEK, TURKISH, VIETNAMESE, HEBREW, ARABIC,
  BALTIC, RUSSIAN, EASTEUROPE, OEM) the same, but FF_MODERN with
  VARIABLE_PITCH is Courier New and FF_SCRIPT / FF_DECORATIVE pick
  Segoe Script, Gabriola, Ebrima, Ink Free, Script or Impact (by
  charset and version). Server 2022 gives Consolas for FIXED_PITCH at
  most of them.
- SYMBOL_CHARSET: Wingdings; Symbol for FF_ROMAN; Webdings for
  FIXED_PITCH with no family or FF_ROMAN (Symbol on Server 2022).
- SHIFTJIS, HANGUL, GB2312, CHINESEBIG5: MS PGothic, Gulim, SimSun,
  PMingLiU, and MS Gothic, GulimChe, NSimSun, MingLiU for a fixed
  pitch or FF_MODERN with no pitch; FF_ROMAN is PMingLiU at all four,
  FIXED_PITCH | FF_ROMAN NSimSun (GulimChe on Server 2022).
- JOHAB and THAI: Nirmala UI Semilight, Segoe UI Variable Small Light,
  Leelawadee UI, MingLiU on 2025; Gulim, Nirmala UI Semilight, SimSun on
  2022.
- MS Shell Dlg is itself (GetTextFace "MS Shell Dlg") at every charset,
  Microsoft Sans Serif's metrics, TrueType: 20 high at 0 and -16, 13 at
  -11 and 13.
- The vector fonts Modern, Roman and Script are themselves (TMPF_VECTOR,
  tmCharSet OEM_CHARSET) only at DEFAULT_CHARSET and OEM_CHARSET; at
  ANSI and the other charsets they are mapped as a name no font has
  (Arial, Wingdings at SYMBOL_CHARSET, the Asian fonts).
