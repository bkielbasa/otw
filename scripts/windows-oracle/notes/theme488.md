---
program: theme488.c theme488-metrics.py
issues: [488, 1029, 1030]
prints: "the visual style as programs measure it (#488): which classes OpenThemeData opens, and for each part ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/theme488-windows.txt
  - crates/otw-win32-core/src/win32/testdata/theme488-windows2025.txt
---

# theme488: `theme488.c`, `theme488-metrics.py`

| Program | Prints | Kept as |
| --- | --- | --- |
| `theme488.c` (`cl /nologo /W3 theme488.c uxtheme.lib user32.lib gdi32.lib advapi32.lib dwmapi.lib`) | the visual style as programs measure it (#488): which classes OpenThemeData opens, and for each part IsThemePartDefined has, GetThemePartSize (TS_MIN, TS_TRUE, TS_DRAW in 100x40), GetThemeMargins (sizing, content), GetThemeFont, the text, fill, border and glyph colours, TMT_BORDERSIZE and TMT_BGTYPE by state; uxtheme's dark mode ordinals (#1029: which exist, by name or not, SetPreferredAppMode's answers, ShouldAppsUseDarkMode, ShouldSystemUseDarkMode and IsDarkModeAllowedForApp for each app mode and value, AllowDarkModeForWindow and IsDarkModeAllowedForWindow on windows, NULL, the desktop and a destroyed window in each app mode); DwmGetColorizationColor, the DWM and accent values and WM_DWMCOLORIZATIONCOLORCHANGED's parameters (#1030). Runs 50517951040 and 50518402270 (2026-12-19, Server 2022 10.0.20348 and Server 2025 10.0.26100, a workflow of its own on branch `ci-488`; Server 2025 sends no WM_SETTINGCHANGE on the writes and keeps ShouldAppsUseDarkMode's answer until RefreshImmersiveColorPolicyState) | `crates/otw-win32-core/src/win32/testdata/theme488-windows.txt` (Server 2022) and `theme488-windows2025.txt`, replayed by `uxtheme::tests` and `theme::tests::the_colorization_colour_follows_the_settings_change`; `theme488-metrics.py` makes `uxtheme/metrics.rs` (the parts' sizes, margins and fonts) from the first |
