---
program: lvicon927.c labels890.c
issues: [918, 927, 921]
prints: "a list view's icon views past wrap897.c (#918, #927), comctl32 version 5, the system font: large and small ..."
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/lvicon927-windows.txt
---

# lvicon927: `lvicon927.c`, `labels890.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `lvicon927.c` | a list view's icon views past wrap897.c (#918, #927), comctl32 version 5, the system font: large and small icons with no image list and with images of 16, 32 and 48 (LVM_GETITEMSPACING, each item's LVM_GETITEMRECT parts, the scroll bars, LVM_GETVIEWRECT, a line and a page of each bar, the wheel), LVM_SETICONSPACING with nine spacings before and after the items, labels wider than a cell (with LVS_NOLABELWRAP too), LVS_ALIGNLEFT item by item, a resize with and without LVS_AUTOARRANGE (an item added, one deleted, LVM_ARRANGE, report view and back), a list view's columns with LVM_SETCOLUMNWIDTH and LVS_NOSCROLL, and the list's codes after a program's own SetScrollInfo | `crates/otw-win32-comctl/src/win32/testdata/lvicon927-windows.txt` |

Run 50481418143 (2026-12-19, Windows Server 2025 10.0.26100.34034 and
Server 2022 10.0.20348.6019, a workflow of its own on branch `ci-921`:
`cl /nologo /W3 lvicon927.c user32.lib gdi32.lib comctl32.lib`, and
labels890.c built both ways as above): #918's list view lines, #921 and
#927. Both images printed the same lvicon927 output and the same
"narrow" lines. What it settled:

* A list-mode label has the room of its rectangle less 4 in both
  versions of comctl32 (#921): version 5 keeps the longest start of the
  text whose GetTextExtentPoint32W width with "..." is that at most and
  draws it with TextOut ("AVATAR T...", 93, in columns of 97 to 106);
  version 6 draws what DrawText's DT_END_ELLIPSIS makes of the text in
  that room, which keeps the longest start whose own kerned line and
  the dots' width fit ("AVATAR T..." from a column of 93: 74 and 15,
  though the cut text's DT_CALCRECT is 87, the T and the dot kerning).
* Large icons are their image list's images and 43 apart each way (43
  with no image list, 59, 75 and 91 with images of 16, 32 and 48), or
  LVM_SETICONSPACING's spacing (it answers the one before; -1 is the
  default again, 0 x 0 changes nothing). The icon rectangle is the image
  and 8 either side, 2 above and below, in the middle of the cell's
  top; the label its text and 4 wide, a row and a pixel high, 2 under
  it; LVIR_BOUNDS and LVIR_SELECTBOUNDS both. A list view's item is its
  whole cell, its icon the image list's width (nothing without one) and
  its label the rest; its columns are 96 and the image wide for narrow
  labels, or LVM_SETCOLUMNWIDTH's width (column 0, over 0; anything
  else, and large or small icons, answer 0); with LVS_NOSCROLL each
  column has one item.
* Large and small icons are as many to a row as their cells fit in the
  client area without its vertical bar (with LVS_ALIGNLEFT: to a column
  of its height without the horizontal bar), so the last of a row may
  end under the bar: the view is to 2 past the furthest item's right
  and bottom, and each bar is there while that is past the client area
  (SB_HORZ 0..130 page 129 for 30 large icons in 150 x 100). A line of
  either bar is half the large icons' spacing that way, in both views.
* Every item has a place of its own: nothing moves when the view is
  resized or the spacing changes, but with LVS_AUTOARRANGE or at
  LVM_ARRANGE; an item added later goes to a free place (not the next
  cell), and LVS_ALIGNLEFT filled item by item puts the items after the
  bar came one to a column. OTW keeps the number of items to a line
  from when they were first shown, not each place.
* The view moves by what its bar moves, from where it is: after a
  program's own SetScrollInfo(SB_VERT, 50), SB_LINEUP leaves the bar at
  29 and LVM_GETORIGIN at 0,-21. A bar that is not shown still scrolls
  (WM_HSCROLL SB_RIGHT goes 100 across with no horizontal bar: its
  range is the default 0..100), which OTW does not do.
* Not modelled: labels that break into lines (a label wider than the
  cell less 1 wraps at spaces, 2 lines of 16; one word is cut to the
  cell), LVS_NOLABELWRAP's labels and their negative origin, small
  icons' cells (96 and the image wide, an item's icon at its cell's
  left with no margin; OTW's are as wide as their labels and, in rows,
  still fill the client area again whenever it changes, with no
  horizontal bar), a list view's column measured again after a
  change of view (51 for a label of 39), LVM_GETTOPINDEX of icons
  scrolled out of their items, the 2 pixels LVM_ENSUREVISIBLE goes
  across for the last item.
