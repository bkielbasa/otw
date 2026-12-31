---
program: label2713.c
issues: [2713]
prints: "the colours LibreOffice takes in the dark app mode, question by question (class list, SetWindowTheme name, part, state, property: GetThemeColor's HRESULT and the colour, a marked COLORREF before), with the apps' look light and dark; then the text colour of parts 1 to 8 in states 1 to 8 of nine classes, and whether a failure writes the COLORREF"
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/label2713-windows.txt
---

# label2713: `label2713.c`

Built as `label2713.yml` says, with a comctl32 6 manifest, x64, on Windows
Server 2025 and 2022, on the throwaway branch `ci-2713` (deleted). Which
theme opens is `theme2713.c`'s.

## Runs

- 52493631719 (2026-12-29): four rounds on each. Kept, shortened, as
  `label2713-windows.txt` (Server 2025's).

## What it says

- LibreOffice takes its plain labels' colour from the check box of the
  Button theme (part 3, state 5, property 3803) in a window with the name
  Explorer, and does not look at the result. Dark, Server 2025 answers
  S_OK and white. Server 2022 answers 80070490 and leaves the COLORREF, in
  which LibreOffice still has the push button's white: light labels on
  both.
- A failing GetThemeColor writes nothing.
- The check box's text, dark: white, cccccc in the disabled states (2025);
  none, 6d6d6d in the disabled ones (2022). The radio button's: none on
  both but in the disabled states. The dark push button, disabled: cccccc
  (2025), 838383 (2022).
- Light, the check box and the radio button have a text colour in their
  disabled states only, on both. (OTW answers S_OK and black.)
- The dark ItemsView's fill: 191919 (2025), 202020 (2022).
