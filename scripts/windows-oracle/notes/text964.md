---
program: text964.c fontink.c dwgdi.cpp
issues: [964, 965, 983, 966, 967]
prints: "what DrawText and an edit control do with a line that plain ScriptStringAnalyse does not (#964), and how a ..."
kept_as:
  - crates/otw-win32-dwrite/src/win32/usp10/testdata/text964-windows.txt
---

# text964: `text964.c`, `fontink.c`, `dwgdi.cpp`

| Program | Prints | Kept as |
| --- | --- | --- |
| `text964.c` | what DrawText and an edit control do with a line that plain ScriptStringAnalyse does not (#964), and how a single-line edit scrolls sideways and a multiline one wraps (#965), DejaVu Sans at 16: ScriptItemize's items of 33 short texts with punctuation after letters, with no SCRIPT_CONTROL and with fMergeNeutralItems, ScriptStringCPtoX after ScriptStringAnalyse with 21 sets of flags and SCRIPT_CONTROL bits, DT_CALCRECT, GetCharacterPlacementW(GCP_USEKERNING) and an edit's places of the same; single-line edits 24 to 200 wide (with and without a border, ES_RIGHT, ES_CENTER) with the selection moved along with EM_SETSEL each way and to and fro: where the text starts and the caret; multiline edits 40 to 319 wide: their lines. What it showed: without SCRIPT_CONTROL a full stop or other punctuation after a letter is an item of its own ("Ty." `[0 Latin] [2]`) and is not kerned to it; DrawText's and the edit's lines are ScriptStringAnalyse's with fMergeNeutralItems, which makes a left-to-right line one item ("Ty." 19 wide, 21 without; U+2019 stays apart either way, #983), and no other flag or bit changes it; a single-line edit scrolls a caret past its rectangle's right edge to three quarters of the rectangle's width from the client area's left and one past its left edge to a quarter, never further than the text's end at the right edge; a multiline edit wraps by the kerned widths | `crates/otw-win32-dwrite/src/win32/usp10/testdata/text964-windows.txt`, replayed by `usp10::edit_tests::drawtext_shapes_its_line_with_neutrals_merged`, `a_single_line_edit_scrolls_sideways_as_windows_does_*` (five parts) and `a_multiline_edit_wraps_its_kerned_lines_as_windows_does` |

Runs 50497184524 and 50496470681 (2026-12-19, Windows Server 2025 and 2022,
a trimmed copy of this workflow on branch `ci-964`): `text964.c` (#964,
#965), and `fontink.exe FONTS cleartype` with `dwgdi.exe FONTS boxes`
(#966, #967: GGO_NATIVE in CLEARTYPE_QUALITY is lfQuality 3's for all
846 outlines; DirectWrite's GDI-compatible side bearings at every size,
in sixths of a pixel across). Server 2025's `box` lines are kept in
`crates/otw-win32-dwrite/src/win32/dwrite/testdata/dwgdi-boxes-windows.txt`
and replayed by `dwrite::face_tests::gdi_boxes_are_windows` (#967): across,
the unfitted outline at the whole em in 64ths, from the first sixth
whose middle is at or right of its left edge to one past the last
whose middle is at or left of its right edge; down, GDI's black-and-white
rows from the typographic ascent, and a descent of what ascent and
descent together round to less the ascent (16.16 scale rounded, each
product cut down to a 64th). Fonts that fit x (DejaVu, Liberation) are
fitted across by a ClearType rule OTW does not have.
