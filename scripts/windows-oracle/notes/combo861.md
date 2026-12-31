---
program: combo861.c
issues: [861]
prints: "a combo box's dropped list (#861): a press on the combo's button and its release (who has the capture, when ..."
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/combo861-drop-windows.txt
---

# combo861: `combo861.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `combo861.c` | a combo box's dropped list (#861): a press on the combo's button and its release (who has the capture, when the list is told 0x01AE), the press held and moved into the list, a program taking the capture, the pointer over the list, a press and a release on an item, a press outside (on the desktop, the program's window, the combo's button), F4, the arrows, Enter and Escape sent and as a message loop gives them, WM_GETDLGCODE, the list dropping on the edit's text, an empty list, how high the list drops for the height the combo was made with (CBS_NOINTEGRALHEIGHT too) and where at the foot of the screen, an owner-drawn combo's list style, WM_MEASUREITEM and WM_DRAWITEM, and LB_SETCARETINDEX of a single-selection list box | `crates/otw-win32-core/src/win32/testdata/combo861-drop-windows.txt` (Server 2022; Server 2025's lines are the same), replayed step by step in `controls/combo_tests.rs` |
