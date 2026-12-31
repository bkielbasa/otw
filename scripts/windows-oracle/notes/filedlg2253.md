---
program: filedlg2253.c
issues: [2253]
prints: "Where and how big the common item dialogs (IFileSaveDialog, IFileOpenDialog) and the Explorer-style GetSaveFileNameW / GetOpenFileNameW dialog (the one a hook gets) come up: without an owner, with owners of several sizes and places, at the runner's display mode and at 1920x1080; WM_GETMINMAXINFO's answer; what a placement left by an earlier dialog of the program or of the same IFileDialog::SetClientGuid does; the Explorer-style dialog's child windows (class, id, place, style); what a hook sees of cmb1, cmb13, edt1, stc2, stc3 and lst1 at WM_INITDIALOG, and what MoveWindow of the file dialog from there (a row taller) and a later sizing do to the controls"
kept_as:
  - crates/otw-win32-dialogs/src/win32/testdata/filedlg2253-windows.txt
---

# filedlg2253: `filedlg2253.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `filedlg2253.c` (`cl /MT filedlg2253.c user32.lib gdi32.lib ole32.lib uuid.lib comdlg32.lib shell32.lib advapi32.lib`), 64-bit, run by `filedlg2253.yml` on branch `ci-2253`, Windows Server 2025 and 2022 in a matrix | Each round shows one dialog. A second thread waits for its window (told by the first OnFolderChange through IOleWindow, as GTK learns it, or by CDN_INITDONE; else found among the thread's windows), prints its rectangle, style, owner, monitor, WM_GETMINMAXINFO and child windows 1.5 s after it is visible, optionally sizes it, and closes it with WM_CLOSE (IDCANCEL, then ending the process, if that fails). Rounds `save-none`, `save-small`, `save-mid`, `save-big`, `save-corner`, `open-none`, `open-big`: an item dialog's first time, each from a copy of the program with a name of its own (a placement belongs to the program's file name). `seq`: nine dialogs of one program, sized and moved in between, with and without a client GUID. `classic`: GetSaveFileNameW / GetOpenFileNameW with an Explorer-style hook, and a hook that at WM_INITDIALOG makes the file dialog a row taller and adds a label and an edit there. All rounds run twice: at the runner's 1024x768 and after `setmode 1920 1080` (ChangeDisplaySettings). | `crates/otw-win32-dialogs/src/win32/testdata/filedlg2253-windows.txt` (Server 2025's: the first-time rounds, the Explorer-style dialog's controls, the growing hook; whole lines of the output) |

Run 51858480066 (2026-12-25), branch `ci-2253`. Server 2025 and 2022 gave
the same lines but for the work area's height (the taskbar: 48 and 40
pixels at 1920x1080) and what follows from it, and the item dialogs'
inner windows. (Run 51858056349, the same day, was the probe without the
growing hook; run 51857880542 did not link.) The runner is at 96 DPI;
nothing was measured at another DPI.

What it settled (#2253):

* An Explorer-style GetSaveFileNameW dialog with a hook is 571 x 424
  (Open with the Read only box: 571 x 421) and comes up with its corner
  at its owner's client area's corner: owner at 80,40 -> dialog at 88,71;
  at 0,0 without an owner. It is not centred on the owner or the screen.
  When it would reach past the work area it is pulled back: its right
  edge to the work area's, its bottom to 4 pixels above the work area's
  (owner at 604,408 on 1024x768 with a work area of 1024x720 -> 453,292;
  owner at 1500,720 on 1920x1080, work 1920x1032 -> 1349,604).
* An item dialog comes up at the same corner. At its first
  OnFolderChange (not visible yet) it is 664 x 510 there, pulled into the
  work area as the Explorer-style dialog is. Shown, it is half the screen
  each way but 625 x 480 at least: 625 x 480 on 1024x768, 960 x 540 on
  1920x1080, the same for Open and Save and with any owner (also one
  smaller than the dialog). Where that size reaches past the work area
  the dialog is moved back to the work area's very edge (owner at
  1500,720 on 1920x1080: first 1256,518, shown 960,492).
* Its smallest size (WM_GETMINMAXINFO, and what SetWindowPos to 100 x 100
  gives): 625 x 182 for Save, 625 x 306 for Open; the largest the work
  area. The Explorer-style dialog's smallest size is the size it came up
  with (also after a hook made it larger).
* A placement is kept when the dialog closes, also when it is cancelled:
  a dialog sized to 700 x 500 at 10,10 comes up there the next time, for
  Open as for Save, with the same owner and with none; with another owner
  it keeps the size and comes up at that owner's corner. It belongs to
  the program's file name: each renamed copy started from the first-time
  size. With IFileDialog::SetClientGuid the placement belongs to the
  GUID, whatever the program is called (the copy run at 1920x1080 found
  the 640 x 480 at 200,150 the 1024x768 copy had left); a new GUID is a
  first time again, and the placement without a GUID is not touched.
* GetSaveFileNameW without a hook or template shows the item dialog (the
  same sizes and places).
* The Explorer-style dialog's File name is cmb13 (0x47C, a ComboBoxEx32
  holding a ComboBox holding an Edit); there is no edt1 (0x480). lst1
  (0x460) is there, hidden, where the folder view is. The types (cmb1)
  are 28 below File name. "Open as read-only" (chx1) is there in a Save
  As dialog but never shown, with or without OFN_HIDEREADONLY, and takes
  no row; in an Open dialog without OFN_HIDEREADONLY it is shown below
  the types and the rows above are 29 higher up.
* A hook's WM_INITDIALOG comes before the dialog is visible, with the
  dialog already at its place and the hook's own dialog 0 x 0 at the file
  dialog's client corner. MoveWindow of the file dialog from there (a row
  taller, a pixel wider) leaves every standard control where it was and
  the dialog at its corner; the dialog is shown at that size, which is
  then its smallest. Sized later by 100 x 50 (OFN_ENABLESIZING), the list
  grows by that, File name and the types widen by 100 and move down by
  50, the buttons move right and down, and the controls the hook made in
  the file dialog move down by 50 without widening.

Tests that replay it: `filedlg_place_tests.rs` (each first-time round's
place and size from the kept lines), `filedlg_item_tests.rs` (OTW's
dialogs: an item dialog's size, place and controls; the Explorer-style
dialog's place; File name as cmb13 and the hook that grows the dialog by
a row; no Read only box in Save As), both in
`crates/otw-win32-core/src/win32/`.

Not in OTW: kept placements (every dialog is a first one), the item
dialogs' smallest size, the Explorer-style dialog's own size (OTW's
dialog is its own, smaller one).
