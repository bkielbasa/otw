---
title: "Sixteenths, and the way round: how Windows rounds the points of an ellipse and an arc in a path"
date: 2026-12-11
issue: [339, 340, 341]
tags: [gdi, graphics, testing]
description: "The last points OTW's paths had wrong against Windows were a pixel off where a value lay near a half. They fit one rule: each point goes to a sixteenth of a pixel first, down or up by axis, and which way depends on the arc direction, with arcs turned the other way from ellipses. Plus a rounded rectangle squeezed after it is laid out, AngleArc's whole circle on screen, and GDI's own Bézier splitting."
---

The [previous post](2026-12-11-the-point-windows-rounds-once.md) brought
OTW's GDI paths to 928 of the 951 points that Wine's
`dlls/gdi32/tests/path.c` recorded on Windows. All 23 that were left
were one pixel off, and all were places where the exact value was at or
near a half: 37.5, 24.477, 214.498. Wine's own path code rounds them the
same way OTW did, so Wine's tests pass only because they allow an error
of 2. This post is about finding the rule behind those 23 (#339), and
two smaller things that came with it: AngleArc and Pie as drawn on the
screen (#340), and how FlattenPath turns a Bézier into lines (#341).

## A model to test rules against

Every candidate rule needed checking against all 951 points, and a
remote test build takes minutes. So the arc code was copied into a short
Python script, which reproduced OTW's output exactly (the same 23 points
off), and each idea became a few lines in it. The script printed, for
every point whose exact value is within 0.15 of a half, the value,
Windows' answer and the box and arc direction it came from.

One pair in that list settled what kind of rule this is:

| Ellipse(20,20,40,40), GM_ADVANCED | exact y | Windows |
| --- | --- | --- |
| counterclockwise, control point near the right end | 24.4772 | 25 |
| clockwise, the same control point | 24.4772 | 24 |

The same point, computed from the same numbers, comes out differently
depending only on the arc direction. No rounding of the final value can
do that. The value Windows rounds must already differ: it is stored in
some coarser form first, and the direction decides which way that first
step goes.

## Sixteenths

GDI keeps path points in 28.4 fixed point (FIX): sixteenths of a pixel.
If a point is first cut to a sixteenth, down or up, and only then
rounded to a pixel (halves up, as `GetPath` does), 24.4772 becomes
either 391/16 = 24.4375, which rounds to 24, or 392/16 = 24.5, which
rounds to 25. Trying every combination of "down" and "up" for x and for
y, in each direction, against the ellipse table gave one clear winner:

```mermaid
flowchart LR
    P["exact point<br/>(x, y)"] --> X["x · 16, down"]
    P --> Y{"arc direction"}
    Y -- counterclockwise --> YU["y · 16, up"]
    Y -- clockwise --> YD["y · 16, down"]
    X --> R["÷ 16, to the<br/>nearest, halves up"]
    YU --> R
    YD --> R
```

With it, all 325 Ellipse points match, including the ones drawn under
mirrored and scaled mapping modes.

Arcs (Arc, ArcTo, Chord, Pie, AngleArc) follow the same scheme turned
round on both axes: x goes up, and y goes up clockwise and down
counterclockwise. `ArcTo(200,200,400,300,…)` starts at y = 214.498,
which Windows records as 215 (up to 214.5, then half up), and its second
quarter has x = 354.45 at 355. That is what one would see if Windows
built an ellipse as arcs turned through 180 degrees, so that "down" in
one is "up" in the other. AngleArc, whose circle Windows does not
shrink, is the exception: its x goes down as an ellipse's does
(x = 271.469 is 271 on Windows; up would make it 272).

## A rounded rectangle is squeezed after it is laid out

RoundRect's off points were all at the middle of a corner, x = 37.5 on
the left of `RoundRect(60,60,35,45,5,2)` where Windows has 37, and
56.5 on the right where it has 57. No rule for halves gives 37 on one
side and 57 on the other. The answer was in where the corners are put.
In GM_COMPATIBLE a shape leaves out its right and bottom edge; OTW, like
Wine, took the edge off first (35..59) and laid out corners of 5 in
that. Windows lays the corners out in the whole rectangle (35..60) and
then squeezes the figure into 35..59:

```
left corner's top:   35 + 2.5           = 37.5  (Wine, OTW before)
                     35 + 2.5 · 24/25   = 37.4  → 37 (Windows)
right corner's top:  35 + 22.5 · 24/25  = 56.6  → 57 (Windows)
```

The corners' size is limited by the whole rectangle too, which fixed a
rounded rectangle whose corners are larger than it.

## What is left

With both changes, the exact counts went from 928 to 948 of 951:

| Table | Before | Now | Points |
| --- | --- | --- | --- |
| arcto | 19 | 21 | 21 |
| anglearc | 21 | 21 | 21 |
| ellipse | 319 | 325 | 325 |
| roundrect | 302 | 310 | 312 |
| all functions | 136 | 140 | 141 |

Three are left. Two RoundRect points under a mapping that mirrors x
(x scaled by −2) round down where Windows rounds up, and one Chord point
in the all-functions table, x = 43.44, goes down on Windows where the
arcs' rule takes it up, while an Arc in the same table needs up for
23.49. A rule by axis and direction cannot give both, so Windows' arc
arithmetic differs in some other way that these tables do not show. The
rule here is a fit to recorded points, not Windows' code: it explains
all but three of 951, and the tests require the new counts, so a change
that loses one fails.

## AngleArc and Pie on the screen

The path work had shown that Windows keeps AngleArc's circle whole
(`AngleArc(300,300,100,…)` reaches x = 400, where an Arc of the box
200..400 stops at 399), and closes a Pie at the centre of the whole
box. OTW drew AngleArc as Wine does, an ArcTo of the box `x − r .. x + r`,
whose ellipse paints x − r to x + r − 1: a circle not centred on its
centre. It now draws the box one pixel larger to the right and bottom,
so radius 5 round (20,20) paints 15 to 25 on both axes. The drawn Pie
already closed at the whole box's centre (`left + width / 2`, as Wine's
DIB driver does), so a test now pins that.

## Béziers, split as GDI splits them

FlattenPath, and the fill of a path with curves, used to sample each
Bézier at up to 64 evenly spaced points. Wine's `GDI_Bezier`
(`dlls/win32u/painting.c`) splits a curve in half at its midpoint, in
sixteenths of a pixel with each midpoint rounded half up, until the
control points lie between the ends and within a pixel of the line
between them, at most eight levels deep. OTW now does the same, for
FlattenPath, path fills and widening, and for PolyBezier on the screen.
The rounding makes the result slightly uneven: the arch
`(0,0) (0,40) (40,40) (40,0)` becomes nine lines through
`(13,28) (20,30) (27,28)` but `(6,23)` on the left and `(34,23)` on the
right. No table of Windows' flattened points was found, so the test pins
`GDI_Bezier`'s points, worked out with a line-for-line copy of its C.

## What it teaches

A point that rounds differently depending on the direction it was drawn
in is a strong clue: the value was already rounded once, somewhere
coarser than the final result, before the step one can see. Listing the
near-half values next to Windows' answers and the conditions that
produced them, rather than only the wrong points, is what made the
pattern visible.
