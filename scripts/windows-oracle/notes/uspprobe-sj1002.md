---
program: uspprobe.c
issues: [943]
prints: "(#943) ScriptJustify (iDx 89 or 34, iMinKashida 1 or 7) with two diacritics before a KASHIDA, SEEN or SEEN_M ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/justify1002-windows.txt
---

# uspprobe-sj1002: `uspprobe.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `uspprobe.c` rounds `sj1002`, `sj1002b`, `sj1002c` | (#943) ScriptJustify (iDx 89 or 34, iMinKashida 1 or 7) with two diacritics before a KASHIDA, SEEN or SEEN_M glyph and another word's point right before them, whose taker is the first diacritic too: every class of the point, the diacritics and the letter, the glyphs before, and words after the letter with and without a point; each line in a child process as `sj945` | `crates/otw-win32-core/src/win32/testdata/justify1002-windows.txt` (the 8274 lines in which two points share a taker), replayed by `lpk::tests::two_points_with_one_taker_are_windows` |

Runs 50510770440, 50511538084 and 50511844354 (2026-12-19, Windows
Server 2025 10.0.26100.34034, `uspprobe.exe FONTS sj1002`, `sj1002b`
and `sj1002c`, from a workflow of its own on the throwaway branch
`ci-1002`; 26424 lines, none hung): #943. Two kashida points with one
taker (the first diacritic before a KASHIDA, SEEN or SEEN_M, that the
word before them gives its width to as well): the second is no point
at all when it is in the line's last word, and a point whose share is
lost when another word follows.
