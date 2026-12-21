---
title: "A dashed GDI pen measures each line in whole pixels: why dots bunch up on one side of an ellipse"
date: 2026-12-21
issue: [1192]
tags: [gdi, graphics, testing, debugging]
description: "Windows GDI lays a geometric pen's dashes along a path by each line's length in whole pixels, rounded down, not by its real length. Between whole pixels nobody notices; along a flattened curve the dots of a dotted ellipse are 86 sixteenths apart going up and left and 110 going down and right."
---

If you reimplement GDI's dashed pens, or compare a renderer with Windows
pixel by pixel, the obvious model of `ExtCreatePen(PS_GEOMETRIC |
PS_DOT, 3, ...)` is: walk the path, and every so many pixels of arc
length put a dot. OTW did this. For a polyline between
whole pixels that is exactly what Windows draws. For an ellipse it is
not, and the difference is not noise: it has a direction.

## The symptom

`WidenPath` turns a path into the outline the pen would fill, and
`GetPath` through a mapping of 16 logical units to a pixel reads that
outline back in sixteenths of a pixel (the trick from
[the post on widening](2026-12-19-how-gdi-widens-a-line.md)). A dotted
round pen 3 wide makes one small closed figure per dot, so the dots'
centres can be read off directly. Along `Polyline (8,12) (55,12)
(55,50)` they are 96 sixteenths apart (a dot and a gap of one width
each), round the corner included. Along `Ellipse(11, 9, 40, 50)`,
measured as arc length on the flattened ellipse:

| where on the ellipse | direction of travel | distance between dots (1/16 px) |
| --- | --- | --- |
| right side | up | 94 |
| top right | up and left | 86 to 89 |
| top left | down and left | 89 to 95 |
| left side | down | 94 to 96 |
| bottom left | down and right | 97 to 110 |
| bottom right | up and right | 91 to 103 |

A length function that depended only on a line's slope would be the same
going both ways along it. This one is over 25% longer going down and
right than going up and left.

## The cause

The ellipse is four Béziers, flattened into 16 lines whose ends are not
whole pixels. The numbers fit one rule exactly: GDI counts the pattern
along a line by the length of the line's vector **in whole logical
units, each component rounded towards minus infinity**.

The first line of that ellipse runs from (640,472) to (622,344) in
sixteenths: -18 by -128, which is -1.125 by -8 pixels. Rounded down that
is -2 by -8, length 8.25 pixels, where the line is really 8.08 long. So
on this line a dot's period of 6 pixels is 6/8.25 of the line: the dots
come closer together. A line going right and down, 91 by 26 sixteenths
(5.69 by 1.63 pixels), counts as 5 by 1: 5.10 for a real 5.92, and the
dots spread out.

```mermaid
flowchart LR
    A["line a to b<br/>in 1/16 px"] --> B["vector in logical units,<br/>each component floored<br/>(-1.125, -8) becomes (-2, -8)"]
    B --> C["L = its length<br/>8.25, not 8.08"]
    C --> D["pattern position s<br/>falls at t = s / L"]
    D --> E["dash end = a + t (b - a),<br/>to the nearest 1/16"]
    E --> F["each dash widened as an<br/>open figure with the pen's caps"]
```

The floor is what makes it one-sided: negative components grow and
positive ones shrink. The same quantity shows up in a second place: a
square cap sticks out by half the pen's width times the line's vector
over this same whole-unit length, so a square cap at the end of an arc
is a little longer or shorter than half the width. Both look like one
routine that normalises a line's direction from integer logical
coordinates. For lines given in whole logical units, which is what
`LineTo` and `Polyline` take, it is exact, which is presumably why it
was never a problem for anybody.

Under a mapping or a world transform the unit is the logical one, not
the pixel, and the components are rounded to the nearest instead. With
a world transform of 1/16, where a logical unit is a sixteenth of a
pixel, the very same points get evenly spaced dots.

## The rest of the rules

With the length settled, 1472 outlines measured on Windows Server 2022
and 2025 (pens 1 to 13 wide, all four dash styles and `PS_USERSTYLE`,
three cap styles, seven transforms and mappings) come out to the
sixteenth with these:

- The built-in styles are in pen widths (3-1, 1-1, 3-1-1-1,
  3-1-1-1-1-1). With round or square caps each dash is a width shorter
  and the caps make it up, so a dot is a line without length: two caps
  round one point. `PS_USERSTYLE` entries are logical units and are
  *not* shortened: the caps stick out of them.
- The pattern restarts with every figure of a path and with every
  `LineTo`, and carries over corners and through a curve.
- A dash keeps the line it started on even when rounding puts its first
  point on the corner: its cap is still across that line, and the
  corner gets a join. Only when the pattern turns exactly at a corner
  does the new dash belong to the next line.
- On a closed figure the last dash runs through the start into the
  first one, as one figure. If it ends exactly at the start, it does
  not.
- Drawing is `FillPath` of that outline, by the usual pixel-corner
  rule, for a geometric pen one pixel wide as well.

## What it teaches

Arc length is the natural parameter for dashes, and an implementation
built on it agrees with Windows on every test made of straight lines
between pixels. The disagreement only appears on flattened curves, and
there it looks like rounding noise until the spacing is tabulated
against direction. Two things made it visible: reading the widened
outline back in sixteenths instead of comparing pixels, and choosing a
pen whose dashes have no length, so that each figure marks one point of
the pattern.
