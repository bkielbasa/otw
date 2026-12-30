---
program: zeropaint2899.c
issues: [2899]
prints: "Per case (a child with no width or height, partly or wholly outside its parent, invalid and then shrunk or moved out, RDW_INTERNALPAINT, a border with no client area, covered by a sibling, a top window with no client height), with and without WS_CLIPCHILDREN: GetUpdateRect and the WM_PAINT, WM_ERASEBKGND and WM_NCPAINT sent"
kept_as:
  - crates/otw-win32-core/src/win32/user/testdata/zeropaint2899-windows.txt
---

# zeropaint2899: `zeropaint2899.c`

`cl /nologo /W3 /MT zeropaint2899.c user32.lib gdi32.lib`, x64, workflow
`zeropaint2899.yml` on branch `ci-2899`, Server 2025 and Server 2022.

## Runs

- 52629588605: both servers printed the same. The plain style's lines are
  kept and replayed by `user/invalidate_shown_tests.rs`.
- 52635037957: did not compile (`richedit.h` missing), nothing from it.
- 52635491280: the WM_SETREDRAW cases added (a window of the probe's
  class and a RICHEDIT50W); both servers the same.

## What Windows does

- A child with no width or height, or wholly outside its parent's (or a
  grandparent's) client area: InvalidateRect and RedrawWindow leave it no
  update region, and it gets no WM_PAINT, WM_ERASEBKGND or WM_NCPAINT.
- Partly outside: the update region is the part inside.
- Invalid first, then shrunk or moved out of sight: GetUpdateRect answers
  an empty rectangle, and WM_PAINT is still sent.
- WM_SETREDRAW FALSE drops the pending update region (window and rich
  edit alike); turning redraw on does not bring it back.
- RDW_INTERNALPAINT sends WM_PAINT all the same.
- A border round no client area: WM_NCPAINT as it is made, no WM_PAINT.
- Covered whole by a sibling above (both WS_CLIPSIBLINGS): the update
  region and WM_PAINT stay.
