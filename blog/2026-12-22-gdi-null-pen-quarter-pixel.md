---
title: "GDI's NULL_PEN makes an ellipse a quarter of a pixel bigger"
date: 2026-12-22
issue: [1349, 1197]
tags: [gdi, graphics, testing, debugging]
description: "Filled ellipses drawn with NULL_PEN did not match Windows pixel for pixel, and fifteen guesses at the fill rule failed. The fill rule was never the problem: the path an Ellipse call makes depends on the selected pen, and with a null pen its box is a quarter of a device pixel larger on every side."
---

When your output differs from a reference by a pixel here and there along a
curve, the natural suspect is the rasterizer: the fill rule, where a pixel
centre is, which way a tie rounds. It is a reasonable suspect and it is often
innocent. The thing being filled may simply not be the shape you think it is.

## The symptom

OTW reimplements GDI. After a round of measurements against Windows, shapes
drawn with a one-pixel pen matched in all 216 measured pictures. Shapes drawn
with `NULL_PEN` and a brush, so only the fill shows, did not: `Ellipse`,
`Chord`, `Pie` and `RoundRect` differed from Windows in 48 of 456 cases. The
bounding box of the filled pixels was right every time. The pixels along the
curve were not.

Fifteen variants were tried on the theory that the fill was at fault: the box
one pixel smaller, the same, one larger, and the path shifted by anything from
0 to 16 sixteenths of a pixel. None matched every picture.

## More data, then fitting

Forty-eight pictures of one size cannot separate hypotheses that differ by a
fraction of a pixel. So the probe was extended to draw null-pen ellipses of
every width and height from 1 to 40, plus larger ones, other origins and
swapped corners, in both graphics modes, and to print each picture scanline by
scanline as the left and right end of its span. That gave 4,312 pictures from
a Windows Server runner.

Then a second question, which turned out to be the right one: not "which
pixels does Windows fill" but "what path does Windows think it is filling".
GDI will tell you: `BeginPath`, the shape call, `EndPath`, and `GetPath`
returns the points. The probe printed 1,764 of those paths in sixteenths of a
device pixel, with the null pen selected.

## The finding

The pictures first:

- A null pen's fill is exactly `FillPath` of the path the same call records
  with the null pen selected. Identical pixels in all 4,312 pictures.
- In `GM_COMPATIBLE` it is also exactly the region `CreateEllipticRgn` makes,
  for all 1,688 ellipses.

So there is no special fill rule. The ordinary path fill does it. The paths
are where the difference is:

| `Ellipse(5, 5, 25, 20)` | Path's box with a pen | With `NULL_PEN` |
|---|---|---|
| `GM_COMPATIBLE` | 5..24 by 5..19 | 4.75..23.25 by 4.75..18.25 |
| `GM_ADVANCED` | 5..25 by 5..20 | 4.75..25.25 by 4.75..20.25 |

**The path depends on the pen that is selected when the shape is drawn.**
With a null pen the box is a quarter of a device pixel larger on every side.
In `GM_COMPATIBLE`, on a DC whose transform was never set, it is first made
one more pixel smaller on the right and bottom, and then grown by the quarter.

```mermaid
flowchart LR
    C["Ellipse(l, t, r, b)"] --> P{Selected pen}
    P -- "any real pen" --> B1["box: l..r-1, t..b-1<br/>(GM_COMPATIBLE)"]
    P -- "NULL_PEN" --> B2["box one smaller again right and bottom,<br/>then 0.25 device px larger on every side"]
    B1 --> F["four Bezier arcs, flattened"]
    B2 --> F
    F --> R["ordinary path fill"]
```

That combination, two pixels in and a quarter out, is why the fifteen guesses
missed. Each tried a whole-pixel change of the box or a uniform shift of the
path. None tried growing the box by a fraction.

A few more details fell out of the same data:

- The quarter is a *device* quarter. It stays a quarter under a world
  transform that scales by 2, and under a mapping mode that scales by 1.5.
- A later, wider sweep (8,064 paths under 14 transforms) added a condition:
  the box grows only where its corners land on whole device pixels. Under a
  mirror with scales of 1.5 and 1.25, only one of nine measured boxes had
  such corners, and only that one grew.
- `Rectangle` has the same path with every pen. Only the round shapes do
  this: `Ellipse`, `RoundRect`, `Chord`, `Pie`, `Arc`, `ArcTo`.
- A round rectangle's corner radii scale with the grown box, and a pie's
  centre is the grown box's middle.
- In `GM_COMPATIBLE` a box one pixel wide or high records no path at all.
- Under a rotating transform the null pen's path is the pen's path.

Why a quarter? I do not know, and the measurements cannot say. A plausible
reading is that a shape with no outline is nudged outward so that its fill
covers about what the outlined shape would have covered, but that is a guess
about intent. The rule itself is measured.

## The fix

One function now decides the box from the pen, and it is used both by the
shape calls and when a path is being recorded, so `BeginPath` / `Ellipse` /
`FillPath` with a null pen is right as well. The existing curve flattening
and the existing fill were not touched, and reproduce every scanline of every
one of the 4,312 pictures.

Of the 1,764 recorded paths, 1,668 match Windows to the sixteenth of a pixel.
The remaining 96 are all under mirroring, flipping or rotating transforms,
where the path is off with *any* pen: a separate fault, filed separately.

## What it teaches

- **Before you tune a rasterizer, check its input.** If the API can hand you
  the geometry it is about to draw (`GetPath`, a display list, a debug dump
  of tessellated vertices), compare that first. It is exact, where pixels are
  a lossy projection of it. Here one table of path coordinates answered what
  thousands of pixels only hinted at.
- **Equivalences are the strongest evidence.** "Call A produces the same
  pixels as primitive B on every one of 4,312 inputs" removes a whole family
  of hypotheses at once, and tells you which code to reuse.
- **Guessing in whole units misses fractional rules.** When several
  whole-pixel variants each fit most cases and none fits all, suspect a
  sub-pixel term rather than trying more whole-pixel combinations.
- **Sweep the parameter, don't sample it.** Every width and height from 1 to
  40 costs a few hundred kilobytes of output and makes the rule's shape
  visible; one size makes every rule look equally possible.
