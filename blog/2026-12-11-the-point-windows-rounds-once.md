---
title: "The point Windows rounds once: arcs in a path, a circle that keeps its last pixel, and fills that follow the polygon rule"
date: 2026-12-11
issue: [324, 325, 326]
tags: [gdi, graphics, testing]
description: "Recording Arc, ArcTo, AngleArc, Chord, Pie, RoundRect and Ellipse in a GDI path the way Wine does matched 856 of the 951 points Windows produces. Three small differences from Wine's code, found by listing every point that was off, brought it to 928: Windows rounds an ellipse's points once from the box, keeps AngleArc's circle whole, and takes a Pie's centre from the whole box."
---

Between `BeginPath` and `EndPath`, GDI drawing calls do not draw. They
add points to the DC's path, which a program can then fill, stroke,
turn into a region or read back with `GetPath`. OTW recorded lines,
Béziers, polygons, rectangles, ellipses and text this way, but `Arc`,
`ArcTo`, `AngleArc`, `Chord`, `Pie`, `RoundRect` and `PolyPolyline` went
straight to the screen even with a path open (#324). A path's fill also
used its own scan rule, not the one `Polygon` now uses (#326).

## What Windows records

Wine's `dlls/gdi32/tests/path.c` is the reference here. Its tests make
a sequence of calls in a path and compare `GetPath`'s output with a
table of points that was printed on Windows. There are seven such
tables, 951 points in all: ArcTo, AngleArc, PolyDraw, Rectangle,
RoundRect, Ellipse, and one that calls every path function in a row.
Wine's `ok_path` allows each point to be off by 2 in x and y, because
Wine's own path driver (`dlls/win32u/path.c`) does not produce exactly
Windows' points.

OTW's new tests make the same calls in the same order and compare with
the same tables. They also count how many points are exactly right,
which is the number that showed where OTW and Windows still differed.

An arc in a path is a series of cubic Béziers, one for each quarter of
the ellipse it passes through:

```mermaid
flowchart LR
    A["ArcTo(box, start, end)"] --> B["angles of the start and end rays<br/>in the box's -1..1 square"]
    B --> C{"next quarter boundary<br/>past the end?"}
    C -- no --> D["Bézier to the boundary<br/>(k = 4/3 · (1 − cos h) / sin h)"]
    D --> C
    C -- yes --> E["Bézier to the end"]
    E --> F["ArcTo: current position = end<br/>Chord: close<br/>Pie: line to centre, close"]
```

One detail from the tables looks like a bug but is real Windows
behaviour. `AngleArc(300, 300, 100, 45, 135)` ends on the 180° boundary,
and Windows writes a fourth Bézier whose three points are all
`(200,300)`. Wine's loop produces the same thing: when the end angle is
exactly on a boundary, the test `end > boundary` fails, so the loop runs
one more quarter of length zero. OTW now does the same.

## Porting Wine: 856 of 951

The first version was a direct port of Wine's path driver: the arcs
from `PATH_Arc`, ellipses and rounded rectangles from
`pathdrv_Ellipse` / `pathdrv_RoundRect`, and the bookkeeping from
`start_new_stroke`. The path keeps its own current position, and a line
starts a new figure only when the last point is not that position.
`PolyDraw` stops at the first bad point type but keeps the points it has
already added. Every table passed within Wine's tolerance of 2. Exact
matches:

| Table | Exact | Points |
| --- | --- | --- |
| rectangle | 100 | 100 |
| polydraw | 31 | 31 |
| arcto | 19 | 21 |
| anglearc | 12 | 21 |
| ellipse | 304 | 325 |
| roundrect | 266 | 312 |
| all functions | 124 | 141 |

Listing every point that was off showed three regular patterns, not
scattered noise.

## Three differences from Wine

**AngleArc keeps the whole circle.** All nine AngleArc points that were
off were one pixel short on the right or bottom: `(370,229)` where
Windows has `(371,229)`, and `(379,300)` where it has `(380,300)`. In
GM_COMPATIBLE mode, `Arc` and the other box-based calls leave out the
box's right and bottom edge (the ArcTo table has `(399,222)` for a box
that ends at 400). Wine applies the same rule to `AngleArc`, because it
implements AngleArc as an ArcTo of the box `x ± r`. Windows does not
shrink the box here: `AngleArc` gives a centre and a radius, and the
circle keeps its full size. With that change, 21 of 21 points match.

**An ellipse's points are rounded once, from the box.** Wine builds
`Ellipse(20,20,40,40)` from integer offsets measured from the sides:
`top + round(h)` going down and `bottom − round(h)` coming back up. The
box (after leaving out the edges) is 20 to 39, so `h = 9.5`, which rounds
to 10. That gives 30 on the way down and 29 on the way up, so the figure
does not end where it started. Windows ends at `(39,30)`, the same point
it started from. Its points behave as if each one is the point of the
ellipse in the box, rounded once: `20 + 19 · ½ · (1 + y)`, the formula
Wine's own arc code (`PATH_DoArcPart`) already uses. OTW now builds
Ellipse as four of those quarter arcs, and RoundRect as one quarter arc
in each corner's box:

```mermaid
flowchart TB
    subgraph W["Wine: offsets from each side"]
        W1["top + round(9.5) = 30"] --> W2["bottom − round(9.5) = 29"]
    end
    subgraph X["Windows (and OTW now): one rounding per point"]
        X1["round(20 + 19 · ½ · 1) = 30"] --> X2["round(20 + 19 · ½ · 1) = 30"]
    end
```

This also fixed RoundRect's flat cases. `RoundRect(70,70,50,70,3,5)` in
GM_ADVANCED has height 0, so the corner height is clamped to 0. Windows
then puts every corner point on the rectangle's corners, as if the
corner width were 0 too. OTW now sets both to 0 when either one is.

**A Pie's centre comes from the whole box.** The closing line of
`Pie(52,54,65,68,…)` goes to `(58,61)` on Windows. Wine computes the
centre after leaving out the right and bottom edges, and gets `(58,60)`.
Using the full box, `(52+65)/2 = 58.5` and `(54+68)/2 = 61`, truncated,
gives Windows' point.

After these three changes, 928 of the 951 points match exactly. The
other 23 are all one pixel off, at places where a corner box has a
centre at exactly half a pixel. Windows rounds such a half down on one
side and up on the other, which suggests it computes in fixed point
with its own rounding. The tests require at least the current exact
counts, so a regression shows up as a failure and an improvement only
means raising a number.

## Filling a path the way Polygon does

The previous post ([A pixel is in by its corner](2026-12-10-a-pixel-is-in-by-its-corner.md))
changed `Polygon` to Windows' region rule: on each pixel row, an edge's
x is taken at the top of the row and rounded up. Paths still sampled
pixel centres. Windows and Wine store a path as integer device points
and pass them to the same code `CreatePolyPolygonRgn` uses. OTW now
does the same for `FillPath`, `StrokeAndFillPath`'s fill, `PathToRegion`
and `SelectClipPath`: the figures, rounded to whole device points, are
passed to `gfx::polypolygon_spans` as a single polygon set. The triangle
`(0,0) (6,2) (0,2)` shows the difference:

| Row | Before (centres) | Now (Windows) |
| --- | --- | --- |
| 0 | x 0..1 | nothing |
| 1 | x 0..4 | x 0..2 |

The test checks that `FillPath`, `StrokeAndFillPath` and a plain
`Polygon` paint the same pixels. A second test checks that
`PathToRegion` of a slanted quadrilateral covers the same pixels as
`CreatePolygonRgn` of the same four points.

## WidenPath, still unchecked

#325 asked for `WidenPath`'s points to be compared with Windows. No
recorded data was found: Wine's `test_widenpath` only checks that the
result has more than six points. The new tests pin what OTW does now,
with each point worked out by hand from Wine's `PATH_WidenPath`: bevel and
round joins, a closed square that becomes two outlines, a dashed pen
that widens like a solid one, and a pen width that stays in logical
units under a 2× mapping. The issue stays open until someone runs these
cases on Windows.

## What it teaches

A tolerance in a reference test can hide the differences that matter.
Wine's ±2 let every table pass on the first try. Counting exact matches
and printing the points that were off showed three systematic
differences, each explained by a single rule, and each rule was visible
from one point: `(371,229)`, `(39,30)` at the end of a figure, and
`(58,61)`.
