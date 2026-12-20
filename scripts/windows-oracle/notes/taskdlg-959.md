---
program: taskdlg.c
issues: [959, 960, 961]
prints: "round 959, #959, #960, #961. A command link measures its title in \"Segoe UI\" 16 pixels and its note in \"Segoe ..."
kept_as: []
---

# taskdlg-959: `taskdlg.c`

Runs 50496667160 and 50497380981 (2026-12-19, Windows Server 2025
10.0.26100, a workflow of its own on branch `ci-959`, built as above; run
as `taskdlg.exe ..\..\fonts 9` and `taskdlg.exe ..\..\fonts W`): round
959, #959, #960, #961.
A command link measures its title in "Segoe UI" 16 pixels and its note in
"Segoe UI" 12 whatever font it was given (the theme's BP_COMMANDLINK:
content margins 7 7 10 10, the arrow 20 x 20, the title #0078D7). Given
a width more than 40 (36 with the shield) its texts break into what is
left, a word too wide whole on a line but the text's last one cut to the
letters that fit, and it answers the wider of them and 40, no more than
the width given; given less, the width given. Its height is 10, the
title's lines of 21, a pixel and the note's lines of 15, 10; 41 at
least. The shield makes a push or split button 16 wider and answers
BCM_SETSHIELD with whether it was shown; BCM_SETNOTE is a command link's
only (others: 0, ERROR_NOT_SUPPORTED); BCM_GETNOTE copies what fits and
says the size needed (ERROR_INSUFFICIENT_BUFFER); BM_SETIMAGE answers
the image before.
A SysLink keeps its markup as its text, draws its links #0066CC and
underlined, sends NM_CLICK when a link is pressed and let go on it (not
on a press alone, a double click or a release elsewhere), NM_RETURN for
Return on its focused link; Tab moves through its links and answers 1
past the last. A task dialog's content and footer are SysLinks
(0x50000001) with TDF_ENABLE_HYPERLINKS, and its callback hears
TDN_HYPERLINK_CLICKED with the link's href ("" without one).
A task dialog without cxWidth is laid out 556 wide first, then made as
wide as its height there asks (about the square root of 576.8 times the
height less 4, and 4: a pixel off in one dialog of five) and laid out
again; TDF_SIZE_TO_CONTENT makes it as wide as its text, 20 and where
the text begins, up to 556; command links as wide as the widest link's
ideal width, and no dialog with them is wider than 540. Navigating to a
page with a default radio button tells the callback nothing of it; both
progress bar flags make a marquee; a progress bar is 10 above command
links.
