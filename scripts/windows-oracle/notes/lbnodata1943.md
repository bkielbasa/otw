---
program: lbnodata1943.c
issues: [1943]
prints: "List boxes without data (#1943): the style kept, LB_SETCOUNT's result and GetLastError for each list style ..."
kept_as: []
---

# lbnodata1943: `lbnodata1943.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `lbnodata1943.c` (`cl /MT lbnodata1943.c user32.lib gdi32.lib`), 32- and 64-bit, run by `lbnodata1943.yml` on a branch of its own | List boxes without data (#1943): the style a list keeps; LB_SETCOUNT's result, GetLastError and LB_GETCOUNT for Total Commander's file-panel style (0x2159: NODATA with HASSTRINGS), an LBS_NODATA owner-drawn fixed list, and lists without the style or with SORT or OWNERDRAWVARIABLE; the other LB_ messages on Total Commander's style (text, data, add, insert, delete, find, selection, caret, reset); each WM_DRAWITEM and WM_MEASUREITEM as the lists paint. Run 51596956624 (2026-12-24, Windows Server 2025 and 2022, the same output but for WM_MEASUREITEM's uninitialised itemID); quoted by `list_box_tests.rs` | (quoted in the tests) |
