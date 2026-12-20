---
program: items979.c
issues: [983, 988]
prints: "ScriptItemize's items of \"a\", each BMP character but the surrogates, \"b\" with no SCRIPT_CONTROL and with ..."
kept_as:
  - crates/otw-win32-dwrite/src/win32/usp10/testdata/vs988-windows.txt
  - crates/otw-win32-dwrite/src/win32/usp10/testdata/symbol983-windows.txt
---

# items979: `items979.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `items979.c` | ScriptItemize's items of "a", each BMP character but the surrogates, "b" with no SCRIPT_CONTROL and with fMergeNeutralItems (`q979` lines: Windows' script 88, the symbols, general punctuation to dingbats, is an item of its own either way, #983), and of a variation selector or U+0301 after tabs, line ends, C0 controls, LRM, RLM, ALM, the paragraph separator and the embedding codes at paragraph levels 0 and 1 (`vs979` lines, #988) | `crates/otw-win32-dwrite/src/win32/usp10/testdata/vs988-windows.txt` (the `vs979` lines) and `symbol983-windows.txt` (the `q979` lines with script 88), replayed by `usp10::tests::a_selector_after_a_control_character_is_itemized_as_on_windows` and `symbols_are_items_of_their_own_with_neutrals_merged_too` |

Run 50504287109 (2026-12-19, Windows Server 2025 10.0.26100.34034 and
Server 2022 10.0.20348, `cl /nologo /W3 items979.c usp10.lib`, from a
workflow of its own on a throwaway branch): #983 and #988. The two
images' `vs979` lines are the same; of the `q979` lines 172 differ
(newer characters Server 2022 has no script for, and U+2B1B, script 88
on Server 2022 only); Server 2025's are kept.
