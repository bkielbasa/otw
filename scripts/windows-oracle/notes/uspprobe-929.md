---
program: uspprobe.c
issues: [929, 930]
prints: "#929, #930 and #931. zero60: the uJustification ScriptShape gives zero-width characters (a joiner in a Latin ..."
kept_as: []
---

# uspprobe-929: `uspprobe.c`

Runs 50481723269 and 50483223736 (2026-12-19, Windows Server 2025
10.0.26100.34034, a trimmed copy of this workflow on branch `ci-929`,
`cl /nologo /W3 uspprobe.c usp10.lib gdi32.lib user32.lib`, run as
`uspprobe.exe ..\..\fonts justify60` and `... narrow60`): #929, #930 and
#931. `zero60`: the uJustification ScriptShape gives zero-width
characters (a joiner in a Latin, Cyrillic, Greek, digit or punctuation
item: none, fZeroWidth, a cluster of its own; every glyph of a control
item: SCRIPT_JUSTIFY_BLANK; a Hebrew item's joiner differs from font to
font: DejaVu Sans keeps a glyph in the letter's cluster, Tahoma and
Segoe UI drop it). `sj60`: 2400 ScriptJustify lines with a blank or a
character that is a diacritic before a KASHIDA, SEEN or SEEN_M, each in
a child process ended after a second without progress (215 never
returned: those where that blank is the only taker); 1000 narrower
lines with fDiacritic and fZeroWidth. `drawn60`: ScriptTextOut with
piJustify against every layout of kashida glyphs: the narrower kashida
is the last but one, and a space of an Arabic item gets none.
`nokashida60`: none of 42 faces on the runner has Arabic letters and no
kashida glyph, so what SSA_FIT and GCP_KASHIDA do with such a font
stays unmeasured. Kept in
`crates/otw-win32-core/src/win32/testdata/justify{929,930}-windows.txt` and
`crates/otw-win32-dwrite/src/win32/usp10/testdata/{zero60,drawn60}-windows.txt`.
