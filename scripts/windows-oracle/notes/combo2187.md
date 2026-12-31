---
program: combo2187.c
issues: [2187]
prints: "an owner-drawn combo box's field (#2187): each WM_DRAWITEM its window gets (itemID, itemAction, itemState, rcItem, itemData, the DC's colours, mode and clip box) as it paints with no selection, after CB_SETCURSEL, with the focus, after a key, without the focus, disabled, enabled; fixed and variable, with and without strings, fields 18 and 30 high, and a CBS_DROPDOWN"
kept_as:
  - crates/otw-win32-controls/src/win32/controls/testdata/combo2187-windows.txt
---

# combo2187: an owner-drawn combo box's field

Built with `cl /nologo /W3 combo2187.c user32.lib gdi32.lib`, for x86 and
x64, without a manifest, by its own workflow `combo2187.yml` (a throwaway
branch; Windows Server 2025). Run 51801262458; the x86 program's output
is kept (the x64 one's differs only in itemData's width and the garbage
item number of the fixed list's WM_MEASUREITEM).

## What Windows does

- A CBS_DROPDOWNLIST with CBS_OWNERDRAWFIXED or CBS_OWNERDRAWVARIABLE
  sends its parent WM_DRAWITEM (wParam its id) for the field each time
  it paints: ODT_COMBOBOX, itemID the selected item (-1 and itemData all
  ones, CB_ERR, with none), ODA_DRAWENTIRE, hwndItem the combo box,
  itemData the item's data (whole on x64).
- itemState ODS_COMBOBOXEDIT (0x1000); with the focus 0x1011 (and
  ODS_FOCUS, ODS_SELECTED); disabled 0x1004 (ODS_DISABLED).
- rcItem 3, 3, 130 and 3 above the bottom of a combo 150 wide: the field
  the parent measured (18: 3..21 of 24; 30: 3..33 of 36).
- The DC: OPAQUE, clipped to rcItem; text 000000 on ffffff, with the focus
  COLOR_HIGHLIGHTTEXT on COLOR_HIGHLIGHT, disabled 000000 on COLOR_BTNFACE.
- SetFocus draws it before CBN_SETFOCUS; a key's new selection after
  CBN_SELENDOK and CBN_SELCHANGE; losing the focus between CBN_SELENDCANCEL
  and CBN_KILLFOCUS.
- A CBS_DROPDOWN (with its edit) sends none.
