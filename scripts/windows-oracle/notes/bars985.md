---
program: bars985.c
issues: [985]
prints: "what the MIRROR guest's \"leftovers\" left unexplained (#985), comctl32 version 5: the font a toolbar, a status ..."
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/bars985-windows.txt
  - crates/otw-win32-controls/src/win32/controls.rs
---

# bars985: `bars985.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `bars985.c` | what the MIRROR guest's "leftovers" left unexplained (#985), comctl32 version 5: the font a toolbar, a status bar and a rebar have before WM_SETFONT and its metrics, TBSTYLE_LIST and other toolbars' TB_GETITEMRECT and TB_GETBUTTONSIZE without and with images and DEFAULT_GUI_FONT, status bars' heights and SB_GETRECT in several parents and fonts, RB_HITTEST along every row of rebars with and without grippers, labels, RBBS_CHILDEDGE and RBS_BANDBORDERS (and RB_GETBANDBORDERS, the children's places), the WM_MEASUREITEM owner-drawn list boxes send, SendInput's absolute moves | `crates/otw-win32-comctl/src/win32/testdata/bars985-windows.txt` (the rebar lines replayed in `rebar/drag_tests.rs`; the others in the tests of `commctrl/` and `crates/otw-win32-core/src/win32/controls.rs` that cite its run) |

Run 50504366329 (2026-12-19, Windows Server 2022 and 2025, a workflow of
its own on branch `ci-985`: `cl /nologo /W3 bars985.c user32.lib
gdi32.lib comctl32.lib`; the two the same but for what 2022 leaves in
WM_MEASUREITEM's itemID): #985. What it settled:

* A toolbar, a status bar and a rebar answer WM_GETFONT with "Segoe UI"
  -12 (the icon title and status font; tmHeight 15) before WM_SETFONT,
  and size themselves by it: a TBSTYLE_LIST toolbar with bitmaps of
  0 x 0 has buttons 21 high, "First" (22) 33 wide; a status bar is a
  line and 7 high, 22 (20 in DEFAULT_GUI_FONT, 23 in the System font).
* A toolbar's first row is 2 down, a TBSTYLE_FLAT one's at 0, with
  CCS_NODIVIDER or without (the divider is then non-client: a client
  area 2 lower).
* RB_HITTEST: a band's rectangle counts its right and bottom edges, the
  gripper's part reaches the gripper's right edge (0-5), the caption's
  the header's end (6-9), the chevron is its last 12 columns, not along
  the bottom edge.
* An LBS_OWNERDRAWFIXED list box sends WM_MEASUREITEM (ODT_LISTBOX, its
  id, item 0, width 0, height 16) as it is made, before CreateWindowEx
  returns, and keeps the answer; an LBS_OWNERDRAWVARIABLE one asks of
  each item as it is added.
* SendInput's absolute moves land where `x * 65536 / cx` rounded up
  says (348,381 and 350,381 exactly, 65535 and 65536 the last pixel).

Left unexplained or not done (noted in #985): a toolbar's button 1
wider than OTW's sum for a button that is not BTNS_AUTOSIZE with
bitmaps of 0 x 0 (51 for "Second" where OTW has 50), a non-list
toolbar's and a list toolbar with images' buttons 1 higher (38 and 22);
a status bar's SB_GETRECT keeping 18 for the grip in a sizable parent
even without SBARS_SIZEGRIP; a band without RBBS_CHILDEDGE as high as
its child (20, not 24), its child's right edge 4 before the band's end
or its chevron.
