---
program: filedlg2314.c
issues: [2314, 2315, 2316]
prints: "Which folder a file dialog opens in when the program names none: the item dialogs (IFileOpenDialog, IFileSaveDialog; first time, after a file was chosen, after a cancelled dialog, with SetFolder, SetDefaultFolder, SetClientGuid and ClearClientData, from another program) and GetOpenFileNameW / GetSaveFileNameW with and without a hook (lpstrFile with a path, lpstrInitialDir given once and again, a current directory with and without a file of the type). What a placement left by an item dialog does with another owner, with an owner that moved, for Open after Save As and the other way round, and in the program started again. The Explorer-style dialog's controls with and without the Read only box and Help, its combo boxes' measures, and what File name's list (cmb13) holds"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/filedlg2314-windows.txt
---

# filedlg2314: `filedlg2314.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `filedlg2314.c` (`cl /MT filedlg2314.c user32.lib gdi32.lib ole32.lib uuid.lib comdlg32.lib shell32.lib advapi32.lib comctl32.lib`), 64-bit, run by `filedlg2314.yml` on branch `ci-2314`, Windows Server 2025 and 2022 in a matrix | Each round shows one dialog. A second thread waits for its window (told by the first OnFolderChange or CDN_INITDONE, else found among the thread's windows), prints what the round is about 1.2 s after it is visible, and closes it with WM_CLOSE, or accepts it with WM_COMMAND IDOK from its default button (the name was given before it came up). Each group of rounds runs from a copy of the program with a name of its own, since what Windows keeps belongs to the program's file name; `folder2`, `place-again`, `initdir-again` and `kind-again` are a second copy or the same copy started again. The probe makes its folders itself: `C:\fd2314\a`, `b`, `c` (a text file in each), `cwd-txt` (a text file) and `cwd-empty`. | `crates/otw-win32-core/src/win32/testdata/filedlg2314-windows.txt` (Server 2025's: the folder each dialog of the groups `folder`, `folder2`, `classic`, `classic-empty`, `nohook`, `initdir`, `initdir-again` and `initdir2` opened in; whole lines of the output) |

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

Tests that replay it: `filedlg_folder_tests.rs` (every kept round shown
in OTW in its order, the folder compared), `filedlg_kept_tests.rs`, both
in `crates/otw-win32-core/src/win32/`.
