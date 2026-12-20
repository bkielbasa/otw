---
program: tabs917.c
issues: [917, 918]
prints: "a tab control whose tabs do not fit in one row (#917): when its up-down comes and goes, its place, style, id ..."
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/tabs917-windows.txt
---

# tabs917: `tabs917.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `tabs917.c` | a tab control whose tabs do not fit in one row (#917): when its up-down comes and goes, its place, style, id and range, the tabs' rectangles after a click on its buttons (and what the control and its parent are told), TCM_SETCURSEL, the keys, a click on a tab it cuts off, TCM_SETCURFOCUS, WM_HSCROLL from the program, tabs deleted and the control resized while scrolled, TCM_HITTEST along the tabs; and the hit tests and places of #918: HDM_HITTEST along headers of eleven sets of widths, a tree view's label rectangles and TVM_HITTEST along its rows with eleven sets of styles and image lists of several sizes, TB_HITTEST over ten toolbars, tracking tooltips' windows, where a date picker's calendar drops (DTS_RIGHTALIGN, borders); all in an unmirrored and a WS_EX_LAYOUTRTL window | `crates/otw-win32-comctl/src/win32/testdata/tabs917-windows.txt` (replayed by the tests of `tabs.rs`, `header.rs`, `treeview/layout_tests.rs`, `commctrl/toolbar_size_tests.rs`, `datetime.rs` and `tooltips/layout_tests.rs` there) |

Run 50482346371 (2026-12-19, Windows Server 2025 10.0.26100.34034 and
Server 2022 10.0.20348.6019, a trimmed copy of this workflow on branch
`ci-917`: `cl /nologo /W3 tabs917.c user32.lib gdi32.lib comctl32.lib`,
`tabs917.exe > out\tabs917.txt`): #917 and #918, comctl32 version 5; the
two images printed the same. Run 50481482239 before it hung at the first
date picker (DTM_CLOSEMONTHCAL from a timer does not end the picker's own
loop while its calendar is down; Escape from SendInput does) and was
cancelled. What Windows does:

* A tab control without TCS_MULTILINE or TCS_BUTTONS whose last tab ends
  at or past its client area's right edge makes an `msctls_updown32`
  child (WS_CHILD | WS_VISIBLE | UDS_HORZ, id 1), 40 x 20 at its client
  right, its bottom 2 above the tabs' bottom; when the tabs fit again it
  is hidden where it was, not destroyed. Its range is 0 to the first tab
  from which the last one ends left of the up-down; its position is the
  first tab shown, which starts at x 2. Its UDN_DELTAPOS reaches the
  control's parent (idFrom and wParam 1); the control scrolls on the
  WM_HSCROLL (SB_THUMBPOSITION) that follows, the up-down's or a
  program's own (lParam 0 too). A tab selected (TCM_SETCURSEL, a key, a
  click, TCM_SETCURFOCUS, which selects with TCN_SELCHANGING and
  TCN_SELCHANGE) that starts before the first one shown becomes the
  first; one that ends right of the up-down's left scrolls the tabs on by
  as few as show it whole. A click at or right of the up-down's left
  selects nothing. After tabs past the new range are deleted, or the
  control is made wider, while scrolled, the tabs' rectangles and the
  up-down's position disagree until the next change: the tabs stay laid
  out from the tab shown first before (from the start when it is gone)
  while the position is brought into the new range (#969). Made wide
  enough for all, the tabs go back to the start and the position to 0;
  deleted until they fit, the position stays, and the tabs scroll from
  it again when they no longer fit. TCS_BOTTOM: the tabs end 2 above
  the client area's bottom, the up-down 2 under their top.
* TCM_HITTEST: TCHT_ONITEMLABEL (4) from one past the label's start for
  its text's width less one, the tab's whole height; TCHT_ONITEM (6) on
  the rest of the tab. A TCS_FIXEDWIDTH tab's label is in its middle.
* A header's divider is grabbed in the last quarter of the item it ends
  and the first quarter of the next item (or of the empty rest of the
  header), 8 pixels at most each; after an item of no width it is
  HHT_ONDIVOPEN but for its first pixel (HHT_ONDIVIDER).
* A tree view's row: the button's column ends where the item's parts
  start; a state image takes its list's width, an image its list's and
  3; the label rectangle is the text and 4, and TVM_HITTEST answers
  TVHT_ONITEMLABEL to one past it. The indent is at least the images'
  width and 3. Left of the parts is TVHT_ONITEMBUTTON for the whole
  button column of an item with a button, else TVHT_ONITEMINDENT.
* TB_HITTEST: a button's index (a disabled one's too); the negative of
  one more than a separator's index; off the buttons the negative of two
  more than the index of the last button of the row beside the point
  (below all rows: of the last); above the first row the count (and in
  the row of pixels under a TBSTYLE_FLAT toolbar's buttons).
* A tracking tooltip's window (not its client area) is at
  TTM_TRACKPOSITION's point, with and without TTF_ABSOLUTE; with
  TTF_CENTERTIP half the window's size up and left of it. A balloon's is
  at the point (TTF_ABSOLUTE), 16 left of it (without), half its width
  left (TTF_CENTERTIP).
* A date picker's calendar drops 1 under its client area, 2 in from its
  left; with DTS_RIGHTALIGN its right edge is 18 left of the client
  area's right. In a WS_EX_LAYOUTRTL window the picker's sides are the
  other way round on the screen and the calendar is not mirrored.
