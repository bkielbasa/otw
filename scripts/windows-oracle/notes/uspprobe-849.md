---
program: uspprobe.c
issues: [812]
prints: "#849 and #833, the kashida rule. The fifth round (sj v5: 2000 class patterns with each glyph in turn twice as ..."
kept_as: []
---

# uspprobe-849: `uspprobe.c`

Runs 50468767157 and 50470916569 (2026-12-19, Windows Server 2025
10.0.26100, a trimmed copy of this workflow on branch `ci-849`, run as
`uspprobe.exe PATH\fonts fifth` and `... sixth`; the two rounds are
named `seventh` and `eighth` in `uspprobe.c` now, #812's being its fifth
and sixth): #849 and #833, the kashida rule. The fifth round (`sj v5`: 2000 class patterns with each
glyph in turn twice as wide; `sj r5`: 14000 random lines) showed what the
26 were: where no kashida is used (iMinKashida 0, less than a kashida to
share, or no kashida point) the blanks' limit is three times the average
advance of the blanks, the characters and the kashida points' takers, not
of every glyph with a class. Its last section (glyphs with fDiacritic and
fZeroWidth) never ended and the run was cancelled: Windows' ScriptJustify
does not return for a blank that is a diacritic before a KASHIDA or SEEN
glyph when no kashida is used (`c 513 14 0 a 17 16 17 dx 89 min 0`). The
sixth round runs those lines in child processes it ends after 20 s
(`sj6`, ` HANG`: 20 of 10000), narrower lines (`sj n6`), SSA_FIT and
GCP_KASHIDA of eight lines 1 to 120 wider in three fonts (`sweep5`, `gcp
sweep5`), every letter of the Arabic blocks alone, first, in the middle
and last (`letter6`), marks, joiners, punctuation and ligatures
(`classes6`), and ScriptTextOut with piJustify against the same glyphs
with kashida glyphs before the widened one (`drawn6`). What they settled
is in `lpk::kashida_points`, `lpk::justified_kashida`,
`lpk::insert_kashidas`, `usp10::with_kashidas` and
`usp10/arabic.rs`'s `justification`; kept:
`crates/otw-win32-core/src/win32/testdata/justify849-windows.txt` (2500
`sj` lines of rounds four to six), `kashida833-windows.txt` (336 joined
`sweep5` lines) and
`crates/otw-win32-dwrite/src/win32/usp10/testdata/letter849-windows.txt`
(254 `letter6` lines). Not explained: 261 of the 6517 `sj6` lines where
a glyph with fDiacritic has a class of its own (ScriptShape gives a mark
none), and ScriptTextOut's picture in DejaVu Sans with three kashidas or
more whose first is narrower (15, 16, 23, 30 wider; Tahoma's pictures
are the candidate's at every width).
