---
program: theme552.c
issues: [552]
prints: "the light and dark themes as programs see them (#552): the values under ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/theme552-windows.txt
---

# theme552: `theme552.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `theme552.c` | the light and dark themes as programs see them (#552): the values under `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize` (names, types, data), what a Unicode and an ANSI top-level window get after a program writes `AppsUseLightTheme` and `SystemUsesLightTheme` and when `WM_SETTINGCHANGE` "ImmersiveColorSet" is broadcast with SendMessageTimeoutW, SendMessageTimeoutA and SendNotifyMessageW, and uxtheme's ShouldAppsUseDarkMode (ordinal 132) before and after | `crates/otw-win32-core/src/win32/testdata/theme552-windows.txt` (Server 2022), replayed by `theme::tests::the_values_and_the_message_are_windows` |

`theme552.c` (run 50509463777, 2026-12-19, Windows Server 2022 and
Server 2025, a workflow of its own on branch `ci-552`, `cl /nologo /W3
theme552.c user32.lib advapi32.lib`): #552. The Server 2022 output is
kept. What it settled:

* `AppsUseLightTheme` and `SystemUsesLightTheme` are REG_DWORDs (1
  light, 0 dark) beside `ColorPrevalence` and `EnableTransparency`; the
  runners have apps light and the system dark (2022) or both light
  (2025).
* On Server 2022 a program's write of either value alone is followed
  within the 3 s waited by WM_SETTINGCHANGE (wParam 0, lParam
  "ImmersiveColorSet", two or three times) and
  WM_DWMCOLORIZATIONCOLORCHANGED to every top-level window, and
  ShouldAppsUseDarkMode answers the new value. Server 2025's runner
  (no shell watching the key) sends nothing on a write.
* A broadcast of the message reaches a Unicode and an ANSI window alike
  with the text (converted for the ANSI one), from SendMessageTimeoutW,
  SendMessageTimeoutA and SendNotifyMessageW.
