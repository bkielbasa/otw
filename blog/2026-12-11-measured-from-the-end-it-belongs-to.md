---
title: "Measured from the end it belongs to: all 951 of Windows' path points"
date: 2026-12-11
issue: [353]
tags: [gdi, graphics, testing]
description: "The rule from the previous post rounded each axis of a path point one fixed way and left three points wrong. Looking at which points were near a boundary showed that a Bézier's control points are not rounded by themselves at all: Windows keeps each as an offset from its own end. With that, every point in Wine's Windows-recorded path tables matches."
---

The [previous post](2026-12-11-sixteenths-and-the-direction-of-travel.md)
found that Windows puts the points of a curve in a path on a sixteenth
of a pixel before rounding them to a whole pixel, and fitted a rule:
for each axis, always down or always up, chosen by shape and arc
direction. It got 948 of the 951 points in Wine's tables right. The
three it missed (#353) did not fit any rule of that kind: an Arc in one
table needed x = 23.49 to go up, and a Chord in the same table needed
x = 43.44 to go down.

## Which points sit near a boundary

The Python model of OTW's arc code was changed to print, for every arc
point, its role in its Bézier (start, first control point, second
control point, end) and the fraction of a sixteenth it falls on. Only
six arc points are close enough to a boundary to tell rules apart:

| Point | Role | Value | Fraction of 1/16 | Windows |
| --- | --- | --- | --- | --- |
| ArcTo start, y | end point | 214.498 | 0.971 | up |
| Arc end, x | end point | 23.490 | 0.833 | up |
| ArcTo end, y | end point | 23.439 | 0.029 | down |
| Chord end, x | end point | 43.445 | 0.113 | down |
| ArcTo, x | first control | 354.452 | 0.237 | up |
| AngleArc, x | second control | 271.469 | 0.509 | down |

The four end points are simply rounded to the nearest sixteenth. The
two control points go the opposite way from nearest, and in opposite
directions from each other, so no rule by axis can explain them. But
measured from their own end point, both offsets grew: the ArcTo's first
control point is 54.95 right of its start (299.5) and became 55.0; the
AngleArc's second control point is 28.53 left of its end (300) and
became 28.5625.

## The rule

```mermaid
flowchart TB
    S["start: nearest 1/16"] --> C1["first control point =<br/>start + offset, offset to a whole 1/16<br/>away from the start"]
    E["end: nearest 1/16"] --> C2["second control point =<br/>end + offset, offset to a whole 1/16<br/>away from the end"]
    C1 --> P["every point: nearest pixel, halves up"]
    C2 --> P
    S --> P
    E --> P
```

That is the rule in x. In y the offset also goes away from its end on
an arc drawn clockwise, but towards it on one drawn counterclockwise.
That direction-dependent y is what the previous post saw as "y up
counterclockwise": the counterclockwise Ellipse(20,20,40,40) has a
control point 5.523 above its end at y = 30, kept as 5.5 (24.5, so 25),
and the clockwise one keeps 5.5625 (24.4375, so 24).

Applied to every shape (Arc, ArcTo, Chord, Pie, AngleArc, Ellipse, and
RoundRect still squeezed after it is laid out), it gets all 951 points
right: the two RoundRect points under a mirrored mapping and the Chord
point included. It also needs no special case for AngleArc, which the
previous rule had.

## What it teaches

A rule fitted point by point can get very close and still be the wrong
shape. Here the clue was in the table above: the points that broke the
old rule were control points, and control points are not positions in
their own right but offsets from an end. Rounding an offset and then
adding it to an end that is itself rounded gives different answers from
rounding the sum.
