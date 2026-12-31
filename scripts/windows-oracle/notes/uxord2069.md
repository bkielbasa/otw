---
program: uxord2069.c
issues: [2069]
prints: "Which UxTheme functions a program built with the Windows SDK imports by ordinal, and what uxtheme.dll answers at those ordinals ..."
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/uxord2069-windows.txt
---

# uxord2069: `uxord2069.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `uxord2069.c` (`cl /nologo /W3 uxord2069.c uxtheme.lib user32.lib gdi32.lib`; workflow `uxord2069.yml`, which also lists the members of the SDK's `uxtheme.lib` that import by ordinal, from `dumpbin /headers`, symbol and ordinal only) | Which UxTheme functions a program linked with uxtheme.lib imports by ordinal (its own import table: 74 functions referenced), the name uxtheme.dll's export directory has at each of those ordinals and whether GetProcAddress by the ordinal gives the function by name, and the export directory's counts (#2069: Qt 6.11's windowsvista style, OBS Studio 33, imports DrawThemeBackgroundEx as #47). Run 51708923441 (2026-12-25, Server 2025 and 2022: the same but NumberOfFunctions 199 and 194). Two ordinal imports only: DrawThemeBackgroundEx #47 and OpenThemeDataEx #61, both named at those ordinals in uxtheme.dll with the same address by ordinal and by name; every other function by name; uxtheme.lib's only ordinal members are the same two | `crates/otw-win32-core/src/win32/testdata/uxord2069-windows.txt` (Server 2025, whole) |
