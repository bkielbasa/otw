---
program: edit884.c
issues: [884, 964, 965]
prints: "where an edit control puts its characters (#884): EM_POSFROMCHAR, EM_CHARFROMPOS along the line, GetCaretPos ..."
kept_as:
  - crates/otw-win32-dwrite/src/win32/usp10/testdata/edit884-windows.txt
---

# edit884: `edit884.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `edit884.c` | where an edit control puts its characters (#884): EM_POSFROMCHAR, EM_CHARFROMPOS along the line, GetCaretPos with the selection at each place and the selection's highlighted columns, for single-line (with and without WS_BORDER, ES_CENTER, ES_RIGHT, 90 wide), and multiline edits in DejaVu Sans at 16, 11 and 24 with five texts (kerned, unkerned, ligatures, a combining mark), beside GetTextExtentPoint32W, DT_CALCRECT and ScriptStringCPtoX of the same text. What it showed: the edit's places are Uniscribe's (ScriptStringCPtoX's trailing edge of the character before, from the formatting rectangle's left: "AVATAR To office" 0 10 20 30 38 ... 119 where the extents are 0 11 22 33 42 ... 127), a ligature's characters each a share of it, a combining mark with no place of its own; EM_CHARFROMPOS is ScriptStringXtoCP's; ES_CENTER and ES_RIGHT place the kerned width; the highlight runs from the first character's leading edge to the last one's trailing edge and a pixel on; a single-line edit's caret stays 3 inside the rectangle's right edge; "Ty." is 2 narrower in the edit and by DT_CALCRECT than by ScriptStringAnalyse (#964); the 90 wide edit scrolls its caret to two thirds of the rectangle (#965). Its `ink` and `drawn` lines caught the border and say nothing | `crates/otw-win32-dwrite/src/win32/usp10/testdata/edit884-windows.txt` (all but the `ext`, `calc`, `ssak`, `ink` and `drawn` lines), replayed by `usp10::edit_tests::an_edits_text_is_placed_as_uniscribe_places_it` |
