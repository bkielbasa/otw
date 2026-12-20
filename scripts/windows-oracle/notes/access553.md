---
program: access553.c
issues: [553]
prints: "the accessibility settings as programs see them (#553): SystemParametersInfo's SPI_GET/SETHIGHCONTRAST ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/access553-windows.txt
---

# access553: `access553.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `access553.c` | the accessibility settings as programs see them (#553): SystemParametersInfo's SPI_GET/SETHIGHCONTRAST, SPI_GET/SETSTICKYKEYS, SPI_GET/SETCLIENTAREAANIMATION and SPI_GET/SETMESSAGEDURATION (defaults, a wrong cbSize or uiParam, a NULL buffer), what a Unicode and an ANSI top-level window get when each is set with SPIF_UPDATEINIFILE \| SPIF_SENDCHANGE, the values under `HKCU\Control Panel\Accessibility` (and its `HighContrast`, `StickyKeys`) and `Control Panel\Desktop` `UserPreferencesMask` before and after, an unsaved set and a program's write of `MessageDuration` alone, GetSysColor with high contrast on, `TextScaleFactor` written alone, and keys typed with SendInput while sticky keys are on | `crates/otw-win32-core/src/win32/testdata/access553-windows.txt` (Server 2022), replayed by `access::tests` |

`access553.c` (runs 50518424306 and 50519064609, 2026-12-19, Windows
Server 2022 and Server 2025, a workflow of its own on branch `ci-553`,
`cl /nologo /W3 access553.c user32.lib advapi32.lib`, run under a
four-minute limit; the first run's Alt test hung in the menu loop and was
dropped, the second's Server 2022 output is kept): #553. What it settled:

* SPI_GETHIGHCONTRAST and SPI_GETSTICKYKEYS look at the structure's
  `cbSize` (wrong: 0, no error code) and not at uiParam. The runners
  start with flags 0x7E and 0x1FE (`Flags` "126" and "510", REG_SZ) and a
  scheme of "" (a string, not NULL). SPI_GETCLIENTAREAANIMATION and
  SPI_GETMESSAGEDURATION with a NULL buffer fail with ERROR_NOACCESS.
  SPI_SETMESSAGEDURATION takes 0 and 100000 alike.
* Each SET with SPIF_SENDCHANGE sends WM_SETTINGCHANGE with wParam the
  SET action (0x43, 0x3B, 0x1043, 0x2017) and lParam "" to the Unicode
  and the ANSI window. SPIF_UPDATEINIFILE writes `Flags`, `MessageDuration`
  (REG_DWORD) and bit 1 of byte 4 of `UserPreferencesMask` (client-area
  animation; the Server runners keep it off). A set without the flags is
  answered but not kept; a program's write of `MessageDuration` alone is
  not followed.
* High contrast on: `Flags` "127", `High Contrast Scheme` "High Contrast
  Black" (kept after it is turned off), WM_SYSCOLORCHANGE right after the
  setting's message, then from the theme service WM_SETTINGCHANGE 0x43
  with lParam NULL, "ImmersiveColorSet", WM_THEMECHANGED,
  "WindowsThemeElement". GetSysColor's table is the scheme's; Server 2022's
  is the classic one (cyan highlight, green grey text), Server 2025's a
  newer dark grey one.
* Keys a program types with SendInput pass sticky keys by: a Shift tapped
  went up at once and the next `a` typed "a"; holding Shift with another
  key did not turn sticky keys off.
* `TextScaleFactor` (HKCU\Software\Microsoft\Accessibility, absent on
  the runners) written alone sends nothing and changes no font.
