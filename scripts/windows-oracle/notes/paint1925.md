---
program: paint1925.c
issues: [1925]
prints: "Per built-in control (BUTTON push, check, radio, group box; STATIC text, icon, bitmap; EDIT single and multi; LISTBOX; COMBOBOX drop-down list, drop-down, simple and their ComboLBox; SCROLLBAR; SysListView32, SysTreeView32, SysHeader32, SysTabControl32, ToolbarWindow32, msctls_statusbar32, ReBarWindow32, msctls_progress32, msctls_trackbar32, msctls_updown32, SysMonthCal32, SysDateTimePick32, SysLink, SysAnimate32, ComboBoxEx32, SysIPAddress32, RichEdit20W, RICHEDIT50W), common controls 5 or 6: WM_PAINT with a memory DC in wParam, the window valid and invalid: the DC's pixels changed, the window's own pixels changed, GetUpdateRect before and after, the answer; WM_PRINTCLIENT's picture compared with WM_PAINT's; WM_ERASEBKGND into the DC"
kept_as: []
---

# paint1925: `paint1925.c`

`cl /nologo /W3 /MT paint1925.c` (common controls 5) and with `/DV6`
(a common controls 6 manifest), x86 and x64, workflow `paint1925.yml`,
Server 2025 and Server 2022 in a matrix (run from the throwaway branch
`ci-1925`).

## Runs

- 51588562362 (2026-12-24): all eight outputs alike in what each control
  does (the pixel counts differ between versions 5 and 6, as their looks
  do; x86 and x64 and the two servers identical). Nothing kept as a
  file: the answers are the table in
  `otw-win32-comctl`'s `comctl32::tests::paint_dc`.

## What Windows does

The window's pixels are filled with magenta through GetDC before each
message, the memory DC with a marker colour.

- Into the DC, the window left alone (its update region as it was,
  valid or invalid; its own pixels untouched), WM_PRINTCLIENT's
  picture pixel for pixel: BUTTON (all four), STATIC (all three), EDIT
  (both), LISTBOX, COMBOBOX (all three styles) and a simple one's
  ComboLBox, SCROLLBAR, SysListView32, SysTreeView32, SysHeader32,
  SysTabControl32, ToolbarWindow32, msctls_statusbar32, ReBarWindow32
  (version 5's, with a band, drew no pixel either way), msctls_progress32,
  msctls_trackbar32, msctls_updown32, SysMonthCal32, SysDateTimePick32.
  The answer 0, but EDIT and COMBOBOX: 1. A list view, invalid, leaves
  its header's part of the update region painted (its header child
  repainted on the screen).
- The DC ignored, the window painted and validated as by a plain
  WM_PAINT: SysLink (version 6; none in 5), SysAnimate32 (no clip:
  nothing drawn), ComboBoxEx32 (its combo box child paints itself),
  SysIPAddress32, RichEdit20W. WM_PRINTCLIENT draws SysLink and
  ComboBoxEx32 (version 6) into the DC.
- Nothing drawn, anywhere; the window left invalid: RICHEDIT50W (whose
  WM_PRINTCLIENT does draw).
- A drop-down combo box's hidden ComboLBox draws nothing into the DC
  (WM_PRINTCLIENT does).
- WM_ERASEBKGND into the DC answers 1 everywhere; it fills the DC for
  EDIT multi, LISTBOX, ComboLBox, SysListView32, SysTreeView32,
  ToolbarWindow32, msctls_statusbar32, ReBarWindow32 (6), the trackbar,
  up-down, month calendar, SysLink, ComboBoxEx32, SysIPAddress32, and in
  version 5 also SysHeader32, SysTabControl32, msctls_progress32,
  SysDateTimePick32, SysAnimate32; not for the buttons, statics, EDIT
  single, COMBOBOX, SCROLLBAR, the rich edits.
