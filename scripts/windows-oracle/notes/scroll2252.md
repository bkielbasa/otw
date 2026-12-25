---
program: scroll2252.c
issues: [2252, 2245]
prints: "scroll bars' colours and DefWindowProc's WM_CTLCOLORSCROLLBAR: every system colour; the brush DefWindowProcA/W answer the message with, what they leave in the DC and the pixels the brush fills, with COLOR_SCROLLBAR, COLOR_3DFACE, COLOR_3DHILIGHT and COLOR_WINDOW changed one at a time; the colours across the thumb, the track and an arrow of a window's own bars (both, only one), of SCROLLBAR controls, list views, a list box, an edit, a tree view and a top-level window, plain and after SetWindowTheme DarkMode_Explorer or Explorer, AllowDarkModeForWindow, DwmSetWindowAttribute(20) and SetPreferredAppMode(ForceDark); which controls send WM_CTLCOLORSCROLLBAR and what a red brush answered paints"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/scroll2252-windows.txt
---

# scroll2252: `scroll2252.c`

Built x86 and x64, each with a comctl32 6 manifest and without one
(`cl /nologo /W3 /MT [/DNOMANIFEST] scroll2252.c uxtheme.lib dwmapi.lib
comctl32.lib user32.lib gdi32.lib`), run as `scroll2252 colors ctlcolor
pixels` by the workflow `scroll2252.yml` on a branch `ci-2252`
(`windows-2025`).

Run 51857731710 (2026-12-25, Windows Server 2025, branch `ci-2252`,
deleted). What it showed:

- COLOR_SCROLLBAR is c8c8c8 (COLOR_3DFACE f0f0f0, COLOR_3DHILIGHT and
  COLOR_WINDOW ffffff).
- DefWindowProcA and DefWindowProcW answer WM_CTLCOLORSCROLLBAR the same
  for a scroll bar control, an edit and no control (lParam 0): a brush
  that is no system brush, whose LOGBRUSH says BS_PATTERN and colour 0
  (GetObject 12 bytes in the x86 build, 16 in the x64 one; nothing else
  differs between the two). The DC's text colour becomes COLOR_3DFACE
  and its background colour COLOR_3DHILIGHT (changing COLOR_SCROLLBAR or
  COLOR_WINDOW changes nothing, also with the two pairs equal, as old
  colour schemes had them); its background mode (TRANSPARENT stayed) and
  brush origin (7,9 stayed) are left. Filled from the origin 0,0 the
  brush paints a checkerboard: the text colour at 0,0, the background
  colour beside and under it.
- A window's own bars (a plain child's with both bars, only a horizontal
  or only a vertical one; a list view's with a wide column, with many
  rows, with both; a list box's, an edit's, a tree view's; a top-level
  window's) are light with comctl32 6 and without: the track f0f0f0
  under one white line, a thin thumb 858585, the box between two bars
  f0f0f0. So is a SCROLLBAR control with comctl32 6. (Without a manifest
  the control is the classic one: raised buttons and a track of the
  f0f0f0 / ffffff checkerboard.)
- Dark (track 171717, thumb 959595, the box 383838):
  `SetWindowTheme(hwnd, L"DarkMode_Explorer", NULL)` on the window whose
  bars they are (a plain window, a list view, a SCROLLBAR control with
  comctl32 6), whatever the program's mode; and `AllowDarkModeForWindow`
  with `SetWindowTheme(hwnd, L"Explorer", NULL)` once
  SetPreferredAppMode(ForceDark) made ShouldAppsUseDarkMode answer 1.
  Not dark: `Explorer` alone or AllowDarkModeForWindow alone (in either
  mode), ForceDark alone (plain windows, list views, the control), and
  `DwmSetWindowAttribute(hwnd, 20, TRUE)` on a top-level window with
  bars.
- Only the SCROLLBAR controls send their parent WM_CTLCOLORSCROLLBAR
  (several times a paint); the windows with bars of their own, the list
  views, the list box, the edit and the tree view send none. A red brush
  answered fills the control's track beside the thumb over its whole
  thickness (comctl32 6; inside the track's edges without a manifest);
  the thumb and the arrows stay. The other bars stay as they were.
- The screen and PrintWindow showed the same colours everywhere.

Kept: `crates/otw-win32-core/src/win32/testdata/scroll2252-windows.txt`
(the x64 comctl32 6 build's system colours 0, 5, 15 and 20, a line or
more of each ctlcolor round, of each bar its "bar" line and the screen's
colours on the track, the thumb's for a few; then five ctlcolor lines of
the x86 build). Replayed by
`crates/otw-win32-core/src/win32/controls/bar_colour_tests.rs` (which
bars are dark, the control's question and the red brush, DefWindowProc's
answer for the 32- and the 64-bit lines, the system colours) and
`crates/otw-win32-comctl/src/win32/comctl32/tests/list_bar_colours.rs`
(a list view's bars). OTW draws the bars in its own look: what is
replayed is which of its two palettes a bar has, not Windows' colours.
