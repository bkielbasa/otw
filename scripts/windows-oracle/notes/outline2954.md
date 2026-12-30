---
program: outline2954.cpp
issues: [2954]
prints: "what GdipWindingModeOutline (GraphicsPath::Outline) makes of a path: status, fill mode and every point with its type for rectangles that touch, overlap, nest, repeat or lie apart, in both fill modes, through a matrix, with a hole, an open figure, a triangle crossed by a rectangle, an empty path; for an ellipse the count of points and the bounds"
kept_as:
  - crates/otw-win32-gdiplus/src/win32/gdiplus/testdata/outline2954-windows.txt
---

# outline2954: `outline2954.cpp`

Built with `cl /nologo /W3 /EHsc /MT outline2954.cpp gdiplus.lib` and run
by `outline2954.yml` on branch `ci-2954`, `windows-2025` and
`windows-2022`, x64.

Run 52655473884 (2026-12-30); both outputs are the same. What it showed:

- The result's fill mode is alternate (0) whatever the path's was, and a
  path of the alternate mode is outlined as one of the winding mode. An
  empty path keeps its mode and stays empty. Curves become lines (an
  ellipse of 100 by 50 at flatness 0.2: 52 points). An open figure is
  closed.
- Figures that overlap become one figure around both. A figure inside
  another the same way round goes; one that runs the other way round
  stays, as it ran. The same rectangle twice is one.
- Figures that only touch along an edge are not joined: each stays a
  figure of its own with the shared edge, and a figure gets a point
  where another's corner lies on its edge.
- A figure of the result starts at the first point of the first of its
  figures in the path and goes the way that one went; points along a
  straight line (where another figure's edge began) stay.

Kept: the Server 2025 output whole under a line of attribution.
`gdiplus::outline`'s tests (`outline_tests.rs`) outline the same paths
and compare every point and type; the ellipse by its bounds and kinds
only.
