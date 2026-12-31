---
program: fdplace2464.c
issues: [2464]
prints: "Where a program's first file dialog (IFileOpenDialog, GetOpenFileNameW with an Explorer-style hook and with an old-style one) comes up, by what its owner is: none, a top-level window, a child (sized, empty, hidden), hidden, minimised, maximised, partly off the screen, a popup, owned, message-only, the desktop, destroyed, another thread's, another process's; and where the next ones come up once the first was moved."
kept_as:
  - crates/otw-win32-dialogs/src/win32/testdata/fdplace2464-windows.txt
---

# fdplace2464: `fdplace2464.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `fdplace2464.c` (`cl /MT fdplace2464.c user32.lib gdi32.lib ole32.lib uuid.lib comdlg32.lib shell32.lib`), 64-bit, `fdplace2464.exe DIALOG OWNER` (`item`, `hook`, `old`; the owners as in the workflow), run by `fdplace2464.yml` on branch `ci-2464`, Windows Server 2025 and 2022 in a matrix | One dialog a run (the `again-` owners: a sequence), each from a copy of the program with a name of its own, for the place a dialog leaves belongs to the program's name: the owner's and its top-level window's place, then the dialog's | `crates/otw-win32-dialogs/src/win32/testdata/fdplace2464-windows.txt`, arranged by owner |

Run 52302020467 (2026-12-28), branch `ci-2464`. Server 2022 differs only
by its work area (728 high, not 720). The runner is at 96 DPI, 1024x768.

What it settled (#2464):

- A first dialog is not centred on its owner. Its corner is the client
  area's corner of the owner's **top-level window**, pulled back into the
  work area as filedlg2253 has it. A child window as owner (sized, 0x0,
  hidden) counts as the window it is in; hidden, message-only and owned
  windows, another thread's and another process's count like any other.
- A minimised owner is at -32000,-32000, so the dialog is pulled to 0,0.
  Without an owner, or with the desktop, it is at 0,0, an active window or
  not.
- The place a dialog leaves is good while the owner's top-level window is
  where it was: a child of it, or the child moved in it, changes nothing;
  another process's window likewise.
- An Explorer-style hook sees the dialog at its first place and its own
  size at WM_INITDIALOG and at CDN_INITDONE; the place and size an earlier
  one left are applied after CDN_INITDONE.
- The old-style dialog (418 x 257) comes up 54,39 from the owner's client
  corner (at 54,39 without one), pulled back alike, and keeps no place.
- With an owner that was destroyed, IFileDialog::Show answers 80070057
  and GetOpenFileNameW 0 with CommDlgExtendedError ffff; no dialog comes
  up.
