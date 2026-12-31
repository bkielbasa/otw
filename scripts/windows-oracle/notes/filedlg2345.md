---
program: filedlg2345.c
issues: [2345, 2343, 2346]
prints: "What the Explorer-style GetOpenFileNameW / GetSaveFileNameW dialog (the one a hook gets) has beside its standard controls: the bar of places and the toolbar right of Look in (their buttons' commands, states, styles, rectangles and names, their sizes, image lists and fonts), what a WM_COMMAND of each place and of Up and Back does to the folder and what the hook hears, what New Folder leaves, the dialog with OFN_EX_NOPLACESBAR, with the short OPENFILENAME and with OFN_ENABLESIZING (the size grip; every control after the dialog is sized by 100 x 50; the size and place a sizable dialog comes up with after an earlier one). A ComboBoxEx32 of the program's own, comctl32 5.82 and 6: the ComboBox and the Edit inside it (class, id, style, place, parent), with and without a font, sized, its id changed, its field set higher. Which flags of GetOpenFileNameW without a hook give the item dialog's look, and whether such a dialog keeps its place and shares it with the item dialogs."
kept_as:
  - crates/otw-win32-dialogs/src/win32/testdata/filedlg2345-windows.txt
  - crates/otw-win32-controls/src/win32/testdata/cbex2345-windows.txt
---

# filedlg2345: `filedlg2345.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `filedlg2345.c` (`cl /MT filedlg2345.c user32.lib gdi32.lib ole32.lib uuid.lib comdlg32.lib shell32.lib comctl32.lib`; with `/DCP_V6 ... /link /MANIFEST:EMBED` for the comctl32 6 copy of group `cbex`), 64-bit, run by `filedlg2345.yml` on branch `ci-2345`, Windows Server 2025 and 2022 in a matrix | Each round shows one dialog. A second thread waits for its window (told by CDN_INITDONE, else found among the thread's windows), prints 1.2 s after it is visible, and closes it with WM_CLOSE. Each group runs from a copy of the program with a name of its own (what Windows keeps belongs to the program's name) | `filedlg2345-windows.txt` (groups bars, look, keep), `cbex2345-windows.txt` (group cbex, version 5.82) |

Run 51916240820 (2026-12-26), branch `ci-2345`, is the one kept. (Run
51915680506, the same day, was the probe before it found the toolbar by
its class - `GetDlgItem(dialog, 0x440)` answers the hidden Static - and
with the version 6 copy run without its manifest.) Server 2025 and 2022
gave the same lines but for the work area's height (720 and 728), the
first place's name ("Home" on 2025, "Quick access" on 2022, with another
folder behind it) and addresses. The runner is at 96 DPI.

What it settled about the bars (#2345):

* The bar of places is a `ToolbarWindow32`, id 0x4A0, at 6,36 87 x 338
  (style 5001ab4d, extended window style 4; TB_GETSTYLE 50012b4d,
  toolbar extended style 0x80): five buttons of 87 x 52 one under the
  other (state 0x24, enabled and ending its row; the last 0x04; style
  0x20, BTNS_NOPREFIX), images of 32 x 32, the font MS Shell Dlg -11,
  commands 41060 to 41064: Home, Desktop, Libraries, This PC, Network.
  WM_COMMAND of one to the dialog shows that place - Desktop is the
  user's Desktop folder, the others are not folders of the disk
  (CDM_GETFOLDERPATH answers -1) - the hook hears CDN_FOLDERCHANGE, and
  the button is left checked (0x25).
* The toolbar is a `ToolbarWindow32`, id 0x440, at 372,7 120 x 23 (style
  50038945, toolbar extended style 1), after a hidden Static with the
  same id and place: four buttons with images of 16 x 16, 40971 (back;
  state 0 until a folder was left), 40961 (up one level; 0 on the
  Desktop), 40962 (new folder; 0 in a place that is no folder), each
  23 x 22, and 40970 (the views; style 0x80, a whole drop-down, 32
  wide). Up shows the folder above (the hook hears CDN_FOLDERCHANGE then
  CDN_SELCHANGE); Back the folder left before. New Folder made "New
  folder" in the folder shown and left the focus in an Edit (its name
  being typed).
* With OFN_ENABLESIZING the dialog has a `ScrollBar` (id -1, style
  56020014) of 17 x 17 in its client area's lower right corner. Sized by
  100 x 50, the grip stays in the corner, the toolbar and its Static are
  100 wider, the bar of places 50 taller, the folder view larger by
  both, File name and the types 100 wider and 50 lower, the buttons 100
  right and 50 lower; lst1 (hidden) is not touched. The dialog cannot be
  made smaller than it came up.
* With OFN_EX_NOPLACESBAR the dialog is another one, 436 x 306 (client
  420 x 267): Look in's label 11,10 41 x 13, Look in 54,5 222 x 22, the
  toolbar 279,5 132 x 26, the list 6,33 408 x 166, File name's label
  8,210 72 x 13, File name 81,208 233 x 22, the types 81,238 233 x 21,
  Open 333,207, Cancel 333,236; with a third row the list is 138 high
  and the rows 28 higher. The short OPENFILENAME (lStructSize 136) gives
  that dialog too, 436 x 278, with File name an Edit (edt1), not cmb13.
  OTW does not have this dialog yet.
* A dialog with OFN_ENABLESIZING comes up with the size and at the
  place the last Explorer-style dialog of the program had when it
  closed (also after the program started again), no smaller than its
  own least size (groups sizes and sizes-again: 700 x 500, then 600 x
  430 at 20,30). One without OFN_ENABLESIZING came up at its own size,
  and the sizable one after it at 571 x 424 again. OTW does not do this
  yet.

What it settled about ComboBoxEx32 (#2343):

* The control has one child, a `ComboBox` with its id, at 0,0 and as
  big as it: style 56000413 (CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED |
  CBS_NOINTEGRALHEIGHT) for a CBS_DROPDOWN and a CBS_DROPDOWNLIST
  control alike, 56000411 for a CBS_SIMPLE one. CBEM_GETCOMBOCONTROL
  and `GetDlgItem(comboex, id)` answer it. Its list is a ComboLBox,
  id 1000.
* A CBS_DROPDOWN control's Edit is the ComboBox's child with the id
  (style 54000000; 54000080 with CBS_AUTOHSCROLL). CBEM_GETEDITCONTROL
  answers it; none for CBS_DROPDOWNLIST and CBS_SIMPLE.
* Version 5.82: the field is 18 high in the System font (the control
  24), 16 in MS Shell Dlg -11 (22); the Edit is at 3,5, 22 less wide
  than the control, 16 and 14 high. With CB_SETITEMHEIGHT -1 20 the
  control is 26 high and the Edit's bottom stays at the field's (its
  top at 7 and 9).
* Version 6: without a font the control is 21 high (field 15), the Edit
  at 4,3 24 less wide and 15 high; in MS Shell Dlg -11 22 high, the
  Edit at 4,5 and 13 high; with the field 20 high the Edit is at 4,6
  (15 high) and 4,7 (13 high).
* SetWindowLong(GWL_ID) of the control changes neither the ComboBox's
  nor the Edit's id.

What it settled about the dialog without a hook (#2346):

* GetOpenFileNameW / GetSaveFileNameW show the item dialog (625 x 480
  on 1024 x 768, sizable, least 625 x 306 for Open and 625 x 182 for
  Save As) with OFN_EXPLORER and with no flags at all, also with
  OFN_ENABLESIZING, OFN_SHOWHELP, OFN_ALLOWMULTISELECT (with
  OFN_EXPLORER), the short OPENFILENAME and the flags that only check
  the answer.
* The Explorer-style dialog comes with OFN_ENABLEHOOK (also when
  lpfnHook is NULL), OFN_ENABLETEMPLATEHANDLE, and OFN_EX_NOPLACESBAR.
  The old-style one (418 x 257) with OFN_ENABLEHOOK or
  OFN_ALLOWMULTISELECT without OFN_EXPLORER.
* Such a dialog keeps its place and size as it closes and comes up
  there again, Open as Save As, also after the program started again;
  it shares them with the item dialogs of the program (IFileOpenDialog
  came up where GetOpenFileNameW was left and the other way round). A
  dialog with a hook does not take them.

Not measured: OFN_ENABLEHOOK without OFN_EXPLORER and with no hook (no
dialog window was found in 10 s), other DPIs, what the views' menu
holds, the tooltips' texts (TTM_GETTEXT answered none).

Tests that replay it: `filedlg_bars_tests.rs` (the bars' and the grip's
places, round b3 sized, the commands), `filedlg_look_tests.rs` (every
round of look and keep), both in `crates/otw-win32-core/src/win32/`;
`controls/combo_ex_inner_tests.rs` there (rounds c2 and c3, step by
step); `toolbar_filedlg_tests.rs` in
`crates/otw-win32-comctl/src/win32/commctrl/` (the buttons' rectangles).
