---
program: uspprobe.c
issues: [812, 889]
prints: "#812 and #889. uspprobe.c's fifth round (gcpshape, gcp clusters, marks5): each item of Hebrew with points and ..."
kept_as: []
---

# uspprobe-812: `uspprobe.c`

Runs 50468559694 and 50469329291 (2026-12-19, Windows Server 2025
10.0.26100.34034, a trimmed copy of this workflow on branch `ci-812`,
`cl /nologo /W3 uspprobe.c usp10.lib gdi32.lib user32.lib`, run as
`uspprobe.exe ..\..\fonts fifth` and `... sixth`): #812 and #889.
`uspprobe.c`'s fifth round (`gcpshape`, `gcp clusters`, `marks5`): each
item of Hebrew with points and Arabic with lam-alef and harakat shaped
with SCRIPT_STATE's fGcpClusters off and on, in visual and logical order,
by ScriptShape and ScriptShapeOpenType, in DejaVu Sans, Tahoma,
Liberation Sans and on the System font: glyphs, clusters, SCRIPT_VISATTRs,
ScriptPlace's advances and offsets and ScriptCPtoX are the same with the
flag as without (450 pairs), and they are not GetCharacterPlacementW's
lpOrder (lam, fatha, alef: clusters 1 1 1, GCP_REORDER's lpOrder 1 0 0).
The sixth round (`stateitems`, `markclass`, `marks6`): ScriptItemize
copies each flag of the state into its items when the text has levels and
drops all but fDigitSubstitute from text that is all left to right at
level 0; fGcpClusters changes no item. The marks: U+0300 to U+036F,
U+0485, U+0486, U+1AB0 to U+1ACE, U+1DC0 to U+1DFF, U+20D0 to U+20F0 and
U+FE20 to U+FE2D join the letter, digit or punctuation before them in an
item of script 73, left to right unless a right-to-left letter is before
it; after a space they are Latin letters, the space with them; the titlo
and its like (U+0483, U+0484, U+0487 to U+0489, U+2DE0 to U+2DFF, U+A66F
to U+A67D but U+A673, U+A69E, U+A69F, U+FE2F) are Latin characters;
Arabic marks join a letter of another script as U+0301 does, Hebrew
points never. ScriptItemizeOpenType makes no item of script 73 for a
letter and its mark (`tags5` lines of the first run, not kept).
