---
program: filedlg2314.c
issues: [2314, 2315, 2316]
prints: "Which folder a file dialog opens in when the program names none: the item dialogs (IFileOpenDialog, IFileSaveDialog; first time, after a file was chosen, after a cancelled dialog, with SetFolder, SetDefaultFolder, SetClientGuid and ClearClientData, from another program) and GetOpenFileNameW / GetSaveFileNameW with and without a hook (lpstrFile with a path, lpstrInitialDir given once and again, a current directory with and without a file of the type). What a placement left by an item dialog does with another owner, with an owner that moved, for Open after Save As and the other way round, and in the program started again. The Explorer-style dialog's controls with and without the Read only box and Help, its combo boxes' measures, and what File name's list (cmb13) holds"
kept_as:
  - crates/otw-win32-dialogs/src/win32/testdata/filedlg2314-windows.txt
  - crates/otw-win32-dialogs/src/win32/testdata/filedlg2315-windows.txt
  - crates/otw-win32-dialogs/src/win32/testdata/filedlg2316-windows.txt
---

# filedlg2314: `filedlg2314.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `filedlg2314.c` (`cl /MT filedlg2314.c user32.lib gdi32.lib ole32.lib uuid.lib comdlg32.lib shell32.lib advapi32.lib comctl32.lib`), 64-bit, run by `filedlg2314.yml` on branch `ci-2314`, Windows Server 2025 and 2022 in a matrix | Each round shows one dialog. A second thread waits for its window (told by the first OnFolderChange or CDN_INITDONE, else found among the thread's windows), prints what the round is about 1.2 s after it is visible, and closes it with WM_CLOSE, or accepts it with WM_COMMAND IDOK from its default button (the name was given before it came up). Each group of rounds runs from a copy of the program with a name of its own, since what Windows keeps belongs to the program's file name; `folder2`, `place-again`, `initdir-again` and `kind-again` are a second copy or the same copy started again. The probe makes its folders itself: `C:\fd2314\a`, `b`, `c` (a text file in each), `cwd-txt` (a text file) and `cwd-empty`. | `crates/otw-win32-dialogs/src/win32/testdata/filedlg2314-windows.txt` (Server 2025's: the folder each dialog of the groups `folder`, `folder2`, `classic`, `classic-empty`, `nohook`, `initdir`, `initdir-again` and `initdir2` opened in; whole lines of the output); `crates/otw-win32-dialogs/src/win32/testdata/filedlg2315-windows.txt` (where each item dialog of the groups `place`, `place-again`, `kind`, `kind-again`, `kind2` and `kind3` came up and was closed, after `filedlg2253.c`'s rounds seq-1 to seq-9 of run 51858480066); `crates/otw-win32-dialogs/src/win32/testdata/filedlg2316-windows.txt` (the groups `controls`, `names` and `names2`: the Explorer-style dialog's controls and File name's list) |

Run 51863868633 (2026-12-26), branch `ci-2314`, is the one kept. (Runs
51862182733 and 51862919247, the same day, were the probe with fewer
groups; what they printed of the groups they had is the same.) Server
2025 and 2022 gave the same lines but for the work area's height (720
and 728 of 768) and the places that follow from it. The runner is at
96 DPI.

What it settled about folders (#2314):

* An item dialog that was given no folder opens in the user's Documents
  the first time. After a file was chosen it opens in that file's
  folder, Open as Save As (they share it). A dialog that was cancelled
  leaves nothing, wherever it was looking. SetFolder's folder is always
  where it opens; SetDefaultFolder's only while nothing is kept. A whole
  path given to SetFileName does not move the dialog (it opens where it
  would without it) and is what is chosen.
* What is kept belongs to the program's file name: another program
  starts in Documents. With SetClientGuid it belongs to the GUID,
  whatever the program, and is apart from the program's own (which a
  dialog with a GUID neither reads nor changes).
* ClearClientData answers E_FAIL (0x80004005) before Show, with a GUID
  and without. With a GUID the folder kept under it is gone (then and in
  the next dialog); the placement kept under it is not. Without a GUID
  nothing is forgotten.
* GetOpenFileNameW / GetSaveFileNameW without a hook or template (the
  item dialog's look) share the item dialogs' folder of the program:
  either leaves it for the other. They open in the folder lpstrFile
  names, else in lpstrInitialDir (every time), else where a file was
  last chosen, else in the current directory when it holds a file of
  the type shown (`*.txt` there), else in Documents.
* With a hook (the Explorer-style dialog) the folder kept is another
  one, of the program's hooked dialogs only: an item dialog after them
  still opens in Documents, and a hooked dialog after item dialogs is a
  first one. They open in the folder lpstrFile names; else, with no
  lpstrInitialDir, where a file was last chosen, the current directory
  when it holds a file of the type, Documents. With an lpstrInitialDir
  they open there, except that the lpstrInitialDir the program gave
  first, given again, opens where a file was last chosen instead - until
  the program gives another one: from then on every lpstrInitialDir is
  taken as it is (the first one too). A program started again starts
  this anew. OFN_NOCHANGEDIR keeps the current directory; without it the
  current directory follows the file chosen.

Not measured: old-style dialogs (a hook or template without
OFN_EXPLORER), a current directory holding files of another type only,
a dialog without any file types.

What it settled about kept places (#2315; the probe moves a dialog with
SetWindowPos and closes it with WM_CLOSE, so every one was cancelled):

* Every item dialog leaves its window's place and size as it closes,
  and the next one of the same program (file name) or client GUID comes
  up with that size. It survives the program: `place-again` and
  `kind-again` are the same copies started again.
* The corner is kept too when the dialog has no owner, or when its
  owner's window is where the owner of the dialog that left the place
  was (`place-3`: an owner in the same place with another size counts
  as the same; `place-4`, `-7`, `-8`: moved by 40, 10 or 20 pixels it
  does not; `place-m`: the same owner window, moved, does not). Else the
  dialog comes up at its owner's client corner as a first one does (as
  a window of 664 x 510 pulled into the work area, then inside it at its
  own size: `place-5`, `place-n3`, seq-9), also after a dialog without
  an owner left the place (`place-n1`).
* Open and Save As share the place, except that a Save As closed low
  leaves its place apart: after Save As closed 300 high (`k3`), Open
  still came up as the earlier 400 high one (`k4`) and Save As as the
  300 one (`k5`); an Open moved after that left Save As its own place
  (`k7`); a Save As closed 400, 410 or 330 high was Open's place too
  (`k2`, `o2`, `o4` the other way). Measured as apart: 200, 250 and 300
  high; as shared: 330 and higher. OTW takes Open's least height, 306,
  as the line; nothing between 300 and 330 was measured.
* ClearClientData leaves the place (`k11`, `k12`, `again-3`, `again-4`).
* WM_GETMINMAXINFO (filedlg2253.c): ptMinTrackSize 625 x 182 for Save
  As and 625 x 306 for Open, ptMaxTrackSize the work area's size.

What it settled about the Explorer-style dialog (#2316; GetOpenFileNameW
/ GetSaveFileNameW with a hook, 96 DPI, the font MS Shell Dlg -11):

* The window is 571 x 424, its client area 555 x 385; an Open dialog
  that shows the Read only box without Help is 571 x 421 (555 x 382).
* Without a third row (Save As without Help; Open with OFN_HIDEREADONLY
  and no Help; with OFN_ALLOWMULTISELECT the same): Look in's label
  (stc4) 6,11 86 x 13, Look in (cmb2) 99,7 261 x 22, the list (lst1,
  hidden under the folder view) 99,36 450 x 283, File name's label
  (stc3) 101,333 87 x 13, File name (cmb13) 195,328 246 x 22, the
  types' label (stc2) 101,359, the types (cmb1) 195,356 246 x 21, Open /
  Save 474,328 75 x 23, Cancel 474,354. The Read only box (chx1,
  195,353 240 x 13) and Help (474,354) are always there, hidden.
* With a third row (the Read only box shown, or OFN_SHOWHELP; Save As
  never shows the box, #2253): the list is 254 high and File name, the
  types, Open and Cancel are 29 higher (299, 327, 299, 325); the box
  and Help stay at 353 and 354.
* cmb13 is a ComboBoxEx32 (style CBS_DROPDOWN | CBS_AUTOHSCROLL,
  extended style 0x40, no image list) holding a ComboBox with the same
  id and that an Edit with the same id (198,333 224 x 14); its field is
  16 high. The label says "Save &in:" in Save As.
* Beside these Windows has a toolbar right of Look in (372,7 120 x 23,
  id 0x440), a bar of places left of the list (6,36 87 x 338, id 0x4A0),
  and the folder view (SHELLDLL_DefView, id 0x461) over lst1.
* File name's list is empty (CB_GETCOUNT 0) until it is dropped; then
  it holds whole paths of the files chosen lately in file dialogs, the
  latest first: of every program of the user's, of item dialogs and of
  hooked ones alike, a file chosen again once, at the front; only those
  the type shown lists (`*.txt`: no `two.log`; `*.*`: all); 20 at most
  (`m5`, after 27 more were chosen).

Not measured: other DPIs, a dialog with OFN_ENABLESIZING beyond what
`filedlg2253.c` printed, how many files Windows keeps in all.

Tests that replay it: `filedlg_folder_tests.rs` (every kept round shown
in OTW in its order, the folder compared), `filedlg_kept_tests.rs`,
`filedlg_place_tests.rs` (every kept place), `filedlg_placed_tests.rs`,
`filedlg_layout_tests.rs` (every kept dialog's controls, File name's
list round by round), all in `crates/otw-win32-core/src/win32/`.
