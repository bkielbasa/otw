---
program: textanalyzer.cpp labels890.c
issues: [834]
prints: "AnalyzeBidi's explicit and resolved levels for 716 texts in both paragraph directions (#834): LRO, the ..."
kept_as:
  - crates/otw-win32-dwrite/src/win32/dwrite/testdata/analyzebidi-windows.txt
---

# textanalyzer-834: `textanalyzer.cpp`, `labels890.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `textanalyzer.cpp`, its `bidi834` part | AnalyzeBidi's explicit and resolved levels for 716 texts in both paragraph directions (#834): LRO, the isolates (matched, unmatched, holding the other direction), unmatched PDFs, embeddings to and past the depth limit, a bracket pair with every kind of text before, inside and after it (across embeddings, nested, crossing, 15 to 600 deep, the canonical equivalents), and 15 parts of a text given with a position, with what the source is asked | `crates/otw-win32-dwrite/src/win32/dwrite/testdata/analyzebidi-windows.txt` (condensed; replayed by the analyzer's tests) |

Runs 50468562487, 50469340782 and 50469593390 (2026-12-19, Windows Server
2025 10.0.26100.34034, a trimmed copy of this workflow on branch `ci-834`:
`cl /nologo /EHsc textanalyzer.cpp dwrite.lib`, and `cl /nologo /W3
labels890.c user32.lib gdi32.lib comctl32.lib` with and without
`/DLABELS_V6`, run with the full path of `fonts\DejaVuSans.ttf`): #834
and #890. AnalyzeBidi (each run added texts; the third has all 716):
DirectWrite's bidi is Unicode's of before the isolates. LRI, RLI, FSI and
PDI are left out as the embedding codes are and take the level before
them; the deepest embedding is 61; brackets pair across the embeddings
between them, however deep, the embedded text counting as strong text of
its embedding's direction, and a pair takes the other direction when
strong text of it is inside and before or after the pair, or on both
sides of a pair with none inside (Arabic digits strong, European ones
not); U+2329/232A do not pair with U+3008/3009; a part of a text is
resolved alone, the source asked GetParagraphReadingDirection,
GetTextAtPosition and GetLocaleName and never GetTextBeforePosition. The
labels (the second and third run printed the same): the tabbed functions
are DrawText's line in A and W (128 returned, 127 of ink; TextOut's is
136 and 135), their default tabs eight letter averages apart (80, where
8 x tmAveCharWidth is 64), a single stop repeating, several followed by
the default ones, a negative stop where the piece ends. SS_SIMPLE is
TextOut's line with the "&" drawn in version 6 and, with SS_NOPREFIX, in
version 5, which without it draws DrawText's line with the prefix
underlined. A rebar band's label in version 5 is TextOut's line in
WM_SETFONT's font with the "&" drawn and the header its extent and 13
(8 without a gripper); in version 6 DrawText's line in the theme's font
(Segoe UI 9, not WM_SETFONT's) with the prefix underlined. Menu bar and
popup items are DrawText's lines (a bar item DT_CALCRECT and 14; a popup
item's width DT_CALCRECT and 98 in DejaVu Sans 16, 92 in Segoe UI 9, the
text from column 35). A version 5 list-mode label is TextOut's line cut
with "..." to DT_CALCRECT's width (the label rectangle is that and 12),
one character kept at least, in a column however wide; version 6 draws
DrawText's line whole; a small-icon item's is DrawText's in both.
