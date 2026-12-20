---
program: taskdlg.c
issues: [1010]
prints: "task dialogs too high for the work area: content with hyperlinks (a SysLink) scrolled in its panel and Tab ..."
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/taskdialog1010-windows.txt
---

# taskdlg-1010: `taskdlg.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `taskdlg.c` part `X` (round 1010) | task dialogs too high for the work area: content with hyperlinks (a SysLink) scrolled in its panel and Tab through it, expanded information (TDF_EXPANDED_BY_DEFAULT) too high in the content's and the footer's area, and the series of panels 20 to 49 high (#1010) | `crates/otw-win32-comctl/src/win32/testdata/taskdialog1010-windows.txt` |

Runs 50509448493 and 50509623542 (2026-12-19, Windows Server 2025
10.0.26100 and Server 2022 10.0.20348, built as above, run as
`taskdlg.exe ..\..\fonts X`, from a workflow of its own on branch
`ci-1010` with both images): round 1010, #1010. The second run's
Server 2025 output is kept, without the accessible objects of the
caption, the scroll bars' parts and the radio buttons R1 to R21; Server
2022's differs by its client area (689, so its panels are 8 higher). A
SysLink content (TDF_ENABLE_HYPERLINKS) scrolls in its panel as plain
content does: its window (in a CtrlNotifySink as high as it) moves by
the position, cut by the panel; Tab to a link out of sight does not
scroll. Expanded information shown in the content's area scrolls with
the content in one panel from the content's top (its place, 10 above
the information, without content) to the information's end; in the
footer's area (TDF_EXPAND_FOOTER_AREA) the whole client area scrolls. A
panel lower than 40 is none: with 40 or more the content scrolls in it,
with 39 or less the whole client area scrolls (the series: content of
40 and of 4 lines alike).
