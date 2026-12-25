---
program: lvins2004.c
issues: [2004]
prints: "the state LVM_INSERTITEM gives an item inserted with LVIF_STATE (LVIS_SELECTED | LVIS_CUT, and LVIS_FOCUSED) for stateMasks 0, all, single bits and garbage; the LVN_ITEMCHANGING, LVN_ITEMCHANGED and LVN_INSERTITEM sent; then the same state through LVM_SETITEM"
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/lvins2004-windows.txt
---

# lvins2004: `lvins2004.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `lvins2004.c` (`cl /nologo /W3 /MT lvins2004.c user32.lib gdi32.lib comctl32.lib`, a comctl32 6 manifest dependency; run by `lvins2004.yml` on branch `ci-2004`, `windows-2025` and `windows-2022`, x64) | `round N: state S`, ` stateMask M insert:` with the notifications (`ITEMCHANGING`, `ITEMCHANGED`, `INSERTITEM` item, new, old, changed), `  after insert: selected N focused F states ...`, then ` stateMask M LVM_SETITEM on item 1:` and `  after set: ...` | `crates/otw-win32-comctl/src/win32/testdata/lvins2004-windows.txt` (Server 2022; Server 2025 printed the same), replayed by `comctl32/tests/list_insert_state.rs` |

Run 51740175759 (2026-12-25). What it showed (the tests pin the inserts):

- LVM_INSERTITEM reads no stateMask: the state is kept whole (LVIS_CUT
  too) with a stateMask of 0, all bits, a single other bit or garbage
  (0xcccccccc, 0x12345678). 7-Zip File Manager inserts its selected
  files from an LVITEMW it never cleared (#2004).
- An item inserted selected or focused is made so as LVM_SETITEMSTATE
  makes it, before LVN_INSERTITEM: LVN_ITEMCHANGING and LVN_ITEMCHANGED
  with uNewState of the selected and focused bits alone; a second
  focused item takes the focus from the first in between ("ITEMCHANGING
  item 0 new 0000 old 0001").
- LVM_SETITEM uses stateMask; with one that changes nothing it sends
  LVN_ITEMCHANGING but no LVN_ITEMCHANGED (not pinned).
