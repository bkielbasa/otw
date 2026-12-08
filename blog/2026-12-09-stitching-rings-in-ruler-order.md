---
title: "Stitching tessellation rings in ruler order: the reference tessellator's triangles, checked against 7968 patches"
date: 2026-12-09
issue: [216]
tags: [d3d11, graphics, testing]
description: "OTW's tessellator put every point where D3D11's reference tessellator does but joined two rings with its own greedy walk, so the triangles, their order and the number of domain-shader runs differed from hardware. Porting the reference's StitchTransition showed how it joins two rows of any counts: in the order points come in as a factor grows, so a growing factor only changes triangles next to the new points."
---

Direct3D 11's tessellator turns a patch's *tessellation factors* into
points in the patch's domain and the triangles that join them. The domain
shader runs once per point; the rasterizer draws the triangles. Since #184
OTW put every point exactly where Microsoft's reference tessellator
(`CHWTessellator`, published with the D3D11 functional spec in
DirectX-Specs) puts it, fractional partitioning included. The triangles
were still OTW's own.

## The symptom: right points, other triangles

A patch is cut into concentric rings. The outer ring's sides are split by
the edge factors, so a patch meets its neighbours without cracks. Ring 1
and the rings inside it are split by the inside factor. Two neighbouring
rings are joined by a strip of triangles. When the two rows of points have
different counts (an edge factor of 3 against an inside factor of 7, say),
there are many ways to join them.

OTW joined them greedily: walk both rows from corner to corner, and the
next triangle takes whichever row's next point comes first along the
side. Every triangle had the right area and the patch was covered once.
But the result was not the hardware's:

- **Different triangles.** A domain shader that writes a per-vertex value
  (a displacement, a colour) is interpolated across other triangles, so
  edges inside a patch rasterize differently.
- **Different order.** `SV_PrimitiveID` is the patch's, but the order the
  triangles reach the rasterizer decides which wins on equal depth and
  what a stream-output buffer holds.
- **More domain-shader runs.** OTW built each ring side separately, so a
  ring's corner point was stored twice (once for each side) and the domain
  shader ran for it twice. The reference stores each point once.

## How the reference joins two rows

The reference's `TriGenerateConnectivity` and `QuadGenerateConnectivity`
use two stitchers.

`StitchRegular` joins rows whose counts differ by two (a ring to the ring
inside it, both on the inside factor): one triangle at each end, quads in
between, their diagonals mirrored about the side's middle
(`DIAGONALS_MIRRORED`) so the side is symmetric.

`StitchTransition` joins the outer ring (edge factor) to ring 1 (inside
factor), whatever their counts. It walks half a side and mirrors the other
half. The interesting part is the order it advances the two rows in. It
does not compare positions. It goes through a table:

```text
finalPointPositionTable = { 0, 32, 16, 8, 17, 4, 18, 9, 19, 2, 20, 10, 21, 5, 22, 11, 23,
                            1, 24, 12, 25, 6, 26, 13, 27, 3, 28, 14, 29, 7, 30, 15, 31 };
```

Entry *i* is where point *i* of a half edge ends up at the largest factor
(32 points a half). The table is the *ruler function*: as a factor grows
by two, fractional partitioning adds one point a half edge, and the
points come in at the positions the split point gives (`RemoveMSB` in
`ComputeTessFactorContext`): first the middle, then the quarters, then
the eighths. That is the same order #184 ported for placing points.

The stitch loops over the table and, at each entry, advances a row if that
row's half has more points than the entry's final position:

```c
for (i = iStart; i <= iEnd; i++) {
    if (finalPointPositionTable[i] < insideNumHalfTessFactorPoints)
        advance inside;   /* triangle (inside, outside, inside + 1) */
    if (finalPointPositionTable[i] < outsideNumHalfTessFactorPoints)
        advance outside;  /* triangle (outside, outside + 1, inside) */
}
```

So both rows are walked in the order their points were *introduced*, not
in the order they lie. When a fractional factor crosses a count and gains
a point, the stitch gains one step at that point's place in the table,
and every other triangle stays as it was. A greedy walk by position
re-decides the whole side whenever a point slides, so the triangles near
a sliding point flip back and forth as the factor animates.

```mermaid
flowchart LR
    subgraph "outer row: edge factor 5 (half: 2 points)"
        O0((o0)) --- O1((o1)) --- O2((o2))
    end
    subgraph "ring 1: inside factor 3 (half: 1 point)"
        I0((i0)) --- I1((i1))
    end
    S["table entry 0 (pos 0 < 2): advance outside: o0 o1 i0"] --> T["entry 1 (pos 32): nobody"]
    T --> U["entry 17 (pos 1 < 2): advance outside: o1 o2 i0"]
    U --> V["middle: parities differ or odd: quad or triangle"]
    V --> W["second half: the same entries backwards"]
```

In the middle, where the two halves meet, the stitch puts a quad (both
rows odd), a triangle pointing in (inside even, outside odd) or out (the
other way round). Both rows even share their middle point, so nothing is
needed there.

### Indices that are not in a row

The stitchers assume two rows of increasing indices. Two places break
that, and the reference patches the indices as they are written
(`PatchIndexValue`) instead of changing the stitchers:

- **A ring's last side** wraps round to the ring's first point. For that
  side the stitch is given rows starting at 0 and at a made-up base, and
  each index is moved to where its row really is; the index one past each
  row's end becomes the ring's first point.
- **Even quads.** When a quad's shorter inside axis is even, the innermost
  ring is a row of points, stored once. The ring's third side runs back
  along it, so its indices are counted down from the far end
  (`baseIndexToInvert`, `indexInversionEndPoint`). A strip of quads in the
  middle of an odd quad is handled the same way.

```mermaid
sequenceDiagram
    participant C as QuadGenerateConnectivity
    participant P as PatchIndexValue
    participant S as StitchTransition / StitchRegular
    C->>P: side 3: inside rows from 0, outside from N
    C->>S: stitch(0, N)
    S->>P: index 5 (outside)
    P-->>S: 5 + delta (its real place)
    S->>P: index N + last (one past the row)
    P-->>S: the ring's first point
    C->>P: patching off
```

## Checking it

OTW's port keeps the reference's structure: the points in its order (the
outer ring clockwise from a corner, then each ring spiralling in), and the
stitchers, the transition table, the two index patches and the centre
strip as they are. The reference C++ is self-contained enough to compile
with a two-line shim (its own `fmin`/`fmax` collide with `<cmath>`), so
the port was checked against it: 7968 patches (triangles and quads, all
four partitionings, both windings, random factors from 1 to 64 and every
small integer combination) gave the same points, to the 16.16 bit, and
the same index lists, index for index. None differed.

The unit tests pin a few of those lists, one per kind of join: a triangle
of factor 2 (a fan of six round its centre, worked by hand), a triangle
whose edges of 3, 1 and 2 meet an odd ring, a quad whose even short axis
ends in a row of points, a quad whose odd short axis ends in a strip of
three quads with its middle quad cut the other way, and a fractional_even
triangle with two rings.

For triangle_ccw the reference turns each triangle by swapping its last
two indices; OTW's old code worked out each triangle's winding from its
area. And line output, which D3D11 only allows for isolines, lists the
points in order (`DumpAllPointsAsInOrderLineList`) rather than each
triangle's edges.

## What it teaches

- **Points matching is not tessellation matching.** Connectivity and
  order are part of what hardware produces; anything that depends on
  interpolation inside a patch or on primitive order can tell the
  difference.
- **Stitch in introduction order, not position order.** Ordering the
  join by when points appear, rather than where they are, is what makes
  fractional tessellation morph smoothly: a growing factor changes only
  the triangles next to the point that grows in.
- **When a reference implementation exists, run it.** A transliteration
  with two index-remapping contexts is easy to get subtly wrong; a diff
  against the original over thousands of inputs settles it in a minute.
