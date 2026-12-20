---
program: uspprobe.c
issues: [943]
prints: "(#943) ScriptJustify with no kashida used (iMinKashida 0 or 200) of 6000 random lines in which a diacritic ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/justify1012-windows.txt
---

# uspprobe-sj1012: `uspprobe.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `uspprobe.c` round `sj1012` (`uspprobe.exe FONTS sj1012`) | (#943) ScriptJustify with no kashida used (iMinKashida 0 or 200) of 6000 random lines in which a diacritic with a blank's (even lines, no characters) or a character's class (odd lines), one or two before a KASHIDA, SEEN or SEEN_M, takes that letter's kashida; iDx 1 to 400; each line in a child process as `sj945` | `crates/otw-win32-core/src/win32/testdata/justify1012-windows.txt` (all 6000, and `sj60` lines 1006, 1908 and 2369), replayed by `lpk::tests::a_lost_diacritic_past_the_limit_is_windows` |

Run 50517668098 (2026-12-19, Windows Server 2025 10.0.26100.34034,
`uspprobe.exe FONTS sj1012`, from a workflow of its own on the throwaway
branch `ci-1012`; 6000 lines, none hung): #943. With no kashida used, a
diacritic with a blank's class that takes the kashida of the letter after
it: past the blanks' limit with no character, every blank has the limit
and the diacritic's goes with the rest to the other blanks; one with a
character's class counts among the characters for the rest's quarter
though it takes nothing. 291 of the lines differed from the rule before.
