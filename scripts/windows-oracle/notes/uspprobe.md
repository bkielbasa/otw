---
program: uspprobe.c
issues: [829, 816, 817, 833, 853, 850, 852, 851, 849, 865, 869, 867, 868, 812, 889, 911, 912, 913]
prints: "Uniscribe and GDI's complex text, printed for a few fonts (Tahoma, Segoe UI, the System font, and OTW's ..."
kept_as:
  - crates/otw-win32-core/src/win32/lpk.rs
  - crates/otw-win32-core/src/win32/misc.rs
  - crates/otw-win32-dwrite/src/win32/usp10/testdata/
  - crates/otw-win32-dwrite/src/win32/usp10/testdata/marks-windows.txt
  - crates/otw-win32-dwrite/src/win32/usp10/testdata/state-windows.txt
  - crates/otw-win32-dwrite/src/win32/usp10/testdata/tags911-windows.txt
  - crates/otw-win32-dwrite/src/win32/usp10/testdata/circle913-windows.txt
  - crates/otw-win32-dwrite/src/win32/usp10/testdata/joiners912-windows.txt
  - crates/otw-win32-core/src/win32/testdata/justify849-windows.txt
  - crates/otw-win32-core/src/win32/testdata/kashida833-windows.txt
  - crates/otw-win32-dwrite/src/win32/usp10/testdata/letter849-windows.txt
---

# uspprobe: `uspprobe.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `uspprobe.c` | Uniscribe and GDI's complex text, printed for a few fonts (Tahoma, Segoe UI, the System font, and OTW's DejaVu Sans, Carlito, Caladea and Liberation Sans loaded from `fonts/`): ScriptItemize(OpenType)'s items through bidi controls, ScriptShape/Place(OpenType) with tags and feature ranges, the SCRIPT_STATE flags, ScriptBreak of Thai, digit substitution, ScriptJustify and SSA_FIT, SSA_HOTKEY's edges and underline, the edges and hits inside clusters, kashida; TextOutW of bidi controls, ETO_RTLREADING/TA_RTLREADING/DT_RTLREADING of Latin text, ETO_PDY, DrawTextW's prefix underline and kerning, and GetCharacterPlacementW with each GCP_ flag, on a raster font too; ScriptJustify of made-up classes and advances (`sj` lines: thousands of them), a letter and its mark on a raster font, ScriptItemize with fNumericOverride drawn, and of letters with combining marks (`uspprobe.exe FONTS fourth` runs that round alone); ScriptShape with SCRIPT_STATE's fGcpClusters beside GetCharacterPlacementW, and more marks' items (`fifth`); the state each item carries, and every mark's items after a letter, a digit, a space and alone (`sixth`); the kashida rule's rounds (`seventh`, `eighth`: more `sj` lines, with fDiacritic and fZeroWidth in child processes, SSA_FIT and GCP_KASHIDA by every width, every Arabic letter's class in each form, ScriptTextOut's kashidas) (#829, #816, #817, #833, #853, #850, #852, #851, #849, #865, #869, #867, #868, #812, #889, #911, #912, #913) | inline, in the tests of `crates/otw-win32-dwrite/src/win32/usp10*` and `crates/otw-win32-core/src/win32/{lpk,misc}.rs`, each citing its run; the fifth and sixth rounds' lines in `crates/otw-win32-dwrite/src/win32/usp10/testdata/` (`marks-windows.txt`, `state-windows.txt`) and the ninth's (`tags911-windows.txt`, `circle913-windows.txt`, `joiners912-windows.txt`), replayed by `usp10/tests.rs`, `state_tests.rs` and `usp_guest_tests.rs`; the kashida rounds' lines in `crates/otw-win32-core/src/win32/testdata/{justify849,kashida833}-windows.txt` and `crates/otw-win32-dwrite/src/win32/usp10/testdata/letter849-windows.txt` |

Runs 50312675457, 50315332375, 50325078160, 50328168861 and 50331373638
(2026-12-18, Windows Server 2025 10.0.26100, this workflow on branch
`ci-829`, `cl uspprobe.c usp10.lib gdi32.lib user32.lib`, run as
`uspprobe.exe PATH\fonts`): #829, #816, #817 and #833. The first ran the
USP guest as it was (256 checks, 28 failed on Windows); the last ran it
with its checks changed to what Windows does (USP and USP32: 267 checks,
0 failed).
