---
program: prndlg2643.c
issues: [2643]
prints: "COMDLG32's PrintDlg, PrintDlgEx, PageSetupDlg, FindText and ReplaceText (W and A): what each refuses and with which error, PD_RETURNDEFAULT and PSD_RETURNDEFAULT with the DEVMODE and DEVNAMES blocks, the dialogs' controls with their ids and places, what OK, Cancel and the buttons write; GetJob of a job that is not there"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/prndlg2643-windows.txt
---

# prndlg2643: `prndlg2643.c`

`cl /nologo /W3 /MT prndlg2643.c` (x86 and x64), workflow
`prndlg2643.yml`, from the throwaway branch `ci-2643` (deleted). One
process a case, with a visitor that presses the dialog's buttons and closes
what is left.

## Runs

- 52501744516 (2026-12-29): did not build.
- 52502195597 (2026-12-29): PrintDlgExW(NULL) raised an access violation
  and dialogs that never ended hid later cases.
- 52548880574 (2026-12-29): Windows Server 2025 and Server 2022, each with
  its printer to PDF as the default printer. The kept lines are this run's.

What is kept is the same on both servers and in both widths, but for the
DEVMODE's fields (Server 2022's has DM_DEFAULTSOURCE too).

## What Windows does

- CommDlgExtendedError: NULL is 2, a wrong lStructSize 1, a window that is
  not one FFFF, a hook flag without a hook B. PrintDlg and PageSetupDlg
  take no owner; Find and Replace need one.
- PD_RETURNDEFAULT with an hDevMode is 1003. Pages out of the range, a
  range backwards and margins below the smallest are 1006. No text buffer
  is 4001 for FindText; ReplaceText needs both buffers, the second one's
  length may be 0.
- The blocks are moveable. A DEVNAMES' offsets are in characters: 4 and 13
  for W; for A 8 and 18, each string at an even place.
- PrintDlg with a hook shows the older dialog. OK writes the flags, the
  pages when they are chosen, the copies, the blocks and the DC; Cancel
  writes nothing. PD_COLLATE goes when there is one copy. The DEVMODE given
  back has one copy: nCopies has them.
- PrintDlgEx answers HRESULTs and leaves CommDlgExtendedError 0: a wrong
  size 80070057, no owner 80070006. The W function refuses a dwResultAction
  that is not 0, the A one does not look. Cancel is S_OK with action 0.
- Page Setup with neither unit flag takes the locale's and says so in
  Flags. Turned to landscape the margins turn too: the left one is the old
  bottom one. A text that is no number is a margin of 0.
- Find and Replace are modeless and leave the owner enabled. Cancel tells
  the owner FR_DIALOGTERM and none of what was typed since. A hook that
  answers 0 to WM_INITDIALOG leaves the dialog hidden.
- GetJob: levels 0 and 5 are 124, a job that is not there 87, a NULL buffer
  with a size 1784, a handle that is none 6.

## Not measured

- PrintDlgEx after Print: the runner's dialog never ended once the button
  was pressed. OTW does what the documentation says.
- PrintDlgExW's other refusals (page ranges with nowhere to put them, the
  start page, a DEVMODE with PD_RETURNDEFAULT) and the callback's calls: the
  probe's dwResultAction was not 0, which came first.
