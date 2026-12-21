---
title: "Windows GDI's arcs come from two 32-step tables, not from sin and cos"
date: 2026-12-21
issue: [1193]
tags: [gdi, graphics, testing, debugging]
description: "Arc, Chord, Pie and AngleArc in a GDI path are not exact Béziers of the ellipse: the angle is a table arctangent, the end points lie on the chords of a 32-steps-a-quadrant sine table, and the control points follow from those points. A 4000-pixel circle makes the tables visible."
---

If you reimplement GDI paths, the textbook way to put `Arc(...)` into a
path is: take the angles of the two radials with `atan2`, split the arc
at every quarter turn, and give each part the classic Bézier with
handles `4/3 · tan(θ/4)` long. Ellipse and RoundRect come out exactly
as Windows records them that way. Arcs did not: on small shapes a
handful of points of every arc were one to three sixteenths of a pixel
off (GetPath read back through a 16-to-1 mapping shows the path's 28.4
fixed point), and a dashed or widened arc then landed its dashes
elsewhere. Short parts were the worst: a 1.6-degree piece of a
256-sixteenth circle had its handles 0 and 4 sixteenths long where the
exact ones are 2.4 each.

## Make the error big enough to read

Sixteenths on a 16-pixel circle hide everything behind rounding. So the
probe drew the same arcs on circles of 16, 256 and **4000** pixels
(64000 sixteenths): the same rule then shows its numbers to five
digits. Three things fell out at once.

| 0° to 4°, radius 64000 | handle at start | handle at end | end radius |
| --- | --- | --- | --- |
| exact Bézier | 1489.4 | 1489.4 | 64000 |
| Windows | 1669 | 1310 | 63981 |

The end point is 19 sixteenths *inside* the circle, and the handles
are unequal but sum to the exact pair. Over many angles the radial
deficit is zero at 0, 45 and 90 degrees and otherwise follows
`R·Δ²/2 · f(1-f)` with Δ = 2.8125° = 90°/32: the point is linearly
interpolated between entries of a sine/cosine table with 32 steps a
quadrant. And the point's direction is off too, by up to 9e-5 radians,
antisymmetric about 45°: the angle comes from an arctangent table of
32 steps of `t` on [0, 1], also read linearly.

## The construction

```mermaid
flowchart LR
  R[radial point] -->|quadrant by signs,\nzero counts positive| Q[quadrant]
  R -->|min/max ratio t| A[atan table, 32 steps\nlinear in t]
  A --> T[angle]
  T -->|sin/cos table, 32 steps\nper quadrant, linear| P[point on a chord\n≤ 3e-4 R inside]
  P --> X["X where X·p0 = 1 and X·p3 = 1"]
  X --> C["controls k of the way to X,\nk = 4/3·c/(1+c), c = table cos(half sweep)"]
```

The control points are where the asymmetry comes from. For points on
the unit circle, the lines `X · p = 1` are the tangents, and the
handles `k · |X − p|` with `k = 4/3 · cos h / (1 + cos h)` are the
textbook ones. But `p3` from the table has `|p3| < 1`, so its line
`X · p3 = 1` lies *outside* the real tangent by `1/|p3| − 1`; X slides
along the start's tangent by that offset divided by the sine of the
sweep, which for a 4-degree piece is 270 sixteenths, and two thirds of
that lands on each handle, one longer, one shorter. Even `cos h` in k
comes from the same table: that alone accounts for the last 1e-4 of
the handles' length.

Small arcs (under 3 degrees) use exact sine and cosine, quarters
strictly inside an arc reuse Ellipse's rounding, and AngleArc skips the
arctangent (its angles are given) and makes anything under 90 degrees
one Bézier. With that, all 2640 measured Arc paths of the 16- and
256-pixel shapes but 9 (a point a hair from a half), and every
AngleArc of those circles, are Windows' sixteenths; all arcs of the
older rounds (with pens, mappings, PS_INSIDEFRAME, dashes) match. At
4000 pixels nine in ten paths match and the rest are within six
sixteenths of 64000.

## What it teaches

When an implementation is off by a sixteenth "by a rule not found",
scale the input until the error is hundreds of units: the shape of the
error over the angle (zero at 0, 45 and 90, parabolic in between)
named the table's step before any hypothesis about formulas did. And
an approximated point is not the only damage: everything computed
*from* it, here the tangent lines, inherits the error, amplified by
one over the sine of the sweep for short pieces.
