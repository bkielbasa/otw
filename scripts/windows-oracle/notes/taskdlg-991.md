---
program: taskdlg.c
issues: [991, 992]
prints: "round 991, #991 and #992. The width a task dialog's height asks is ⌊5 ⌊√(210 h)⌋ / 3⌋ pixels, exactly, for ..."
kept_as: []
---

# taskdlg-991: `taskdlg.c`

Run 50504412777 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022 10.0.20348, a workflow of its own on branch `ci-991` with both
images, built as above; run as `taskdlg.exe ..\..\fonts T`): round 991,
#991 and #992. The width a task dialog's height asks is
⌊5 ⌊√(210 h)⌋ / 3⌋ pixels, exactly, for each of the 455 heights from 191
to 681 that one to three lines of the main instruction, lines of the
content and radio buttons make, on both images (the Server 2025 lines
are kept); a dialog too high for the work area takes the width of the
height it would have had.

Run 50505114731 (the same, again, without the heights) is the #991 part
kept in `taskdialog-windows.txt`. No task dialog's window is higher than
the work area (client 681 in 720, 689 in 728); content higher than what
is too much scrolls in a panel of its own, its text 17 narrower and a
scroll bar beside it, the rest moved up; otherwise the whole client area
scrolls, laid out 17 narrower, the bar along its right edge. The arrows
scroll 10, a page the bar's page. In a plain dialog a SysLink answers
WM_GETDLGCODE with DLGC_STATIC, and with a Tab's MSG DLGC_WANTTAB too
while it has a link to go on to (Shift held: backwards), with a Return's
DLGC_WANTMESSAGE, so Tab walks its links and Return tells NM_RETURN; a
SysLink without WS_TABSTOP is passed over. A task dialog's Tab goes OK,
Cancel, the footer's link, the content's links, OK; Shift+Tab goes into
the content's first link and out again; Return on a link tells
TDN_HYPERLINK_CLICKED.
