---
program: dtell1496.c
issues: [1496, 1497]
prints: "DrawTextW and DrawTextA with DT_END_ELLIPSIS, DT_PATH_ELLIPSIS and DT_WORD_ELLIPSIS and DT_MODIFYSTRING: the string left in the buffer, the return, the rectangle and the ink, for 15 strings at 12 widths and 13 flag sets in Tahoma, Segoe UI and MS Sans Serif; and where DT_EXPANDTABS and DT_TABSTOP put tabs (#1496, #1497)"
kept_as:
  - crates/otw-win32-core/src/win32/gdi/testdata/dtell1496-windows.txt
---

# dtell1496: `dtell1496.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `dtell1496.c` (`cl /nologo /W3 /MT dtell1496.c gdi32.lib user32.lib`, x64; a workflow of its own on the throwaway branch `ci-1496`, Server 2025 and Server 2022 in a matrix, like `ext1405.yml`) | `font`, `str`, `dt`, `dta` and `tab` lines, described at the top of the source | `crates/otw-win32-core/src/win32/gdi/testdata/dtell1496-windows.txt` (Server 2025's lines, the `dt` lines without their ink), replayed by `gdi::ellipsis_tests` |

Run 51215738741 (2026-12-23), Server 2025 and Server 2022: the same but
for Segoe UI's widths (the font differs between the two).

What it showed:

- DT_END_ELLIPSIS: a line wider than the rectangle is the longest start
  that fits with "..." after it, at least one character ("W" in 5 is
  "W...", wider than "W"). The fit is measured as drawn: prefixes hidden
  ("&File &..."), tabs expanded under DT_EXPANDTABS.
- DT_WORD_ELLIPSIS: on a line of its own exactly DT_END_ELLIPSIS (cut
  inside a word); it differs only with DT_WORDBREAK.
- DT_PATH_ELLIPSIS: '\' or ':' parts a path ('/' does not; with
  neither, no change at any width; "Name:\tValue here" is "...:\tValue
  here"). The part after the last backslash stays, the
  start before it is the longest that fits with "..." (down to none:
  "...\file name.txt"). A path ending in '\', or "a\b" (whose "...\b" is
  wider), is never changed.
- Over several lines (no DT_SINGLELINE) DT_END_ELLIPSIS and
  DT_PATH_ELLIPSIS cut only the last line, and DT_MODIFYSTRING writes
  only it, at its place in the buffer, then a NUL
  ("First line here\nSec..."; with DT_WORDBREAK "Hello World" in 5 is
  "Hello W...": its last line "World" cut to "W..."). DT_WORD_ELLIPSIS
  cuts every line, and the string is the first's ("F..."). DT_CALCRECT's
  rectangle is the cut text's width. A raster font's tmOverhang is not
  counted in the fit (MS Sans Serif bold italic, overhang 7: "He..." in
  29). DrawTextA writes no further than the string was long ("a\b" cut
  to "a..." leaves "a..", no NUL).
- A tab not expanded, and a line feed on one line, take no room in MS
  Sans Serif.
- DT_RIGHT and DT_CENTER place the cut line by its own width.
- Tabs (#1497): DT_EXPANDTABS stops at multiples of 8 times
  tmAveCharWidth from the line's left, a tab at a stop going on to the
  next; DT_TABSTOP's count in bits 8-15 (0 is 8) replaces the 8, and
  those bits are then no flags (DT_TABSTOP | 4 << 8 is no DT_CALCRECT).
  DT_TABSTOP without DT_EXPANDTABS expands nothing.
- Width 0 with DT_WORDBREAK returns 1 and draws nothing; an empty string
  over several lines returns 1 (DT_CALCRECT: an empty rectangle).

Replayed: 16,561 of 16,740 lines on one line, 4,913 of 6,480 with
DT_WORDBREAK, all 416 `tab` lines; the rest is #1505.
