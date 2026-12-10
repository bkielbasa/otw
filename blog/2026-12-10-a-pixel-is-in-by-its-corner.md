---
title: "A pixel is in by its corner: Windows' polygon regions, ellipses drawn as polylines, and the outline WidenPath leaves"
date: 2026-12-10
issue: [315, 316, 317]
tags: [gdi, graphics, testing]
description: "OTW filled polygons by sampling pixel centres; Windows' region scan takes each edge's x at the row's top and rounds it up, which moves a diagonal edge by up to a pixel. Fixing that, and drawing ellipses and arcs as polylines through Windows' integer ellipse trace, made wide-pen ellipses, arcs and WidenPath follow the same geometry as wide lines."
---

The previous post ([A wide pen is a region](2026-12-10-a-wide-pen-is-a-region.md))
ended with three open points: ellipses and arcs with wide pens were not
drawn through the pen's region, `WidenPath` was not implemented, and the
polygon fill used for diagonal bands had never been checked against
Windows. This post covers all three. The third one turned out to be the
most general: OTW's polygon fill put diagonal edges in a different place
from Windows, for every polygon, not only for pens.

## Which pixels a polygon covers

A wide line that is neither horizontal nor vertical is a band with four
corners. Windows builds it with `CreatePolygonRgn` and paints the region.
OTW filled the same four points with its own scan converter, and the
question in #317 was whether the two pick the same pixels.

OTW's converter used the usual computer-graphics rule. For each pixel row
`y` it found where the edges cross the line `y + 0.5`, the row's centre
line, and filled the pixels whose centres lie between two crossings.

Windows does not sample there. Wine's `dlls/win32u/region.c` reproduces
Windows' regions (its `dib.c` tests compare the drawn bits with hashes
taken on Windows, including polygons and wide pens), and its scan
converter is an integer Bresenham walk taken from the X11 distribution:

```c
/*  In scan converting polygons, we want to choose those pixels
 *  which are inside the polygon.  Thus, we add .5 to the starting
 *  x coordinate for both left and right edges.  Now we choose the
 *  first pixel which is inside the pgon for the left edge and the
 *  first pixel which is outside the pgon for the right edge.
 *  Draw the left pixel, but not the right. */
```

The comment suggests centre sampling, but the code does something else.
Stepping `bres_init_polygon` and `bres_incr_polygon` by hand, and then
comparing them with a formula for every slope with `|dx| ≤ 60` and
`dy ≤ 40`, gives one rule with no exceptions:

    x(y) = x_top + ceil((y − y_top) · dx / dy)

The edge's x is taken at the *integer* row coordinate, the top of the
pixel row, and rounded up. A row runs from the left edge's `x(y)` up to
but not including the right edge's `x(y)`, and an edge covers the rows
from its top to the row before its bottom. Put differently, a pixel is
inside when its top-left corner is inside, with left edges counted in
and right edges out.

For upright rectangles both rules give the same result, and up to now
OTW's tests only had upright rectangles. On a slope they differ by up to
a pixel. Here is the triangle `(0,0) (6,2) (0,2)`:

| Row | Centre sampling | Windows |
| --- | --- | --- |
| 0 | x 0..1 (edge at 1.5, rounded to 2) | nothing (edge at 0) |
| 1 | x 0..4 (edge at 4.5, rounded to 5) | x 0..2 (edge at 3) |

```mermaid
flowchart LR
    subgraph C[Centre sampling]
        C1["row y: cross the edge at y + 0.5"] --> C2["pixels whose centre<br/>is between crossings"]
    end
    subgraph W[Windows' region scan]
        W1["row y: the edge's x at y<br/>rounded up (Bresenham)"] --> W2["from the left edge's x<br/>to before the right edge's"]
    end
```

For a 3-pixel geometric pen with flat ends from (10,10) to (20,20),
OTW's band geometry (Wine's `wide_line_segment`, ported in #304) gives
the corners (9,11) (12,8) (22,18) (19,21). Windows' rule fills nothing on
row 8, because both edges leave (12,8) and cross row 8 at x 12. Centre
sampling filled (12,8), one pixel above the band. Every row of a
diagonal band moved the same way, and so did every `Polygon`, `Pie`,
`Chord` and `CreatePolygonRgn`, since all of them used the same function.

The fix replaces `gfx::polygon_spans` with a port of Wine's scan:
the edge table, the active edge list kept sorted the way Wine sorts it,
ALTERNATE pairing crossings, and WINDING keeping only the crossings where
the count of edges going down minus edges going up leaves or returns to
zero (`REGION_computeWAET`). `PolyPolygon` now fills all its polygons as
one region, as Windows does, so with ALTERNATE two overlapping polygons
leave their overlap empty. Before, each polygon was filled on its own and
the overlap was painted twice.

## An ellipse is a polyline

With the polygon rule settled, the ellipse could be done the same way.
Windows does not have a separate wide-ellipse rasteriser. In Wine's DIB
driver, which matches it, `Ellipse` is `RoundRect` with corners the size
of the rectangle, and `RoundRect` turns its outline into points and hands
them to the same `pen_lines` that `Polyline` uses:

```mermaid
sequenceDiagram
    participant App
    participant GDI as RoundRect / Ellipse
    participant Q as ellipse_first_quadrant
    participant Pen as pen_lines (Polyline's)
    App->>GDI: Ellipse(10,10,20,20)
    GDI->>Q: 10 x 10
    Q-->>GDI: (9,5) (9,6) (8,7) (7,8) (6,9) (5,9)
    GDI->>GDI: mirror left-right, then top-bottom: 24 points
    GDI->>Pen: closed polyline of the 24 points
    Pen-->>GDI: one pixel each, or the wide pen's region<br/>(bands, joins, dashes)
    GDI->>GDI: brush: CreateRoundRectRgn of the same box,<br/>less the pen's region
```

The quadrant is Alois Zingl's integer ellipse algorithm, the same one
`CreateRoundRectRgn` and `CreateEllipticRgn` use, so the outline and the
interior agree. For a 10×10 ellipse the top row of the outline is x 13 to
16 on row 10, and the interior's top row is x 12 to 17 on row 11. The
new test checks those pixels.

The consequences of drawing it as a polyline:

- **A wide ellipse has joins.** With `CreatePen(PS_SOLID, 3, …)`, which
  has round joins, every vertex of the trace gets a round join, and the
  band follows the trace's steps. OTW used to draw a smooth ring between
  two ellipses, with no caps, joins or dashes.
- **Each pixel is painted once.** The bands and joins form one region,
  and the brush fills the interior minus that region. With `R2_XORPEN`,
  no pixel is inverted twice, which the ring-plus-fill approach could
  not guarantee.
- **`PS_INSIDEFRAME` moves the trace.** The box is pulled in by half the
  pen width before the trace is computed, so the band ends inside the
  original rectangle.
- **Arcs follow `SetArcDirection`.** `Arc`, `ArcTo`, `Chord` and `Pie`
  take the same trace and walk it from the start ray to the end ray,
  counterclockwise or clockwise as the DC says, using Wine's
  `get_arc_points`. OTW used to draw 48 straight segments,
  counterclockwise only. A one-pixel pen now draws exactly the trace's
  pixels, and the end pixel is left out, as it is for any line.
- **`ArcTo` and `AngleArc` are one figure.** The line from the current
  position to the arc's start is the first segment of the arc's
  polyline, so a wide pen joins it to the arc instead of capping both
  pieces. `AngleArc` is an `ArcTo` of the circle, with the direction set
  from the sign of the sweep and then restored. Its angles are floats in
  the fifth and sixth parameters, which an ARM64 program passes in S0
  and S1 rather than in integer registers.

## WidenPath

`WidenPath` replaces a path with the outline its pen would paint. Wine's
`PATH_WidenPath` builds it from the path's points, not from the region.
For each figure it walks one side, adding the start cap, the outer or
inner points of each corner and the end cap, then walks back along the
other side. A mitred corner gets the point `out / cos(90° − |α|/2)` away
along the bisector. For an L from (10,10) to (20,10) to (20,20) with a
4-pixel flat, mitred pen, the result is:

    (10,12) (10,8) (22,8) (22,20) (18,20) (18,10) (20,12)

That is the start cap, the mitre at (22,8), the end cap, and the two
inner offsets of the corner. The inner side crosses itself at the
corner, as Windows' outline also does.

One piece of Wine's version is wrong. A square cap puts its corners at
±45° from the direction *towards the next point*. That places the cap
half a pen width *ahead* of the end, inside the line, so a square-capped
line widens to something shorter than a flat-capped one. OTW puts the
corners at ±135°, half a width behind the end, where the cap is actually
drawn. Wine's tests only check that a widened path has more than six
points, so nothing there pins the exact points. A follow-up issue (#325) asks
for a run on Windows to check them.

`StrokePath` with a wide pen still strokes the path through the pen's
region, not through `WidenPath`. That is what Wine's `stroke_and_fill_path`
does, and the region is the version the `dib.c` hashes confirm. The two
outlines differ in small ways, round joins in particular, so drawing
one through the other would move pixels.

## What it teaches

Two rasterisers can agree on every rectangle and still disagree on every
slope, so a test suite made only of axis-aligned shapes says nothing
about the rule. The difference here is half a pixel in where a row is
sampled, which means each diagonal edge lands on a different pixel. Wine's
code comments describe the intent; stepping its integer arithmetic gave
the actual rule, which is short enough to write as one formula and check
in a unit test.
