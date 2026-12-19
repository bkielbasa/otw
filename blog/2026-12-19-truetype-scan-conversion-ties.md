---
title: "Is a pixel centre on the outline inside it? What the TrueType scan conversion rules leave open, measured on Windows"
date: 2026-12-19
issue: [1033]
tags: [fonts, gdi, graphics, testing, emulation]
description: "With outlines equal to Windows' to the 64th of a pixel, a spec-following TrueType scan converter still got 27 of 846 glyph bitmaps wrong. 2601 made-up glyphs on a CI runner showed the unwritten parts: ties decided by the direction of the crossing, flat edges by the turn, curves cut into whole 64ths at their extremes, and a dropout rule that rounds before it compares."
---

If you rasterise TrueType glyphs and need the same pixels as Windows (an
emulator, a renderer whose text has to match screenshots, a test suite
that compares bitmaps), the scan conversion is the part that looks
finished first. The specification gives six rules; rule 1 says a pixel
is on when its centre is inside the outline, rule 2 says it is also on
when the outline passes exactly through the centre, and the rest is
dropout control. I had an interpreter whose hinted outlines were equal
to `GetGlyphOutline(GGO_NATIVE)`'s for every glyph measured, a scan
converter that followed those rules in floating point, and still 27 of
846 black-and-white bitmaps and 65 of 846 greyscale ones differed from
Windows by a pixel or a level.

The lesson, up front: **"on the outline" is not a geometric predicate in
a real rasteriser, it is a by-product of how crossings are recorded**,
and each by-product is observable. You can measure all of them without
reading anyone's code, with a font you build yourself.

## The probe: a font where a unit is a 64th of a pixel

A font with 2048 units per em, selected at 32 pixels per em, has units
of exactly 1/64 pixel: the scan converter's own grid. If the glyphs have
no instructions that move points, the coordinates you write into `glyf`
are the coordinates the scan converter gets. A glyph's program can still
choose the dropout rule (`SCANCTRL`, `SCANTYPE`).

So every question becomes a glyph. An edge on a row of centres: a
rectangle from y = 32. A curve through a centre: solve for the control
point. A curve a hair away from one: the same, a unit off. Each glyph
also carries two small squares far away, so that every bitmap has the
same box and a pixel's position can be read off without thinking.

A Python script builds four such fonts with fontTools (the rule set by
the glyph, by the font's `prep`, and a font with no programs at all),
loads them with `AddFontResourceExW(FR_PRIVATE)` through ctypes on a
GitHub Actions Windows runner, and prints `GGO_BITMAP` and
`GGO_GRAY2/4/8_BITMAP` for each of 2601 glyphs. A second, exact-rational
Python model of the scan converter replays the output in two seconds, so
a hypothesis costs one edit and one run.

```mermaid
flowchart LR
    Q[question: one thing<br/>on a pixel centre] --> G[glyph in a font<br/>1 unit = 1/64 px]
    G --> W[Windows runner:<br/>GetGlyphOutline bitmaps]
    W --> M[exact model<br/>replays 2601 glyphs]
    M -->|all match| R[rule goes into<br/>the real rasteriser]
    M -->|family differs| Q
```

## What the rules leave open, and what Windows does

**A centre exactly on an edge depends on which way the edge goes.** A
contour crossing a scan line upwards turns ink on at the first centre at
or after the crossing; one crossing downwards turns it off after the
last centre at or before it. For a clockwise contour (TrueType's outer
ones: ink on the right) both ends are inclusive, which is rule 2. For a
counter-clockwise one filled the other way round (a component mirrored
by a negative scale: Selawik's `]` is its `[` flipped) the "on" crossing
is to the right of the "off" one, the stretch ends before it starts, and
the centres on both edges are off. A rectangle from 32 to 160 units
covers three pixels one way round and one the other:

```
clockwise        counter-clockwise
  # # #              . . .
  # # #              . # .
  # # #              . . .
```

That one fact explained all 14 differing bitmaps of the font without
instructions.

**A flat edge on a scan line counts by the turns at its ends.** A
horizontal stretch has no crossing of its own. Windows records its two
ends when the contour turns right into and out of it (the stretch is the
top or bottom border of ink) and neither when it turns left; a flat
stretch in the middle of a way up counts at its left end, in the middle
of a way down at its right end. A peak with no flat stretch is recorded
twice at the same place: a zero-width stretch, which is a pixel if it is
on a centre and a dropout candidate if it is not.

**The implied point between two control points is rounded up.** Two
consecutive off-curve points imply an on-curve point at their middle.
The middle of an odd sum is `(a + b + 1) >> 1`: towards plus infinity,
also for negative coordinates. For the greyscale bitmaps the outline is
scaled by four first and the middle taken then, so it is not the same
point as in black and white.

**Curves are cut at their extremes into whole 64ths, then followed
exactly.** My first converter flattened curves into short lines; that
was wrong, and so was the exact curve. Of 192 probes with a curve
passing 1/64 to one side of a centre, the exact curve got 88 wrong.
What fits all of them: a curve is split where it turns back in y, then
in x, and the new points are rounded to whole 64ths, each as "the point
before plus the rounded fraction of the way to the next" (halves away
from zero). A curve whose true peak is at 96.5 units has it at 96 after
the cut, on the centre line. Between the cuts the curve is the exact
parabola. Coarser subdivision (to any size I tried, 60 variants) fits
worse than no subdivision.

**A centre exactly on a curve goes to the chord's side.** With the curve
passing exactly through a centre at its middle or its quarters, the
pixel is on when the curve bulges out of the ink and off when the ink
bulges around it, whichever way the contour runs.

**The smart dropout rule compares rounded numbers.** Rules 4 and 5 turn
on the pixel nearer the middle of a stretch that passes between two
centres. 512 probes with slanted lines put the middle within a quarter
of a 64th of the boundary: the two crossings are first rounded to whole
64ths (a line's as its start plus the rounded offset, halves away from
zero), then added and compared with twice the boundary; equal goes left
or down. My previous best guess (one crossing cut off, the other
rounded) got 90 of 516 wrong.

**Order matters for dropouts.** Rows are swept left to right, then the
columns each from the top down, and a dropout is skipped when the other
of its two pixels is already on. With two dropouts stacked in a column,
bottom-up gives a different glyph (`*` and `<` in a font without
instructions).

**Greyscale is the same thing four times as large**, dropout rule
included: `GGO_GRAY2/4/8_BITMAP` are the black-and-white conversion of
the outline scaled by 2, 4 and 8, counted per pixel. A font with no
programs gets rule 0, a glyph's own `SCANTYPE` is honoured, and
`SCANTYPE` 2, 3, 6 and 7 mean no dropout control.

## Result

| | before | after |
|---|---|---|
| `GGO_BITMAP`, 3 fonts x 3 sizes x 94 glyphs | 27 differ | 1 |
| `GGO_GRAY4_BITMAP` levels, same | 65 differ | 1 |
| font without instructions, 6 sizes | 14 differ | 0 |
| `TextOut` smoothed pixels | 7 differ | 0 |
| 2601 synthetic probes | | 5 differ |

What is left is one thing in two shapes: how a *curve's* crossing is
rounded for the smart rule (Carlito's `&` at 13 pixels picks the lower
pixel where every rounding of the true crossings picks the upper one),
and a centre exactly on a curve a third of the way along it. The probes
that reproduce the first are in the kept data, pinned as known.

## What it teaches

- When a specification says "on the boundary", look for the mechanism,
  not the predicate. Here the mechanism is a list of on-crossings and a
  list of off-crossings sorted separately, and every tie rule falls out
  of it, including the surprising one for mirrored contours.
- Make the unit of your probe the unit of the thing you measure. At one
  font unit per 64th there is no scaling to reason about, and a probe
  that is off by one unit is a different experiment, not noise.
- Probe in families that vary one number (the offset from the centre:
  -2, -1, 0, 1, 2), in all four orientations and both directions. A rule
  that holds on the right edge and fails on the top one is a wrong rule;
  a family that flips at -1 instead of 0 tells you the arithmetic rounds
  before it compares.
- Keep an exact model next to the fast implementation. Rationals in
  Python are slow and never wrong about a tie, which is the only thing
  under test.
