---
program: heidi2804.c
issues: [2540, 2798, 2814, 2804, 2855]
prints: "Part compact: PathCompactPathA/W of twelve paths in each width of a fixed-pitch font, PathCompactPathExA/W in each size of the buffer, no path, no DC and a width below 0. Part super: a ComboBoxEx32 of five styles, a ComboBox, ScrollBar, ListBox, Edit, toolbar and tab control beside ones of a class a program registered over them (as the Delphi VCL does): styles, sizes, children, GetComboBoxInfo, GetScrollBarInfo, GetListBoxInfo, an up-down's and a rebar's treatment of them. Part menu: a popup with owner-drawn items, one with owner-drawn items nobody measures and one with HBMMENU_CALLBACK bitmaps tracked, with every WM_MEASUREITEM, WM_DRAWITEM (its DRAWITEMSTRUCT, the DC's colours, font and clip box) and WM_MENUSELECT, and the popup's window. Part tree: a child that takes a header, all four sides or its border in WM_NCCALCSIZE, made, sized, moved and given another frame: what each WM_NCCALCSIZE says, WM_WINDOWPOSCHANGED, WM_MOVE and WM_SIZE, its client area, its scroll bars and WM_NCHITTEST down and across it. Part items: CBEM_GETITEMA/W and CBEM_SETITEMW of items -2, -1, 0, 2 and 3 of a ComboBoxEx32 with no items and with three, for three masks: the answers and what is written"
kept_as:
  - crates/otw-win32-core/src/win32/smallapi/testdata/heidi2804-compact-windows.txt
  - crates/otw-win32-controls/src/win32/testdata/heidi2804-super-windows.txt
  - crates/otw-win32-controls/src/win32/menu/testdata/heidi2804-menu-windows.txt
  - crates/otw-win32-core/src/win32/testdata/heidi2804-tree-windows.txt
  - crates/otw-win32-controls/src/win32/testdata/heidi2804-items-windows.txt
---

# heidi2804: `heidi2804.c`

`cl /nologo /W3 /MT heidi2804.c user32.lib gdi32.lib shlwapi.lib
comctl32.lib`, x86 and x64, with and without a comctl32 version 6
manifest; workflow `heidi2804.yml` on branch `ci-2804`, Server 2025 and
Server 2022. Run 52566223404 (2026-12-29). Part `compact` is the same
everywhere; `super` the same in x86 and x64 and on both servers (version 6
has its own sizes, not kept); `menu` differs between the servers only in
the colour of a selected item.

What it settled:

- PathCompactPath and PathCompactPathEx: in the head of
  `smallapi/shlwapi_compact.rs`.
- A control of a program's class over a built-in one is that control in
  all that was asked, but for one thing: an up-down whose buddy is a list
  box of such a class does not select in it (it goes by the class's name).
  A ComboBoxEx32 takes WS_VSCROLL out of its own style and gives its
  ComboBox CBS_HASSTRINGS.
- Owner-drawn popup items: in the head of `menu/owner_draw.rs`. Not in
  OTW: the clip box, and OTW's own rows of such a menu (18 high in its own
  font).
- A child's WM_NCCALCSIZE (part `tree`, run 52568849573, the same byte for
  byte in all six outputs): in the head of `user/ncinside.rs`.
- CBEM_GETITEM and CBEM_SETITEM of an item there is not (part `items`, run
  52588909993, the same in all six outputs) answer 0 and write nothing.
  Item -1 is the field's own: images 0 before any were set, -1 for those
  not set after; its text a CBS_DROPDOWN one's Edit's, and of a
  CBS_DROPDOWNLIST one nothing written (W; an A caller gets ""), where
  CBEM_SETITEMW answers -1 (`controls/combo_ex.rs`).
- GetListBoxInfo answered 0 for each list box asked, all of them empty: it
  says nothing of a superclassed one.
