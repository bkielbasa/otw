---
program: popid2720.c
issues: [2720, 2726]
prints: "menu items made by AppendMenu, InsertMenu and ModifyMenu with MF_POPUP, and by InsertMenuItem and SetMenuItemInfo with MIIM_SUBMENU, given a number, a destroyed menu, a window, NULL, the menu itself or a real menu: the answer, the last error and what GetMenuState, GetMenuItemID, GetSubMenu and GetMenuItemInfo say of them; whether such an item has an arrow, and the messages and the answer when it is chosen by the mouse, Enter and its letter in a popup and in a menu bar"
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/popid2720-windows.txt
---

# popid2720: `popid2720.c`

Built and run by `popid2720.yml` on branch `ci-2720` (deleted), Windows
Server 2025 and 2022, x64 and x86 each.

| Run | Date | Gave |
| --- | --- | --- |
| 52463954637 | 2026-12-29 | Both parts; the menu bar only by a click and Alt+letter |
| 52464505930 | 2026-12-29 | The same again, and the bar by F10, the arrows, Enter and a letter, and grayed; kept |

The four outputs of a run are the same but for the values of handles.

What it settled:

* MF_POPUP with a value that is no menu (a number, a destroyed menu, a
  window) makes a plain command of that ID, whole (32 bits): the call
  answers TRUE and leaves ERROR_INVALID_MENU_HANDLE (1401) as the last
  error. NULL makes a command of ID 0, with no error. MF_GRAYED and
  MF_CHECKED are kept; ModifyMenu takes a submenu the item had away.
* With a real menu the item's ID (MIIM_ID) is the menu's handle;
  GetMenuItemID still answers -1. ModifyMenu without MF_POPUP keeps the
  submenu and sets the ID.
* InsertMenuItem and SetMenuItemInfo with MIIM_SUBMENU and such a value
  answer FALSE, ERROR_INVALID_PARAMETER (87), and change nothing. NULL is
  no submenu.
* The menu given itself as a submenu: TRUE, and the item has another, new
  and empty menu for its submenu (#2726).
* Such a command has no arrow. Chosen by a click, Enter or its letter it is
  as any command: WM_MENUSELECT with its ID and no MF_POPUP, WM_COMMAND
  with the ID, or the ID answered with TPM_RETURNCMD. Right does nothing
  on it. ID 0 is sent too (WM_COMMAND 0).
* In a menu bar Alt+letter, a letter after F10 and Enter choose a command of
  the bar's own at once; Down leaves it selected.
* A disabled command's letter ends the popup or the bar's loop without
  selecting it; Enter on a disabled one in the bar ends the loop.
* A separator (MF_SEPARATOR alone) is disabled: state 803 (#2726).

The kept sections are replayed by
`crates/otw-win32-core/src/win32/menu/popup_id_tests.rs` (`state` and
`itself`) and
`crates/otw-win32-core/src/win32/user/popid2720_tests.rs` (`choose`).
