---
program: filedlg2408.c
issues: [2408, 2360]
prints: "What the Explorer-style GetOpenFileNameW / GetSaveFileNameW dialog (the one a hook gets) does that filedlg2361.c left open, in groups: lookin (Look in's rows and where each is drawn, what the hook hears on each step, CDM_GETFILEPATH in each place, the places' item ID lists, the Date modified column), rename (a new folder given a name that is there or cannot be: the box, its buttons, what each answer leaves), more (Up and Backspace into folders shown before and not), kept and kept-again (the place and size a dialog closes with and the next comes up with)"
kept_as:
  - crates/otw-win32-dialogs/src/win32/testdata/filedlg2408-windows.txt
---

# filedlg2408: `filedlg2408.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `filedlg2408.c` (`cl /MT filedlg2408.c user32.lib gdi32.lib ole32.lib uuid.lib comdlg32.lib shell32.lib comctl32.lib`), 64-bit, run by `filedlg2408.yml` on branch `ci-2408` once per group (each from a copy of the program named after the group; kept-again from kept's copy, so it is the same program started again), Windows Server 2025 and 2022 in a matrix | Each round shows one dialog; a second thread waits for its window, asks it and its controls with messages, presses and types, answers the boxes that come up, prints, and closes it | `crates/otw-win32-dialogs/src/win32/testdata/filedlg2408-windows.txt`: lines of all five groups of Server 2025 (its first line says what was left out) |

Run 51937773967 (2026-12-26), branch `ci-2408`, is the one kept. (Run
51936917811, the same day, was the first: its group rename stopped at
the box that comes back after Try Again, and Backspace was posted with
the focus not in the list; its groups lookin and kept gave the same
lines.) Server 2025 and 2022 gave the same lines but for the first place
("Home" on 2025; "Quick access" on 2022, which says CDN_FOLDERCHANGE and
CDN_SELCHANGE when clicked), the boxes' sizes and places, counts of
items and item ID lists' sizes. The runner is at 96 DPI, its time zone
UTC, its user's formats `M/d/yyyy` and `h:mm tt`.

What it settled (#2408):

* The list has no `..` entry. Backspace in the list (the key itself,
  and WM_KEYDOWN posted to the list view with the focus there) goes up as
  the Up button does.
* Look in is an owner-drawn ComboBox (style 50010213, items 16 high)
  whose rows are drawn 10 pixels further right per level (3, 13, 23 ...).
  It comes up with Recent Items and Desktop at the left, and under
  Desktop the chain to the folder shown: This PC, the drive, each folder.
  A place or folder shown later is added with what leads to it, each new
  row as the first under the row above it (Home, then Libraries before
  it, then Network before that; another folder's chain under its drive
  before the chain that was there). Nothing is taken out, and only the
  drives walked through are rows. The user's Documents, shown by its
  path, is a row under Desktop itself, and Up from it goes to the
  Desktop.
* A place's item ID list is `14 00 1f <byte> <GUID> 00 00`, the byte
  0x40 for Home, 0x54 Libraries, 0x50 This PC, 0x58 Network; the
  Desktop's is `00 00`.
* CDM_GETFILEPATH says -1 in Home, Libraries and Network, with a name
  typed or not (CDM_GETSPEC says the name); the first drive's root in
  This PC; the Desktop folder's path (and the name) in the Desktop.
* A place clicked that is above the folder shown comes up with what
  leads to that folder selected, and the hook hears CDN_SELCHANGE after
  CDN_FOLDERCHANGE: the drive in This PC, This PC in the Desktop.
* Up tells the hook CDN_FOLDERCHANGE and (the folder left being listed)
  CDN_SELCHANGE. Into a folder that had not been shown before it says
  CDN_FOLDERCHANGE a second time after them: the first walk up from
  `Desktop\fd2408sub\inner` gave three notifications per folder up to
  `C:\Users` and two from `C:\` (shown before) on; in group more, a
  program started later, `C:\fd2408\b\c`, `b` and `C:\fd2408` gave three,
  the same walk again two, and the Desktop's folders that group lookin
  had shown two. So it is kept per user across programs, taken to be the
  shell's memory of each folder's view. Two things do not fit and are
  not OTW's: Documents and its folders never gave the third, and the
  Desktop's folders gave it again when gone to a second time (their item
  ID list was then the shell's Desktop's, 232 bytes for 561).
* Date modified is the short date, a space and the short time
  (`3/5/2024 2:07 PM`), with U+200E before each number of the date and
  U+200F U+200E before the time.
* A new folder named as a folder that is there (in any case of
  letters): a box "Confirm Folder Replace" owned by the dialog, with
  Yes (id 6, the default) and No (id 2), a hidden box for "all items"
  and a hidden link. Yes puts the folder into the other: it is gone, the
  other is selected, the hook hears CDN_SELCHANGE. No, or the box
  closed: the folder stays "New folder", selected. Named as a file that
  is there: "Rename Folder" with Try Again (id 4, the default) and
  Cancel (id 2); Try Again brings the box again, Cancel keeps the name.
  A name with `?`: "Rename" with OK; the name is kept. After each the
  focus is the list view's and the dialog is still up.

What it settled (#2360):

* Every such dialog leaves its window's rectangle as it closes,
  cancelled or with a file chosen, sizable or not, with the bar of
  places or not, with the short OPENFILENAME or not; Open and Save As
  share it; it is there after the program started again.
* A sizable one (OFN_ENABLESIZING; without the bar of places and
  without a hook also without it) comes up with the size left, no
  smaller either way than its own least size (500 x 400 left by the
  dialog without the bar: 571 x 424 with it), its controls placed for
  that size; at the place left when it has no owner or its owner's
  window is where the last one's was, else at its owner's client area's
  corner.
* One that cannot be sized comes up at its own size and place whatever
  was left, and leaves that.

Not asked: a file renamed to a name that is there; a dialog with a
template after a kept size; the boxes' own texts are Microsoft's and are
not kept.
