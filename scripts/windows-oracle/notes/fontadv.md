---
program: fontadv.c
issues: [888, 885, 886, 887]
prints: "the widths GDI gives the fonts OTW ships, loaded from fonts/ (AddFontResourceEx): for 17 faces and 46 LOGFONT ..."
kept_as:
  - crates/otw-win32-core/src/win32/ttfont/testdata/fontadv-windows.txt
---

# fontadv: `fontadv.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `fontadv.c` | the widths GDI gives the fonts OTW ships, loaded from `fonts/` (AddFontResourceEx): for 17 faces and 46 LOGFONT heights (an em and a cell, 8 to 48), TEXTMETRIC and GetCharWidth32W of ASCII (U+00A0..U+017F too for three faces), two strings' GetTextExtentPoint32W, and whether GetCharWidthI, GetCharABCWidthsW, GetGlyphOutlineW, GetCharWidthFloatW and each lfQuality say the same (#888) | `crates/otw-win32-core/src/win32/ttfont/testdata/fontadv-windows.txt` (compared by `ttfont/advance_tests.rs`) |

Runs 50387996624, 50391862712, 50394543470, 50402897363, 50404809600 and
50410055111 (2026-12-18, Windows Server 2025, this workflow on branch `ci-888`):
#888, #885, #886, #887. `fontadv.c` (the first two; the second's output
is kept, and the last run printed the same): GDI's widths are what each
glyph's TrueType program leaves between its phantom points, not the
design widths scaled and rounded (DejaVu Sans 16: `T` 9 for 9.77, `i` 3
for 4.45, `m` 15 for 15.59); GetCharWidth32W, GetCharWidthI,
GetTextExtentPoint32W, GetCharABCWidthsW's sums, GetGlyphOutlineW's cell
increment and GetCharWidthFloatW agree, and so does every lfQuality but
CLEARTYPE_NATURAL_QUALITY. DejaVu Sans Oblique showed how Windows reads
DELTAP and DELTAC: pairs sorted by size, searched by halves and then one
by one until a pair for a larger size (`tthint.rs`).
LABELS and LABELS6 (from the third on, the third and fourth built on the
runner with `cl` to try checks out): a status bar's and a tool tip's
font, heights and margins, TTM_ADJUSTRECT, BCM_GETIDEALSIZE of every
kind of button in two fonts, LVSCW_AUTOSIZE and LVSCW_AUTOSIZE_USEHEADER
with and without a border, a list toolbar's buttons with and without
images, and the task dialog (its windows, what TaskDialog and
TaskDialogIndirect return, its callback's notifications in order). The
last two runs, with the binaries built by
`scripts/build-labels-guest.sh`: LABELS 106 checks and LABELS6 151, 0
failed; USP and USP32 494, 0 failed; MIRROR and MIRROR32 164, 0 failed.
