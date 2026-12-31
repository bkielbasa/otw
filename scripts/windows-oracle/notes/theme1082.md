---
program: theme1082.c
issues: [1082]
prints: "What makes IsAppThemed 1 (#1082), each step in a fresh process: nothing (not time: 400 ms asked every ms, or ..."
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/theme1082-windows.txt
---

# theme1082: `theme1082.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `theme1082.c` (`cl /nologo /W3 theme1082.c uxtheme.lib user32.lib gdi32.lib`, and `/DV6 /Fetheme1082m.exe`, `/Fetheme1082w.exe ... /link /SUBSYSTEM:WINDOWS /ENTRY:mainCRTStartup`, both; run as `theme1082.exe run EXE`, which starts EXE once per mode) | What makes IsAppThemed 1 (#1082), each step in a fresh process: nothing (not time: 400 ms asked every ms, or first asked after 300 ms, stays 0), PeekMessage, GetDC(NULL), RegisterClass, GetThemeAppProperties, SetThemeAppProperties(3) and LoadLibrary(comctl32) (all 0 after); IsThemeActive (also on another thread), IsCompositionActive, DwmIsCompositionEnabled, OpenThemeData(NULL) and the first window (message-only, hidden, popup, STATIC, on another thread; 1 already in its WM_NCCREATE) (all 1 after, and it stays: the window destroyed, SetThemeAppProperties(0)); SetThemeAppProperties(0) before the first window keeps it 0 through the window and a later SetThemeAppProperties(3), (1), (2). The same with and without comctl32 6, console and GUI. Rounds 1 and 2 printed IsThemeActive in the same printf: MSVC evaluates the arguments right to left, so IsThemeActive itself flipped the later lines (and theme1080b's "after a window"); round 3 asks IsAppThemed alone. Runs 50555706298, 50555901655 and 50556098035 (2026-12-20, Server 2022 and 2025, the same; a workflow of its own on branch `ci-1082`) | `crates/otw-win32-core/src/win32/testdata/theme1082-windows.txt` (round 3, Server 2022), replayed by `uxtheme::tests::is_app_themed_says_whether_the_theme_is_loaded_as_on_windows` |
