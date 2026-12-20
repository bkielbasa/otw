---
program: tree984.c
issues: [984]
prints: "a TVS_CHECKBOXES tree view's check boxes (#984): when its own state image list is made, its images (pixels ..."
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/tree984-windows.txt
  - crates/otw-win32-comctl/src/win32/testdata/tree984v6-windows.txt
---

# tree984: `tree984.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `tree984.c` (and built with `/DTREE_V6`) | a TVS_CHECKBOXES tree view's check boxes (#984): when its own state image list is made, its images (pixels, size, count), the items' states after insertion, after a click on a box (posted and SendInput), the space bar, Enter and TVM_SETITEM, what the parent is told (NM_CLICK, NM_TVSTATEIMAGECHANGING, TVN_ITEMCHANGING and TVN_ITEMCHANGED, the selection's) and how its answers change it, TVM_HITTEST along the rows, row 0's pixels unchecked and checked, where the box lies in rows 16 to 40 high, TVS_CHECKBOXES added and taken off with SetWindowLong, a program's state list, and a tree without the style | `crates/otw-win32-comctl/src/win32/testdata/tree984-windows.txt` and `tree984v6-windows.txt` (replayed by the tests of `treeview/checkbox_tests.rs`) |

Runs 50505602664, 50506224320 and 50507401205 (2026-12-19, Windows Server
2025 10.0.26100 and Server 2022 10.0.20348, a workflow of its own on
branch `ci-984`: `cl /nologo /W3 tree984.c user32.lib gdi32.lib
comctl32.lib` and the same with `/DTREE_V6 /Fetree984v6.exe`): #984.
The last run's Server 2025 output of both builds is kept (Server 2022's
is the same but for version 6's pictures, its theme's shades). What it
settled:

* A TVS_CHECKBOXES tree makes a state image list of its own (three
  images: none, unchecked, checked; 16 x 16 in version 5, 13 x 13 in
  version 6) at its first paint, or when SetWindowLong adds the style;
  not when it is made or filled. A program's list set before stays;
  set to none, the next paint makes another.
* An item inserted without a state image gets state image 1, and so
  does every item without one when the style is added; taken off, the
  states stay.
* A click on a box tells NM_CLICK and then, unless that was answered
  with nonzero, toggles the box (1 to 2, 2 to 1, 3 to 2; none stays
  none) without selecting the item; the space bar toggles the selected
  item's after TVN_KEYDOWN. Version 6 first tells
  NM_TVSTATEIMAGECHANGING (nonzero: no toggle), and tells
  TVN_ITEMCHANGING and TVN_ITEMCHANGED round every state change (the
  toggle, TVM_SETITEM, the two items of a selection, in any tree;
  TVN_ITEMCHANGING answered nonzero keeps the state, but the selection
  goes on). A real click on a label tells NM_CLICK before
  TVN_SELCHANGING. Enter tells NM_RETURN after TVN_KEYDOWN.
* Version 5 draws a state image at the bottom of its row, version 6 in
  its middle, 3 into the 16 pixels a check box keeps; version 6's hit
  test of a check box tree runs 3 to the right left of the image.
