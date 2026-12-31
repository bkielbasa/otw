---
program: theme2768.c
issues: [2768]
prints: "for the 41 classes and 62 sub-application classes of the kept theme488 files, parts 0 to 45 in states 0 to 20: every colour property from 3804 to 3830 GetThemeColor answers; and the colour DrawThemeTextEx draws in for DTT_COLORPROP of ten parts and properties"
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/theme2768-windows.txt
---

# theme2768: `theme2768.c` (#2768)

Built and run as `theme2768.yml` says (x64, comctl32 6 manifest), on the
throwaway branch `ci-2768` (deleted).

## Runs

- 52576784029 (2026-12-29): Windows Server 2025 (10.0.26100) and Server 2022
  (10.0.20348). Kept, shortened, from Server 2025. (52576294767 before it
  did not build.)

## What it says

- **The hints** TMT_FILLCOLORHINT (3821), TMT_BORDERCOLORHINT (3822) and
  TMT_ACCENTCOLORHINT (3823) are there on many parts, mostly those drawn
  from images: a push button and a tab have all three, a tab control's
  body the fill's. Which of them a part has does not depend on its state.
  A part the class has not answers as the class (part 0). Server 2022 has
  no fill hint on MENU's part 10 and none on DarkMode_DarkTheme's LISTVIEW.
- **Nothing** has a TMT_GLYPHTEXTCOLOR (3819) or a TMT_TEXTCOLORHINT (3824).
- **The edges** 3804 to 3808 are answered by every part of every class.
- **DTT_COLORPROP** draws in the property's colour, whichever it is (a fill,
  a border, an edge, a hint), where the part has it, and in the part's text
  colour where it has not (a push button asked for its fill or border).
