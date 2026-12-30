---
program: filedlg2361.c
issues: [2361, 2359]
prints: "What the Explorer-style GetOpenFileNameW dialog (the one a hook gets) does past its bars' places and sizes, in groups: views (the folder view's list view - styles, view, columns, items - the menu the views button drops as GetMenuItemInfoW reports it, what each item does to the list view and which is marked after it, a WM_COMMAND of an item's id, the next dialog's view), tips (TTN_GETDISPINFOW and TBN_GETINFOTIPW for each button of the toolbar and of the bar of places, the tooltips' delays), newdir (New Folder: the folder made, the list's item, the Edit its name is typed in, what the hook hears, a name typed and Enter, Escape, a name that is there), places (each place that is no folder of the disk: CDM_GETFOLDERPATH, CDM_GETFOLDERIDLIST, Look in, the list, the bars' states, the hook's notifications, Up until it is greyed, Up from a drive's root and from a folder on the Desktop, Back, CDM_GETFILEPATH in This PC), short and short2 (the short OPENFILENAME and OFN_EX_NOPLACESBAR: the dialog's size and its controls, with the Read only box, Help, for Save As, sizable and sized)"
kept_as:
  - crates/otw-win32-dialogs/src/win32/testdata/filedlg2361-windows.txt
  - crates/otw-win32-dialogs/src/win32/testdata/filedlg2359-windows.txt
---

# filedlg2361: `filedlg2361.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `filedlg2361.c` (`cl /MT filedlg2361.c user32.lib gdi32.lib ole32.lib uuid.lib comdlg32.lib shell32.lib comctl32.lib`), 64-bit, run by `filedlg2361.yml` on branch `ci-2361` once per group (each from a copy of the program named after the group, so that no group finds the view or the size another left), Windows Server 2025 and 2022 in a matrix | Each round shows one dialog; a second thread waits for its window, asks it and its controls with messages, presses and types, prints, and closes it | `crates/otw-win32-dialogs/src/win32/testdata/filedlg2361-windows.txt`: the groups views, tips, newdir and places of Server 2025 (its first line says what was left out) |

Run 51928699286 (2026-12-26), branch `ci-2361`, is the one kept. (Run
51928564112, the same day, did not compile: `small` is a macro of the
Windows headers.) Server 2025 and 2022 gave the same lines but for the
work area's height (720 and 728), the first place ("Home",
`::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}`, on 2025; "Quick access",
`::{679F85CB-0220-4080-B29B-5540CC05AAB6}`, on 2022, listing other
things), the menu's window (198 x 233 and 199 x 215), counts of items and
addresses. The runner is at 96 DPI.

What it settled (#2361):

* The folder view is a `SHELLDLL_DefView` (id 0x461) holding a
  `SysListView32` (id 1, style 5610134c); lst1 is there, hidden. It comes
  up in Details (LVM_GETVIEW 1): Name 272, Date modified 144, Type 120,
  Size 80 (right-aligned). Names are shown without their extension.
* The views button drops a menu of ten items at its left bottom corner:
  30986 Extra large icons, 30985 Large icons, 30984 Medium icons (all
  LVM_GETVIEW 0, with images of 256, 96 and 48), 30983 Small icons (2),
  30982 List (3), 30981 Details (1), 30980 Tiles (4), a separator, 30979
  Auto arrange, 30978 Align to grid. The view shown has a radio mark
  (type 0300, state 0008). The two switches are greyed in List and
  Details; elsewhere Auto arrange is checked (LVS_AUTOARRANGE) and Align
  to grid not (LVS_EX_SNAPTOGRID, 0x80000). The windows stay the same
  ones. A WM_COMMAND of these ids to the dialog or to the folder view
  changes nothing. The process's next dialog comes up in the view chosen
  last, Auto arrange on and Align to grid off again.
* Tooltips: TTN_GETDISPINFOW, sent to the bar or to the dialog with the
  button's command as idFrom, answers "Go To Last Folder Visited"
  (40971), "Up One Level" (40961), "Create New Folder" (40962) and "View
  Menu" (40970); TBN_GETINFOTIPW answers nothing. Of the places Home and
  Libraries answer nothing; Desktop, This PC and Network a sentence each
  (not kept: OTW's are its own words). The delays are 500, 5000 and 100
  ms, the width at most 400. No tooltip came up for a pointer the probe
  moved over a button (a runner's desktop), so what is shown was not
  seen.
* New Folder (WM_COMMAND 40962) makes "New folder" (then "New folder
  (2)"), the hook hears CDN_SELCHANGE, the item is selected and focused,
  and the focus is in an Edit inside the list view (style 54000080)
  holding the name, all selected. A name typed and Enter renames the
  folder, the item stays selected, the focus is the list view's, the
  dialog stays up. Escape keeps the name. A name that is there already
  brings a box asking (its default button "&Yes"); the probe closed it
  and the folder kept its name.
* The places: Home, Libraries, This PC and Network are no folders of the
  disk: CDM_GETFOLDERPATH answers -1, CDM_GETFOLDERIDLIST 22 bytes, New
  Folder is greyed, Up is not, the place's button is checked (0x25).
  Home lists Desktop, Downloads, Documents, Pictures, Music, Videos;
  Libraries Documents, Music, Pictures, Videos; This PC the drives, the
  first selected (the hook hears CDN_SELCHANGE after CDN_FOLDERCHANGE);
  Network nothing. Up from each is the Desktop: CDM_GETFOLDERPATH the
  user's Desktop folder, CDM_GETFOLDERIDLIST 2 bytes, the Desktop button
  checked, Up greyed, New Folder not; the place left is selected there
  and the hook hears CDN_FOLDERCHANGE, then CDN_SELCHANGE (not from Home,
  which the Desktop does not list). Up from `C:\` is This PC with the
  drive selected. The Desktop folder reached by its path (Up from a
  folder in it) is a folder like any other: no button checked, Up goes
  on to the profile; the hook heard a second CDN_FOLDERCHANGE after the
  CDN_SELCHANGE there, which OTW does not send. Up from a folder selects
  it in its parent (CDN_FOLDERCHANGE, CDN_SELCHANGE); Back says
  CDN_FOLDERCHANGE alone. In This PC with "x.txt" typed CDM_GETFILEPATH
  is the selected drive's root and CDM_GETSPEC the name.
* Look in lists the shell's hierarchy (Recent Items, Desktop, the places
  gone through, This PC, its drives, the folders down to the one shown);
  its items were printed and are not kept.

What it settled about the dialog without the bar of places (#2359;
groups short and short2, kept with the rounds b2, b7 and p1 to p5 of
`filedlg2345.c`, run 51916240820, in
`crates/otw-win32-dialogs/src/win32/testdata/filedlg2359-windows.txt`):

* The short OPENFILENAME (lStructSize 136 for a 64-bit program) with a
  hook, and OFN_EX_NOPLACESBAR with or without one, give a dialog whose
  client area is 420 wide, without the bar of places: Look in's label
  at 11,10, Look in at 54,5 (222 x 22), the toolbar at 279,5 (132 x
  26), the list at 6,33 (408 x 138), File name at 81,180 and the types
  at 81,210 (233 wide), Open at 333,179, Cancel at 333,208, the Read
  only box at 81,241 and Help at 333,236.
* Its client area is 267 high with Help, 265 with the Read only box
  alone. With neither it is 239 for the short structure; for the whole
  one it stays 267, the list 28 higher and File name, the types, Open
  and Cancel 28 lower.
* With the short structure File name is an Edit (edt1, 0x480, 233 x
  20); with the whole one cmb13, a ComboBoxEx32.
* OFN_EX_NOPLACESBAR with no hook is this dialog (not the item dialog)
  with a sizing border and a grip also without OFN_ENABLESIZING; the
  short structure with no hook is the item dialog.
* Sized by 100 x 50 the toolbar and its Static widen, the folder view
  grows, File name and the types widen and move down, the labels and
  the Read only box move down, the buttons move right and down; lst1
  stays. It is never smaller than it came up.

Not asked: what CDM_GETFILEPATH says in Home, Libraries and Network;
the bytes of a place's item ID list (only its size).
