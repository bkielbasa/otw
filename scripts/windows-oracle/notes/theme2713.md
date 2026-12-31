---
program: theme2713.c
issues: [2713]
prints: "which theme OpenThemeData gives for 36 class lists in each app mode (SetPreferredAppMode 0 to 3, the apps' look light and dark), for no window, a plain one, one allowed dark, ones with a SetWindowTheme name: the fill and text colours of parts 0 and 1 and a pixel drawn; ItemsView's other colour properties; DwmSetWindowAttribute 19 and 20 with sizes and windows"
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/theme2713-windows.txt
---

# theme2713: `theme2713.c`

Built as `theme2713.yml` says, with a comctl32 6 manifest. Windows Server
2025, x64, on the throwaway branch `ci-2713` (deleted). The menus were
`menu2654.c`'s.

## Runs

- 52463752755 (2026-12-29): eight rounds. Kept, shortened, as
  `theme2713-windows.txt`.

## What it says

- **When**: the program allowed dark mode while the apps' look is dark, or
  forced it; and the theme is opened for no window or for one that
  AllowDarkModeForWindow allowed. The rounds are all of one of two kinds,
  and what ShouldAppsUseDarkMode answers says which.
- **What**: every class, not the menus alone. With no sub-application the
  style's `DarkMode::Class` is given where it has one (ItemsView, Toolbar,
  Menu, Navigation, CommandModule); with one, `A`, from the list's item or
  from SetWindowTheme, `DarkMode_A::Class` (Explorer's Button, Edit,
  ScrollBar, Tooltip, Spin, Progress, ItemsView, ListView, TaskDialog).
  Else what a light program gets: a Toolbar in a window with the name
  Explorer stays light.
- A class list's item with a sub-application of its own, opened for a window
  that has a SetWindowTheme name, opens no theme. (OTW opens the item's.)
- **DwmSetWindowAttribute** 19 and 20: S_OK for four bytes and more, 80070057
  for fewer or no value, 80070006 for no window and for a child;
  DwmGetWindowAttribute gives 1 back.
