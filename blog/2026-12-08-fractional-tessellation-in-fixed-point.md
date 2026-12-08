---
title: "Fractional tessellation in 16.16 fixed point: two segments that grow out of the middle, and a pow2 mode the hardware never rounds"
date: 2026-12-08
issue: [184]
tags: [d3d11, graphics, testing]
description: "OTW's tessellator rounded a fractional factor up to a whole number of equal segments, so an animated factor made the mesh jump. D3D11's reference tessellator places each point on two lattices, the factor rounded down and rounded up, and blends them in 16.16 fixed point. Porting it showed that pow2 partitioning is plain integer partitioning to the hardware, and that fractional_odd quietly keeps a ring inside any edge above 1."
---

Direct3D 11's tessellator splits the edges and the inside of a patch by
*tessellation factors* that a hull shader computes per patch. With
`integer` partitioning a factor of 3.5 is rounded up to 4 equal segments.
With `fractional_odd` and `fractional_even` partitioning it is not: the
point is that a factor animated from 3 to 5 changes the mesh smoothly,
with new points growing out of existing ones instead of popping in.

OTW's software device (#149) had the four modes, but the fractional ones
only rounded differently: up to the next odd or even count, then split
evenly. A factor of 3.5 gave 5 equal segments with `fractional_odd`, and
the same 5 segments at 3.1 and at 4.9. Issue #184 was to place the points
where the hardware does.

## What the reference does

The behaviour is defined by Microsoft's reference tessellator
(`CHWTessellator` in the DirectX-Specs repository), which every vendor's
fixed-function unit matches. It does everything in 16.16 fixed point, so
"close enough" floating-point code gets the right shape but not the right
points. Per edge it computes a context once:

- the factor is clamped (integer and pow2 to [1, 64], fractional_odd to
  [1, 63], fractional_even to [2, 64]; NaN goes to the lower bound),
- halved, and the half rounded down and up (`floor`, `ceil`; for odd
  partitioning, rounded at the halves so that the counts stay odd),
- the fraction between them,
- the number of points on half the edge, and where the *split point* is:
  the segment in the middle for odd partitioning, the one next to it for
  even.

Then `PlacePointIn1D` puts point *q* of the half-edge on two lattices, one
of `floor` segments and one of `ceil` segments, and blends the two places
by the fraction. The other half of the edge is the mirror image. The
reciprocals of the floor and ceil counts come from a 65-entry table of
rounded fixed-point values, not from a division, and the factor itself
reaches fixed point through a round-half-to-even conversion. Each of those
is a place where a float version lands a few units of 2^-16 away.

```mermaid
flowchart LR
    F["factor 3.5<br/>(fractional_odd)"] --> C["clamp to [1, 63]<br/>half of (3.5 + 1) = 2.25"]
    C --> L["floor lattice<br/>3 segments"]
    C --> H["ceil lattice<br/>5 segments"]
    L --> B["blend each point's two places<br/>by the fraction 0.25<br/>(16.16 fixed point)"]
    H --> B
    B --> M["mirror the half edge"]
    M --> P["0, 0.3, 0.35, 0.65, 0.7, 1"]
```

## What the points look like

For a factor of 3.5 the two modes split an edge like this:

| Partitioning | Points along the edge |
|---|---|
| integer (4 segments) | 0, 0.25, 0.5, 0.75, 1 |
| fractional_odd | 0, 0.3, 0.35, 0.65, 0.7, 1 |
| fractional_even | 0, 0.3125, 0.5, 0.6875, 1 |

`fractional_odd` at 3.5 has five segments, but two of them are short (0.05
each) and sit either side of the middle one: they grew out of it at 3.0
and reach full size at 5.0. At 3.001 they are 0.00009 long, at 4.999 the
five segments are within 0.0001 of 0.2. `fractional_even` shrinks the two
middle segments the same way, growing a new pair out of the centre point.
Because each point moves continuously with the factor, the animated patch
morphs instead of popping; that is what the unit test
`a_fractional_factor_morphs_where_an_integer_one_pops` checks on quad and
triangle patches: raising every factor from 3.01 to 3.02 moves no point of
the fractional modes by more than 0.01 and keeps the same triangles, while
raising an integer factor from 3 to 3.01 adds a segment and moves points by
more than 0.05.

```mermaid
timeline
    title fractional_odd: one edge as its factor grows
    3.0 : 3 equal segments
    3.001 : two new segments 0.00009 long beside the middle one
    3.5 : 0, 0.3, 0.35, 0.65, 0.7, 1
    4.999 : 5 segments within 0.0001 of 0.2
    5.0 : 5 equal segments, two more start to grow
```

The inside of a patch uses the same placement for each ring: ring *r*'s
corners sit at point *r* of the inside factor's edge, and its sides are
split by the inside factor's lattice, which is why
`inner_rings_sit_on_the_inside_factors_points` checks the inner ring
against `edge_points` of the inside factor rather than against a uniform
inset.

## Two details that only reading the reference shows

**pow2 is integer.** OTW rounded a pow2 factor of 5 up to 8 segments. The
reference tessellator does not: it treats `pow2` exactly as `integer`.
Rounding to a power of two is the job of the hull shader, through HLSL's
`Process*TessFactors` helpers; a hull shader that writes 5 with pow2
partitioning gets 5 segments. The old unit test asserted 8 and was changed.

**fractional_odd keeps a picture frame.** With odd partitioning an inside
factor of 1 would give no inner ring at all, and the outer edges would be
stitched straight to the centre. The reference raises the inside factor to
just above 1 (1 + 2^-16) whenever any edge factor is above 1 + 2^-17, so a
patch with edges of 3 and an inside of 1 still has a tiny ring that the
edges are stitched to. `fractional_odd_keeps_a_picture_frame_inside_edges_above_one`
pins that.

## Checking it on a real program

The unit tests pin the reference's numbers: each value in the table above
was worked through the reference's fixed-point steps by hand and is
compared with a tolerance of 0.00002, about one unit of 2^-16. The test program D3D11TS (64- and
32-bit, run headless by `tests/d3d11_vm.rs` and on OTW booted in a QEMU VM)
tessellates a 160-pixel quad patch with every factor 3.5 into *points*
(`outputtopology("point")`), once with `fractional_odd` and once with
`fractional_even`, and reads the render target back. Along the patch's
bottom and left edges it expects points at 48, 56, 104 and 112 pixels for
odd and at 50, 80 and 110 for even, and none at 40 and 120, where four
equal segments would put them.

## What it teaches

A "reference implementation" that defines hardware behaviour is a spec in
the form of code: its fixed-point rounding, lookup tables and special cases
(the picture frame, the minimum tessellation when all factors are 1) are
the behaviour. Porting it literally, then pinning its outputs in tests
computed from its own arithmetic, was quicker and more reliable than
deriving the placement from the documentation's prose, which describes
the morphing but none of the numbers.
