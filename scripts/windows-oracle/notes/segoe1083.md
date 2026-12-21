---
program: segoe1083.c
issues: [1083]
prints: "TEXTMETRIC of Segoe UI, its bold, italic, Light, Semilight, Semibold and Black faces at lfHeight -1..-300, 0 and 1..400"
kept_as:
  - crates/otw-win32-core/src/win32/ttfont/testdata/segoe1083-windows.txt
---

# segoe1083: `segoe1083.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `segoe1083.c` | GetTextMetrics of Segoe UI (weights 300 to 900, italic or not) and of Segoe UI Light, Semilight, Semibold and Black at every LOGFONT height from -300 to 400: the cell Selawik, which stands in for the family in OTW, takes where a program asks for Segoe UI (#1083) | `crates/otw-win32-core/src/win32/ttfont/testdata/segoe1083-windows.txt` (replayed by `ttfont/segoe_tests.rs`; the cells of 7 to 255 pixels per em are `ttfont/segoe_ui.rs`) |

Run 50798487350 (2026-12-21, Windows Server 2022 and 2025, a workflow
with this step alone on branch `ci-1083`); Server 2025's output is
kept. The two differ only in Segoe UI Black from 25 pixels per em
(Server 2022's has a pixel of external leading and a taller cell).

- Segoe UI's cell is not its design metrics scaled (2210 above and 514
  below the baseline in an em of 2048, Selawik's too): from 7 to 255
  pixels per em each em has an ascent and a descent of its own, at 205
  of those ems another than the scaled ones. At 12 pixels per em (Segoe
  UI 9 at 96 dpi) 12 and 3, a cell of 15; scaled, 13 and 3.
- Every face of the family has the regular one's cells, but Segoe UI
  Semibold Italic (on Server 2025) and Server 2022's Black.
- A cell height (lfHeight > 0) selects the first of those ems whose cell
  is at least that high if it is exactly that high, else the em before
  it: 15 and 16 are the 12 pixel em (15 high), 17 the 13 pixel one. The
  cells do not only grow (131: 174, 132: 176, 133: 175), and the first
  one high enough decides: 175 is the 131 pixel em, not the 133 one.
- A cell lower than the 7 pixel em's 10 or higher than the 255 pixel
  em's 339 scales the design metrics, tmHeight the height asked for.
  Two of those have an em a pixel smaller than the scale rounded gives
  (tmInternalLeading 2 at 6 and 85 at 340); OTW has 1 and 84 there.
- lfHeight 0 is the 16 pixel em (tmHeight 21), not a cell of 16.
