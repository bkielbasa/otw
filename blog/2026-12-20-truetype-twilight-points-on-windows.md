---
title: "Where Windows puts a TrueType twilight point, and why MIRP's cut-in ignores the zone"
date: 2026-12-20
issue: [1034]
tags: [fonts, gdi, testing, emulation]
description: "A TrueType interpreter built from the specification got 12 of 20 twilight-zone probes wrong against Windows. Two rules, measured with one-instruction fonts on a CI runner, fixed all of them and 48 new probes: Windows makes a twilight point along the projection vector, whatever the freedom vector says, and applies MIRP's control value cut-in between zones too."
---

TrueType fonts can keep reference points in the *twilight zone*: an
extra set of points that are not part of any glyph and that a font's
instructions create and then use to place real outline points. A font
that hints diagonals or keeps a stem's width the same at every size
often uses them. If you write an interpreter that has to give the same
pixels as Windows (an emulator, a renderer for documents laid out on
Windows, a test oracle), these points have to land where Windows puts
them, to the 64th of a pixel. Two places where a careful reading of the
specification lands somewhere else are below.

## The symptom

OTW reimplements Win32, GDI's TrueType rasteriser included. Its
interpreter is checked against `GetGlyphOutline(GGO_NATIVE)` on a
Windows runner: fonts made of one-instruction glyphs, built with
fontTools, each glyph printing its outline. The earlier rounds
([the arithmetic post](2026-12-19-windows-truetype-interpreter-arithmetic.md))
had left one family wrong: 12 of 20 glyphs that make a twilight point
with MIAP, MIRP or MSIRP while the projection and freedom vectors point
in different directions, then place a glyph point from it.

The probes that were right all had the freedom vector along the
projection vector. The wrong ones were off by a part of the distance,
in the direction where the two vectors differ.

## Two candidate rules, one measurement

Every move in TrueType goes along the freedom vector and is measured
along the projection vector. Creating a twilight point is a move from
nothing, so the natural reading is: start at the origin (MIAP) or at
the reference point (MIRP, MSIRP) and move along the freedom vector
until the distance measured along the projection vector is the
control value. That is what OTW did.

A new round of 48 probes varied one thing at a time: the freedom vector
along x, along y, along a line through two glyph points, and along the
projection vector; each of the three instructions; then MDRP and MIRP
placing a glyph point from the new twilight point.

```mermaid
flowchart LR
    R["reference point<br/>(or the origin for MIAP)"]
    R -- "d along the freedom vector<br/>(OTW before: 12 of 20 wrong)" --> F["candidate A"]
    R -- "d along the projection vector<br/>(Windows: 0 of 68 wrong)" --> P["candidate B"]
```

Windows puts the new point at `reference + d * pv`, each coordinate a
separate product of the distance with the 2.14 unit vector, rounded to
the nearest 64th. The freedom vector plays no part: with it along x or
along y the point is in the same place. Its original and current
positions are both set there.

That made 8 of the 12 wrong probes right. The other four all placed a
*glyph* point with MIRP from the *twilight* point.

## MIRP's cut-in between zones

MIRP takes a distance from the control value table, but if that value
is further than the control value cut-in from the distance the outline
actually has, it keeps the outline's distance. Some interpreters apply
that test only when both points are in the same zone (FreeType is one,
with a comment saying the specification is unclear here), and OTW did
the same: from a twilight point to a glyph point, the control value
was always used.

The four probes were exactly those where the control value was further
than the cut-in from the original distance. On Windows the outline's
distance wins there too: the cut-in holds between zones.

| Probe family | Before | After |
|---|---|---|
| `t`: twilight with a slanted projection vector (20) | 12 wrong | 0 |
| `T`: twilight, each freedom vector, each instruction, then MDRP and MIRP (48) | n/a | 0 |
| every other measured outline (846 glyphs of 17 fonts) | 0 wrong | 0 |

## ISECT's parallel lines

The same round measured ISECT, which puts a point where two lines
cross. Its crossing arithmetic is still not Windows' (the error
depends on the first line's length and direction, not on where the
second line's ends are), but the parallel case is now known:

- Windows decides the lines are parallel when the first line's
  direction crossed with the second line's 2.14 unit vector, each
  product rounded to the nearest 64th, is zero. Nearly parallel lines
  whose exact cross product is not zero can still count as parallel.
- It then puts the point in the middle of the two lines' middles, each
  middle halved with an arithmetic shift (rounding down), not at the
  sum of the four ends divided by four.

## What to take from it

- A twilight point is not moved: it is *placed*, along the projection
  vector. If your interpreter routes twilight creation through its
  general move function, the freedom vector leaks in.
- Do not gate MIRP's cut-in on the zones being equal if you want
  Windows' pixels.
- Neither of these shows up while the freedom and projection vectors
  agree, or while the control values are close to the outline, which is
  most of the time. One-instruction probe fonts, varied one parameter
  at a time and run on a Windows CI runner, found both in a single
  round. Each probe is a constraint: a change went in only if no probe
  that matched before stopped matching.
