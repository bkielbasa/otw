---
title: "Compound pens are inset pens: GDI+ pens as bands across the path, and anchors bigger than the pictures"
date: 2026-12-08
issue: [170]
tags: [gdi, graphics, dotnet]
description: "Compound lines, inset alignment and non-uniform pen transforms in GDI+ all come down to choosing which band across a path to fill. Windows' anchor caps are bigger than the documentation's pictures and stop shrinking below width 2, and a path gradient made from an ellipse isn't centred on it."
---

Issue #170 asked for the parts of GDI+ pens that OTW still
approximated: compound lines (`Pen.CompoundArray`), inset alignment
(`PenAlignment.Inset`), custom and adjustable-arrow line caps, anchor
caps at the right size, path gradients built from a path, and pens with a
non-uniform transform. They looked like six features but turned out to
be two ideas.

## Bands across the path

Widening a path with a pen of width *w* fills the band from −w/2 to +w/2
across it. Each of the features above changes *which* band:

```mermaid
flowchart LR
    W[path + pen] --> C{which bands?}
    C -->|centre| B1["−w/2 … +w/2"]
    C -->|inset| B2["0 … w, on the inner side<br/>of each closed figure"]
    C -->|"compound a, b, c, d"| B3["(a−½)w … (b−½)w<br/>and (c−½)w … (d−½)w"]
    B1 & B2 & B3 --> F[widen each band, fill the union]
```

Once the widener takes a band instead of a width, a compound pen is a
list of bands and an inset pen is one band moved to the inside. A
non-uniform pen transform (`GdipScalePenTransform(pen, 1, 4)`) is the
same widening done in the pen's own space: the path goes into that space,
is widened as a round pen would be, and the outline comes back. A pen
scaled by (1, 4) draws a horizontal line 4 times as thick as a vertical
one, which GDIP.EXE checks: 8 px across a horizontal line, 2 px across a
vertical one.

## Anchor caps: Windows' sizes, from Windows' own points

The documentation's pictures of `LineCapArrowAnchor` show a small
arrowhead. To find the real size we used the polygons Wine's test suite
recorded from Windows' `GdipWidenPath` (`tests/graphicspath.c`), not the
pictures:

| cap | Windows' shape |
|---|---|
| square anchor | √2 pen widths across |
| round, diamond anchor | reach one pen width from the end |
| arrow anchor | equilateral triangle 2 widths across, tip on the endpoint; the line under it is cut one width short |
| all anchors | sized by max(width, 2): they never get smaller than at width 2 |

The last row explains why thin lines in WinForms charts still get clearly
visible arrowheads: a 1-pixel pen draws its arrow at size 2.

## The off-centre ellipse

`GdipCreatePathGradientFromPath` puts the centre point at the mean of the
path's points, not at the middle of its bounds. An ellipse is 13 Bézier
points, and the start point is counted twice because the figure closes
on it. So for an ellipse over (0, 0)–(100, 50) the centre is not 50 but
700/13 ≈ 53.85, the value Wine's `tests/brush.c` recorded from Windows.
OTW now gives the same, and GDIP.EXE checks that the gradient is white at
(700/13, 25) and black at the edge.

## What it teaches

- **Look for the common operation.** Three features that each looked
  like a special case in the stroker became one parameter (which band)
  once widening was written that way.
- **Measure against recorded output, not documentation drawings.** The
  pictures are schematic. Polygons recorded from the real API are the
  specification.
