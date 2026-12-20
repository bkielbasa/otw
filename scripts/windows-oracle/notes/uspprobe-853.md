---
program: uspprobe.c
issues: [853, 850, 852, 851, 849, 833]
prints: "#853, #850, #852, #851, #849 and #833. uspprobe.c's third round: DrawTextW against TextOutW and ..."
kept_as: []
---

# uspprobe-853: `uspprobe.c`

Runs 50334625634, 50341476912 and 50343763129 (2026-12-18, Windows Server
2025 10.0.26100.34034, this workflow on branch `ci-853`, built and run
as above): #853, #850, #852, #851, #849 and #833. `uspprobe.c`'s third
round: DrawTextW against TextOutW and ScriptStringOut for Latin text
(`kern`), prefixes inside kerned pairs, ligatures and marked clusters
(`prefix`), ScriptCPtoX, ScriptXtoCP and the logical widths inside
clusters (`edges`), GetCharacterPlacementW on the System font (`gcp
System`, and `gcp System justify`: GCP_JUSTIFY by 1, 7, 13, 40 and 100),
ScriptItemize around digits with fDigitSubstitute and fNumericOverride
(`items3`), and kashida: each Arabic letter's uJustification in every
position (`letter`), ScriptJustify, SSA_FIT and GCP_KASHIDA of 60 words
(`kashida`; not yet used: #849, #833). The last run's USP and USP32:
470 checks, 0 failed.
look (so does OTW since #858).
