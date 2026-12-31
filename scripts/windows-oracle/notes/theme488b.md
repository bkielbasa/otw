---
program: theme488b.c
issues: [1046, 488, 1047, 1051]
prints: "the rest of the visual style (#1046, #488, #1047, #1051): SetWindowTheme's answer and the messages a window ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/theme488b-hc-windows.txt
  - crates/otw-win32-controls/src/win32/testdata/theme488b-*-windows.txt
---

# theme488b: `theme488b.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `theme488b.c` (`cl /nologo /W3 theme488b.c uxtheme.lib user32.lib gdi32.lib dwmapi.lib`, run once per part: `theme488b.exe settheme`, `buffered`, `textex`, `subapps`, `hc`, `props`) | the rest of the visual style (#1046, #488, #1047, #1051): SetWindowTheme's answer and the messages a window and its child get for each kind of call; BeginBufferedPaint/EndBufferedPaint on a DIB target (the buffer's DC, origin, bitmap, first contents, what End copies, clipping, the paint bits, clear, alpha); DrawThemeTextEx's options (the ink, its box and alpha); every property id GetThemeString/Filename/Position/Rect/IntList/Bitmap/Stream and GetThemeSysString/SysInt answer; for sub-application names x classes whether the parts (sizes, margins, fonts, colours, and the colours a drawn part shows) differ from the base class's; IsThemeActive, IsAppThemed, OpenThemeData, GetThemeSysColor and the messages with high contrast on and off | `crates/otw-win32-core/src/win32/testdata/theme488b-*-windows.txt` (Server 2022; the `subapps` of Server 2025 too), replayed by `uxtheme::tests` |

`theme488b.c` (run 50533952270, 2026-12-19, Windows Server 2022
10.0.20348 and Server 2025 10.0.26100, a workflow of its own on branch
`ci-488b`, each part a step of its own): #1046, #488, #1047, #1051. What
it settled:

* SetWindowTheme sends the window (not its children) WM_THEMECHANGED,
  wParam -1, lParam 0x80000001, at once, for every call, the same one
  twice too; a top-level window that stays themed then has its frame
  calculated again (WM_WINDOWPOSCHANGING, WM_NCCALCSIZE wParam 1,
  WM_WINDOWPOSCHANGED). An empty sub-id list turns the theme off whatever
  the sub-application (`(NULL, "")` too; `("", NULL)` does not); a sub-id
  list stands for any class list the window opens; GetWindowTheme answers
  NULL after the call. NULL or a destroyed window: E_HANDLE, nothing
  sent; the desktop: S_OK.
* BeginBufferedPaint gives a memory DC with a bitmap of the rectangle's
  size (32 bits; 1 bit, 128 wide, for BPBF_TOPDOWNMONODIB), its window
  origin the rectangle's corner and its clip the rectangle, the target's
  font and brush selected (not its text colour), all zero at first;
  EndBufferedPaint(TRUE) copies the whole rectangle, undrawn pixels and
  alpha too, within the target's clip (BPPF_NOCLIP or not), FALSE copies
  nothing. GetBufferedPaintBits fails (E_FAIL) for a compatible bitmap and
  gives the row width for the DIBs; BufferedPaintClear zeroes,
  BufferedPaintSetAlpha sets the alpha byte. An empty rectangle or a NULL
  DC gives no buffer; EndBufferedPaint(NULL) is E_INVALIDARG.
* DrawThemeTextEx: DTT_TEXTCOLOR, an outline in DTT_BORDERCOLOR as wide
  as DTT_BORDERSIZE (the ink's box a pixel larger each side for 2), a
  single shadow at the offset (continuous: none), DTT_COMPOSITED (alpha
  255 on the ink), a part with a font of its own (TEXTSTYLE) drawing in
  it; DTT_CALCRECT draws as without it and leaves the rectangle as it was
  (DT_CALCRECT draws nothing and leaves it too); DTT_GLOWSIZE (without
  composition), DTT_STATEID, DTT_CALLBACK (not called), DTT_APPLYOVERLAY
  and DrawThemeText's DTT_GRAYED change nothing; a wrong dwSize is E_FAIL.
* The typed getters do not look at a property's type (a string read of
  an integer property answers its bytes); what is typed right:
  GetThemePosition's TMT_MINSIZE (3403) and TMT_MINSIZE1-3 of the scroll
  bar's arrows, TMT_TRANSITIONDURATIONS lists, DIB images; a property a
  part lacks fails with HRESULT_FROM_WIN32(ERROR_NOT_FOUND), GetThemeBitmap
  with E_INVALIDARG. GetThemeSysInt(TMT_MINCOLORDEPTH) is 15,
  GetThemeSysString answers 1401-1404. IsCompositionActive is 1.
* Sub-applications: which variants differ from their base class (Server
  2022: Explorer's EDIT, LISTVIEW and TREEVIEW; DarkMode_Explorer's
  BUTTON, EDIT, SCROLLBAR, TREEVIEW and TOOLTIP; DarkMode_CFD's EDIT and
  COMBOBOX; ItemsView and DarkMode_ItemsView's HEADER and LISTVIEW; ...;
  Server 2025 adds DarkMode_DarkTheme's sixteen and more of
  DarkMode_Explorer's), and SetWindowTheme(hwnd, app, NULL) then
  OpenThemeData(hwnd, class) opens the same as `app::class`.
* High contrast on: IsThemeActive and IsAppThemed answer 0, OpenThemeData
  fails, GetThemeSysColor is GetSysColor (the scheme's), a handle opened
  before still answers; top-level windows get WM_THEMECHANGED (wParam's
  low word 3 on, 4 off; lParam 1) after the setting's messages.
