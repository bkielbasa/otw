---
program: uspprobe.c
issues: [866, 865, 869, 867, 868]
prints: "#866, #865, #869, #867, #868. uspprobe.c's fourth round (run 50362900312): ScriptJustify of made-up ..."
kept_as: []
---

# uspprobe-866: `uspprobe.c`

Runs 50362900312, 50367668728, 50375119556 and 50375896949 (2026-12-18,
Windows Server 2025 10.0.26100.34034, this workflow on branch `ci-866`):
#866, #865, #869, #867, #868. `uspprobe.c`'s fourth round (run
50362900312): ScriptJustify of made-up SCRIPT_VISATTRs and advances
(`sj` lines: named lines by every width, 6000 random lines, 30600 with
Arabic classes), GetCharacterPlacementW of letters with marks on the
System font (`gcp System marks`), fNumericOverride's items and how they
are drawn (`numeric`), the items of letters with combining marks
(`markitems`), and SSA_FIT by every width (`sweep`).
LABELS and LABELS6 (run 50367668728, then the last two with their final
checks): "AVATAR To office" in DejaVu Sans 16 is 128 wide by DT_CALCRECT
and 136 by GetTextExtentPoint32W, and each control's ink and item
rectangles say which it used. Run 50375119556 showed two things the
probe's lines had not: the blanks' limit is three times the average of
the glyphs that have a class (the USP guest's 400 made-up lines, 32 of
them otherwise wrong), and ScriptJustify answers S_FALSE when no glyph
takes the width. The last run (50375896949): USP and USP32 494 checks,
0 failed; LABELS 34 and LABELS6 35, 0 failed; MIRROR and MIRROR32 164,
0 failed. Kashida is still not used: the rule fitted to the `sj` lines
explains all but 26 of the 6000 random ones (#849, #833).
