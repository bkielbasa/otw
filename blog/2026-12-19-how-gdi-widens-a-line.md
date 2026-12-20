---
title: "How Windows GDI widens a line: a polygon pen, half-pixel caps and a corner fill rule, read back in sixteenths of a pixel"
date: 2026-12-19
issue: [1032, 1045, 1081]
tags: [gdi, graphics, testing, debugging]
description: "A 2-pixel round-capped line on Windows is not a rectangle with two half-discs. GDI sweeps a small polygon in 28.4 fixed point, snaps the cap to half pixels and fills by each pixel's top-left corner. A 16-to-1 mapping before GetPath shows the whole outline, and with it OTW draws all 240 measured lines as Windows does."
---

Windows GDI draws a wide line (`CreatePen(PS_SOLID, 2, ...)` and then
`LineTo`) differently from what a geometry textbook suggests. If you
reimplement GDI, test a renderer against Windows screenshots, or need a
Windows program's drawing to match to the pixel, the obvious model is "a
rectangle as wide as the pen, with a half-disc on each end for round
caps". That model is close but often a pixel off. Wine's widener uses
it, and before this work OTW drew 28 of 240 measured lines exactly as
Windows does. Most of the misses were one pixel at a cap or along a
diagonal edge.

This post shows how to make GDI show you its exact outline instead of
guessing from pixels, and what the outline turned out to be.

## Reading the outline, not the pixels

Pixels tell you little about the geometry behind them. GDI keeps a
path's points in 28.4 fixed point (sixteenths of a pixel), and
`WidenPath` turns a path into the outline the pen would fill. You get
the points back with `GetPath`, which maps them through the DC's
current transform. So set a 16-to-1 mapping just before reading:

```c
BeginPath(dc); MoveToEx(dc, x0, y0, NULL); LineTo(dc, x1, y1); EndPath(dc);
WidenPath(dc);
SetMapMode(dc, MM_ANISOTROPIC);
SetWindowExtEx(dc, 16, 16, NULL);   /* 16 logical units ...      */
SetViewportExtEx(dc, 1, 1, NULL);   /* ... per device pixel      */
count = GetPath(dc, pts, types, n); /* points in 1/16 of a pixel */
```

The points come back exactly in sixteenths. The probe
(`scripts/windows-oracle/caps1032.c`, run on GitHub Actions' Windows
Server 2022 and 2025 runners, with the same output on both) prints, for
each line, this outline and the pixels that `LineTo` and
`FillPath(WidenPath)` draw. For a stroked line the two are always the
same pixels, so the outline really is what `LineTo` fills.

A 2-wide round-capped line from (20,30) to (32,30) gives this outline,
in pixels:

```
20.5,29  19.5625,29.0625  19.0625,30  19.5,31   31.5,31  32.4375,30.9375  32.9375,30  32.5,29
```

It is neither a rectangle nor a circle. Three things explain every point.

## 1. The pen is a small polygon

At each width the pen tip is a fixed, convex, centrally symmetric
polygon in sixteenths. One pixel is the diamond (0,±8) (±8,0). Two
pixels is (±8,±16) (±16,0): not the 1-pixel diamond doubled, and not
the same shape turned a quarter. Up to 6 pixels these are hand-made
shapes of up to 16 vertices. From 7 pixels they are circle-like polygons
with 8 vertices, and 16 from 12, each with its axis vertices on the
radius. A pen in a scaling mapping picks its polygon by its device
width, rounded half up. An anisotropic mapping gets an ellipse-like
polygon.

The polygon tables came from the probe: one 1-pixel-long line in each
of many directions, read back as above, and the support points
collected.

## 2. Caps snap to half pixels; the back of the cap is pulled in

For a round cap, GDI takes the polygon vertex furthest to the line's
left (ties go to the largest x, then y). It snaps that vertex to the
nearest half pixel, ties away from zero, and does the same for the
opposite vertex. The vertices round the back of the cap are the polygon's
own vertices, each moved one sixteenth toward the end point. That is
the 19.5625,29.0625 in the outline above, not 19.5,29. All 1215 round
caps the probe drew in every direction follow this rule.

Flat caps snap to half pixels too, along a staircase that turns with the
line's direction. For a 2-wide pen the side point is (0,-1) up to 18
degrees, (0.5,-1) up to 51, (0.5,-0.5) up to 66, (1,-0.5) up to 77, then
(1,0). We found no single formula that reproduces all 1215 flat caps, so
OTW keeps the measured table. A square cap is the flat cap pushed out
along the line by the pen's radius, rounded.

## 3. Pixels are filled by their top-left corner

The outline is filled with the nonzero rule. A pixel is filled when its
top-left corner, the integer point (X, Y), is inside the outline. It is
not tested at its centre. In the example, row 29's span starts at
x = 20.5 on the outline's edge. The first integer point inside is 21,
so row 29 is 21..32. Row 30 passes through 19.0625, so it starts at 20.
Testing pixel centres would give 20..32 for both rows. That is the
"one pixel off at the cap" that the rectangle-plus-discs model shows
again and again.

```mermaid
flowchart LR
    A["LineTo (x0,y0)-(x1,y1)<br/>points in 28.4"] --> B["pen polygon<br/>for the device width"]
    B --> C["caps: support vertex<br/>snapped to 1/2 px,<br/>back vertices pulled 1/16"]
    B --> D["sides: the support points<br/>left and right of the line"]
    C --> E["outline in 1/16 px<br/>(what WidenPath returns)"]
    D --> E
    E --> F["fill, nonzero:<br/>pixel in if its top-left<br/>corner (X,Y) is inside"]
```

## Corners and closed figures

Polylines get the same treatment at their joins. On the inner side the
outline goes into the corner point and back out. On the outer side a
round join walks the polygon's vertices between the two sides, a bevel
goes straight across, and a mitre adds the sides' meeting point rounded
to a sixteenth, within the mitre limit. A closed polygon is widened as
two figures, the right side's joins in order and the left side's in
reverse. With nonzero filling, the hole between them stays empty.

## The same habit elsewhere: PlgBlt

The 28.4 representation shows up in other GDI calls too. `PlgBlt` takes
its three points in sixteenths, but it rounds the mapping's scale and
its offset separately and then adds them. With a 4/3 scale, window
origin 1 and viewport origin 5, x = 14 becomes 18.6875 + 3.6875 =
22.375, not the 22.3125 you get by rounding 22.333 once. One
destination pixel lands exactly on a source pixel boundary because of
that sixteenth. An axis-aligned parallelogram with whole-pixel corners
is not handled this way at all: it goes down the `StretchBlt` path,
including `StretchBlt`'s colour ANDing when it shrinks.

## What it teaches

- When GDI's geometry matters, read GDI's own numbers. `WidenPath` plus
  a 16:1 mapping before `GetPath` returns the exact fixed-point
  outline. That is far easier to fit a model to than pixels.
- "Round" pens are polygons, and caps snap to half pixels. Any widener
  built from circles and exact trigonometry will disagree with Windows
  by a pixel at caps and diagonal edges, however carefully it rounds.
- A pixel is filled when its top-left corner is inside the shape. When
  a fill is off by one only at the left or top edge, suspect a
  centre-sampling assumption first.

With the polygon tables, the cap rules and the corner fill rule, OTW now
draws all 240 measured lines exactly as Windows does, outline and
pixels (`crates/otw-win32-core/src/win32/gdipen/fixed.rs`). The unit
tests replay the probe's output. What is still open (flat-cap rules
without a table, `WidenPath` itself still on the old widener) is
tracked in #1081.

## Addendum: where the polygon comes from

A later round (#1081) answered the question the tables left: how does
Windows build the pen's polygon? It does not keep a table at all. The
polygon is the pen's own `Ellipse`, put in a path and flattened.

`Ellipse` puts four Bézier quarters in the path in 28.4: the ends at
the nearest sixteenth, each control point a whole number of sixteenths
from its end. `FlattenPath` then halves each Bézier, exactly, until
every second difference of its control points is at most two thirds
of a pixel, and rounds each piece's end to the nearest sixteenth. The
probe measured that on 80 ellipses (the largest difference kept is
10.5625 sixteenths, the smallest halved 10.671875). The pen keeps the
half of that polygon from +x round through -y and mirrors it, so it
stays centrally symmetric.

```mermaid
flowchart LR
    R["pen radii in sixteenths<br/>(7.5 px wide: 60)"] --> E["Ellipse: four Béziers,<br/>ends to 1/16, controls whole 1/16 from them"]
    E --> F["FlattenPath: halve until<br/>3 x max |second difference| <= 32"]
    F --> H["keep the half from +x through -y,<br/>mirror it"]
    H --> N["the nib"]
```

That one rule gives every nib measured from 7 pixels up (8 vertices to
11, 12 for 12, 16 from 13, the odd split vertices included), the 2-by-3
and 3-by-2 ellipses of anisotropic mappings, widths up to 300 and radii
that are not whole pixels: 658 round caps out of 658, to the sixteenth.
Below 7 pixels the width is rounded and Windows uses small polygons
that are not that ellipse (a 2-pixel pen is a hexagon, not a diamond).

Two more details fell out. The "pull" of a cap's vertices a sixteenth
towards the end point happens only when the point sits on a pixel
corner; at 139.875 pixels the vertices are where the polygon puts them.
And a one-pixel pen between fractional points follows the diamond rule:
a pixel is lit when the line leaves the diamond |dx| + |dy| <= 1/2 round
its centre, which reproduced 959 of 960 measured lines (#1079).

The lesson generalises: when a table of measured shapes grows
irregularities (12 vertices at one width, 16 at the next), look for the
adaptive algorithm that made them. A flattener's stopping rule explains
uneven vertex counts better than any table can.
