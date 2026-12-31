---
program: theme1080.c
issues: [1080]
prints: "the visual style for a program whose manifest names no comctl32 6, as LibreOffice's soffice.bin (#1080) ..."
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/theme1080-windows.txt
---

# theme1080: `theme1080.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `theme1080.c` (`cl /nologo /W3 theme1080.c uxtheme.lib user32.lib gdi32.lib`, and with `/DV6 /Fetheme1080m.exe` for comctl32 6 in the manifest) | the visual style for a program whose manifest names no comctl32 6, as LibreOffice's soffice.bin (#1080): IsThemeActive (1), IsAppThemed (0 before any window), GetThemeAppProperties (3); OpenThemeData with and without a window for 21 class lists (all open, `NoSuchClass` not), GetThemeColor's answers through them (many properties fail with E_PROP_ID_UNSUPPORTED, the COLORREF left as it was); GetThemeColor with a NULL handle (E_HANDLE, untouched); GetCurrentThemeName. The same with comctl32 6. Runs 50545333779 and 50545726470 (2026-12-19, Server 2022 and 2025, a workflow of its own on branch `ci-1080spin`; the same but for DarkMode_Explorer::Button's checked text on 2025) | `crates/otw-win32-core/src/win32/testdata/theme1080-windows.txt` (Server 2022), replayed by `uxtheme::tests::a_program_without_comctl32_6_still_opens_theme_data` |
