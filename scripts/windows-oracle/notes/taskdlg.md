---
program: taskdlg.c
issues: [908, 906, 907, 959, 960, 961, 992, 991]
prints: "comctl32 version 6's BCM_GETIDEALSIZE of BS_MULTILINE buttons by the SIZE given, of split buttons, buttons ..."
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/taskdialog-widths-windows.txt
  - crates/otw-win32-comctl/src/win32/testdata/taskdialog-windows.txt
---

# taskdlg: `taskdlg.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `taskdlg.c` | comctl32 version 6's BCM_GETIDEALSIZE of BS_MULTILINE buttons by the SIZE given, of split buttons, buttons with an image or an image list and command links, in DejaVu Sans 16 and 24 (#908); and task dialogs driven by their own messages and through their accessible objects (the expander and a link are no windows): the dialog's and its children's rectangles, styles and fonts, where its texts are, what its callback is told and what its messages answer (#906, #907) | the `ideal` lines: `crates/otw-win32-core/src/win32/testdata/button-ideal-windows.txt`; the dialogs: `crates/otw-win32-comctl/src/win32/testdata/taskdialog-windows.txt`. Round 959 (parts `9` and `W`): command links, notes, the shield and images of buttons (#959), SysLink alone and a task dialog's hyperlinks (#960), and how wide a task dialog is made (#961) | round 959's `r959 b` and `r959 ink` lines: `button-ideal-windows.txt`; its `r959 l` lines and dialogs 900 to 905: `taskdialog-windows.txt`; dialog 950 and the `r959 w` lines: `crates/otw-win32-comctl/src/win32/testdata/taskdialog-widths-windows.txt`. Round 991 (part `T`): the width of every height (#992), task dialogs too high for the work area, and Tab and Return through SysLinks in a plain dialog and a task dialog (#991) | the `r992 h` lines: `taskdialog-widths-windows.txt`; the `r991` lines: `taskdialog-windows.txt` |

Runs 50480684908, 50481261240 and 50482663237 (2026-12-19, Windows Server 2025
10.0.26100.34034, a workflow of its own on branch `ci-906`: `cl /nologo /W3
taskdlg.c comctl32.lib user32.lib gdi32.lib uxtheme.lib oleacc.lib ole32.lib
oleaut32.lib`, run as `taskdlg.exe ..\..\fonts`): #906, #907, #908. The
second run added the "ideal more" lines and the dialogs numbered 100 and
up, and printed the first run's lines again unchanged; the third added
the dialogs from 115 (no main instruction, the parts together, buttons 12
apart in width) and printed the rest again unchanged: the second's `ideal`
lines and the third's dialogs are kept (of the accessible objects, the
ones shown and not deeper than the dialog's parts).
A BS_MULTILINE button given a width breaks its label as DrawText does with
DT_WORDBREAK | DT_EDITCONTROL and answers the widest line and the lines,
not the width given; a command link's ideal size is not explained yet (its
title is not measured in the font the button was given).
A task dialog's client area is 350 wide at 96 dpi, or 2 pixels for each
unit of cxWidth, or what its row of buttons needs; a button is its label
and 36 wide, 68 at least, and as wide as the widest button that needs no
more than 12 above it; the dialog is in the middle of the work area less
its frame's left and top, whether it has an owner or not. What is not
explained: the width with TDF_SIZE_TO_CONTENT (556 for the probe's long
content), with command links (540, 531, 410) and of dialog 118 (383).
