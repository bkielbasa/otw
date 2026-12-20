---
program: labels890.c
issues: [890, 921]
prints: "the labels the LABELS guest leaves out (#890), printed with each ink's columns and rows, \"AVATAR To office\" ..."
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/labels921-windows.txt
---

# labels890: `labels890.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `labels890.c`, built twice (comctl32 version 5; `/DLABELS_V6` with the manifest for version 6) | the labels the LABELS guest leaves out (#890), printed with each ink's columns and rows, "AVATAR To office" in `fonts/DejaVuSans.ttf` at 16: TabbedTextOutA/W and GetTabbedTextExtentA/W with seven sets of tab stops, statics (SS_SIMPLE with a prefix, SS_NOPREFIX, disabled), a rebar's bands and headers, the menu bar's and a popup's items (in the menu font and with DejaVu Sans as the menu font), list-mode and small-icon items with their rectangles and every cut of a label with "..."; a list-mode item in columns set to 84 to 112 pixels, a kerned and a plain text, with every cut of each as TextOutW and DrawTextW draw it and DrawTextW's DT_END_ELLIPSIS into 60 to 140 pixels (#921, the lines that start with "narrow") | inline, in the tests of `user::tab_offsets` (`ttfont/tests.rs`), `controls.rs` (SS_SIMPLE), `rebar/paint_tests.rs` and `comctl32.rs` (`list_mode_label`); the "narrow" lines of both versions in `crates/otw-win32-comctl/src/win32/testdata/labels921-windows.txt` |
