---
program: lvgroup1957.c
issues: [1957]
prints: "The list view's group header part (LVP_GROUPHEADER) drawn on white in each state, and LVP_LISTITEM's: pixels at its corners, edges and centre (#1957)"
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/lvgroup1957-2022-windows.txt
---

# lvgroup1957: `lvgroup1957.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `lvgroup1957.c` (`cl /MT lvgroup1957.c uxtheme.lib user32.lib gdi32.lib`), 32- and 64-bit, run by `lvgroup1957.yml` on a branch of its own | The list view's group header (LVP_GROUPHEADER, part 6) in states 1..16, then LVP_LISTITEM (part 1) in states 1..6, each drawn by DrawThemeBackground on white into a 32-bit DIB 120 x 17 (Total Commander's row; it draws its file panels' cursor as part 6, state 12): the result, IsThemePartDefined, and the pixels at the corners, one in from them, the edges' middles, two in from the top and left edges and the centre. Run 51646767007 (2026-12-24): x86 and x64 the same; Server 2022 fills the hot states pale blue (e5f3ff), the selected ones deeper (cde8ff, cce8ff), frames the selected-hot ones (12, 14) in 99d1ff and draws 13 grey (d9d9d9); Server 2025 rounds the corners and frames 11, 15, 16 in 0078d4 and 12, 14 in black. OTW follows Server 2022's (kept, replayed by `uxtheme::tests`) | `crates/otw-win32-core/src/win32/testdata/lvgroup1957-2022-windows.txt` |
