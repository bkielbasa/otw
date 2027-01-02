---
program: riched2951.c
issues: [2951]
prints: "GetClientRect, ClientToScreen(0,0), GetWindowInfo, GetClipBox, GetScrollBarInfo, WM_NCCALCSIZE/WM_WINDOWPOSCHANGED/WM_SIZE/WM_MOVE traces and InvalidateRect/GetUpdateRect/WM_PAINT for zp, Edit, RICHEDIT, RichEdit20A, RichEdit20W and RICHEDIT50W across sizes down to 10x0 and 0x0: un-subclassed (vscroll+disablenoscroll, wxmaxima, WS_BORDER, ES_SUNKEN, WS_EX_CLIENTEDGE), subclassed with InflateRect(-2,-2) in WM_NCCALCSIZE as wxWidgets wxBORDER_THEME does, created directly with a 2-pixel inset (child and WS_POPUP), and UxTheme EDIT EP_EDITTEXT GetThemeBackgroundContentRect"
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/riched2951-windows.txt
---

# riched2951: `riched2951.c`

`cl /nologo /W3 /MT riched2951.c user32.lib gdi32.lib uxtheme.lib` (and with
`/DV6`), 32- and 64-bit, workflow `riched2951.yml` on throwaway branch
`ci-2951`.

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 53254828633 | 2027-01-02 | Server 2025 and 2022, x86 and x64 (with and without comctl32 6) | `ci-2951` (deleted) |

All eight outputs (Server 2025 and 2022, x86 and x64, with and without the
comctl32 6 manifest) were identical byte for byte apart from the `ptr=4` /
`ptr=8` header line. Replayed by `controls::rich2951_tests` and
`user::ncinside::tests`.

## Findings

- Un-subclassed `RICHEDIT50W` (and `RichEdit20W`, `RichEdit20A`, `RICHEDIT`,
  `Edit`) made with `ES_MULTILINE | ES_DISABLENOSCROLL | WS_VSCROLL` or with
  wxMaxima's style bits (`0x52213844`, `ex = 0`) has `GetClientRect`
  `0, 0, 110, 38` at `127 x 38` and `0, 0, 10, 0` at `10 x 0` (the vertical
  scroll bar dropped once the height is 0 or the width below 17).
- In wxMaxima 26.12.2 (`AiChatSidebar`'s `m_historyCtrl`), wxWidgets 3.4's
  `wxBORDER_THEME` puts no border bit in `GWL_STYLE` or `GWL_EXSTYLE` and
  instead subclasses the `RICHEDIT50W` after creation, handling
  `WM_NCCALCSIZE` with `CallWindowProc` followed by `InflateRect(rect, -2, -2)`.
  Sized `10 x 0` at `(5, 25)` in a `20 x 20` panel, `WM_NCCALCSIZE` turns
  `5,25-15,25` into `7,27-13,23`.
- Windows keeps a `WM_NCCALCSIZE` client rectangle verbatim even when
  `right < left` or `bottom < top` (unlike `DefWindowProc`'s standard frame,
  which clamps `right >= left` and `bottom >= top`): at `10 x 0` with a
  2-pixel `WM_NCCALCSIZE` inset on each side (child or `WS_POPUP`, made so or
  resized so), `GetClientRect` answers `0, 0, 6, -4` (at `2 x 10`:
  `0, 0, -2, 6`; at `0 x 0`: `0, 0, -4, -4`), `ClientToScreen(0, 0)` is `(2, 2)`
  from the window's corner, `GetWindowInfo`'s `rcClient` is `2,2-8,-2`, and
  `WM_SIZE` receives `MAKELONG(6, -4)` (`0xfffc0006`). GDI's `GetClipBox` is
  `NULLREGION` whenever width or height is `<= 0`, and a `10 x 0` window gets
  no update region and no `WM_PAINT`.
- `RICHEDIT`, `RichEdit20A`, `RichEdit20W` and `RICHEDIT50W` made with
  `WS_BORDER` or `ES_SUNKEN` (`0x4000`) add `WS_EX_CLIENTEDGE` (`0x200`) to
  `GWL_EXSTYLE` (#3111).
- `UxTheme`'s `GetThemeBackgroundContentRect` on `EDIT` part `1`
  (`EP_EDITTEXT`, states `1` and `4`) insets by `1` on each side
  (`0,0-100,40 -> 1,1-99,39`, `5,25-15,25 -> 6,26-14,24`), also without
  clamping inverted outputs (#3112).
