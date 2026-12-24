---
program: lbkeys1957.c
issues: [1957]
prints: "What the keys do to a list box of several selected (caret, selection, top item, notifications) and the states its owner-drawn items are drawn with (#1957)"
kept_as:
  - crates/otw-win32-core/src/win32/controls/testdata/lbkeys1957-windows.txt
---

# lbkeys1957: `lbkeys1957.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `lbkeys1957.c` (`cl /MT lbkeys1957.c user32.lib gdi32.lib`), 32- and 64-bit, run by `lbkeys1957.yml` on a branch of its own | The keys in a list box of several selected (#1957): for a focused LBS_MULTIPLESEL and an LBS_EXTENDEDSEL owner-drawn list of 5 items, and Total Commander's style 0x2159 (LBS_NODATA, LBS_HASSTRINGS, LBS_MULTIPLESEL), after Down, Down, Space, Down, Up, End, Home, Page Down and LB_SETSEL(FALSE, -1) with LB_SETCARETINDEX 2: the caret, LB_GETCURSEL, each item's LB_GETSEL, LB_GETSELCOUNT, the top item and the LBN_ notifications; each WM_DRAWITEM (item, action, state) as the key is handled and as the list repaints, focused and not. Run 51641431406 (2026-12-24, Windows Server 2025 and 2022, x86 and x64: the same output); replayed by `list_box_tests.rs` | `crates/otw-win32-core/src/win32/controls/testdata/lbkeys1957-windows.txt` |
