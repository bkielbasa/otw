---
title: "TrueType's ISECT on Windows is not the intersection: reading a fixed-point routine from 5835 outputs"
date: 2026-12-20
issue: [1034]
tags: [fonts, gdi, testing, debugging]
description: "Windows' TrueType interpreter puts ISECT's point up to ten 64ths of a pixel away from where the two lines cross, and several hundred guessed formulas could not say why. A sweep of one number at a time showed a sawtooth whose period was the second line's run, which named the routine: three rounded divisions by that line's slope. It then matched 5835 measured crossings, 984 of them never seen while fitting."
---

`ISECT` is the TrueType instruction that moves a point to where two
lines cross. The specification says what it does, not how, and the
"how" is visible: every coordinate in the interpreter is a whole number
of 64ths of a pixel, so the answer is rounded somewhere, and a hinted
outline that goes through `ISECT` comes out a 64th or two different
depending on where.

A font with one-instruction glyphs, loaded into GDI on a Windows CI
runner and read back with `GetGlyphOutlineW(GGO_NATIVE)`, gives the
points exactly as the interpreter left them. Against that, an
interpreter that computed the crossing with rounded products got 165 of
435 crossings wrong. Rounding the exact crossing to the nearest 64th
got 95 wrong, and broke five that had been right. Two rounds of guessing
at the arithmetic (products over 64 with each rounding, 16.16 and 2.14
ratios, unit vectors, normalising either line to a power of two:
several hundred variants) explained nothing. One probe put the point
2871 64ths from the exact crossing.

What follows is how the routine was read off its outputs instead, in
three steps that would work on any fixed-point routine you can call but
not see.

## Step 1: one number at a time, densely

The earlier rounds had varied one thing at a time, but sparsely:
fifteen lengths of line A, a dozen slopes of line B. The errors looked
like noise. The fix was density. Line B was held at (0, -37) to
(333, 111), which crosses the x axis at 83.25, and line A lay along
the x axis from -L to L, for every L from 1 to 128:

| L | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 | 19 | 20 | 21 | 22 | 23 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Windows' x | 73 | 74 | 73 | 74 | 93 | 90 | 86 | 86 | 83 | 81 | 81 | 80 | 80 | 86 | 87 | 85 | 85 | 83 | 82 | 82 | 81 | 81 | 85 |

Not noise: a sawtooth. It jumps up at L = 5, 14, 23, 32, ... and
drifts down in between, with a period of exactly 9. Line B runs 333
across and 148 up, and 333 : 148 is 9 : 4. A period equal to one
line's reduced run means that line's *slope* is in the arithmetic as an
exact ratio, and that something multiplied by it is being rounded to a
whole 64th. That rules out every unit-vector scheme at once (a unit
vector in 2.14 has no period of 9) and every scheme built on the cross
product of the two directions.

## Step 2: make all but one term exact

With A starting at the origin, the vector from A's start to B's start
is (0, -37), and nothing about it depends on A's length n. The same
sweep then gives numbers that can be factored by hand:

| n (A is (0,0) to (n,0)) | 2 | 3 | 4 | 5 | 7 | 9 | 10 | 12 | 20 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Windows' x | 74 | 111 | 74 | 93 | 86 | 83 | 93 | 89 | 82 |
| n × 37 / x | 1 | 1 | 2 | 2 | 3 | 4 | 4 | 5 | 9 |
| n × 4 / 9 | 0.89 | 1.33 | 1.78 | 2.22 | 3.11 | 4 | 4.44 | 5.33 | 8.89 |

Windows' x is n × 37 / round(4n / 9), rounded. The 37 is how far B's
start is below A; round(4n / 9) is A's length times B's slope, as a
whole number of 64ths. A two-64th line against a slope of 4/9 gives
8/9, which becomes 1, and the answer is 2 × 37 = 74 where the lines
cross at 83.25. (At n = 1 the product rounds to 0, and Windows answers
with its parallel-lines case.) Negative n gave the same x: the
rounding is symmetric about zero.

That is the whole shape of the routine. Divide the line equations
through by B's longer side, so that B's slope `s` is at most 1:

```
N = round(ex × s) - ey        (ex, ey: from A's start to B's start)
D = round(dAx × s) - dAy      (dAx, dAy: A's direction)
point = A's start + round(dA × N / D)
```

with x and y exchanged when B is steeper than 45 degrees. It is the
intersection formula with numerator and denominator each divided by
B's longer side and rounded to a 64th *before* the final division. The
loss is in D: it is roughly A's length, so a short A has a D of a few
64ths, with a rounding error of up to half of one.

## Step 3: enumerate the roundings, and let ties decide

The shape leaves a family of details: is the slope a 2.14, 16.16 or
2.30 fraction or an exact ratio, and how does each of the five
divisions round? A harness ran every member against all the measured
crossings (4707 by then):

| Variant | Wrong of 4707 |
| --- | --- |
| slope and N/D as 2.30 fractions, all rounded to nearest (the best of 4608 fraction variants) | 83 |
| slope exact (`a × b / c` in one step), N/D as a 2.30 fraction, truncated | 7 |
| every division `a × b / c` in one step, to the nearest, halves away from zero | 0 |

The cases that tell these apart are exact ties. With the slope kept as
a fraction, 300 × 37/40 comes out a hair under 277.5 and rounds down;
Windows rounds it up, so the multiplication and the division are one
step with the full product in between. Seven crossings whose final
`dA × N / D` is exactly a half (355.5, -27.5, 7.5) need the last
division to be one step too, halves away from zero. Nothing else in
the data could have separated them, which is an argument for probes
with small integers: random lines of several hundred 64ths almost
never hit a tie.

## Checking it on lines it had not seen

A rule fitted to data proves little on that data. A further round
measured 1128 crossings chosen after the rule was fixed: random lines
within 600 and within 5000 64ths, B at exactly 45 degrees (where the
two branches meet), nearly parallel lines, tiny lines (ties, and D = 0),
and lines of no length. The 984 with two real lines all matched. Of
the first 48 with a line of no length, 32 did not; 96 more of those,
each kind of line against each, showed the last part of the structure,
which no real line can show:

```mermaid
flowchart TD
    S["ISECT: A = a0..a1, B = b0..b1<br/>e = b0 - a0, dA = a1 - a0, dB = b1 - b0"] --> H{"dB.y = 0?<br/>(B along x, or no length)"}
    H -- yes --> HV{"dA.x = 0?"}
    HV -- yes --> P1["point = (a0.x, b0.y)"]
    HV -- no --> ND1["N = -e.y, D = -dA.y"]
    H -- no --> V{"dB.x = 0?"}
    V -- yes --> VH{"dA.y = 0?"}
    VH -- yes --> P2["point = (b0.x, a0.y)"]
    VH -- no --> ND2["N = e.x, D = dA.x"]
    V -- no --> F{"|dB.x| >= |dB.y|?"}
    F -- yes --> ND3["N = round(e.x dB.y / dB.x) - e.y<br/>D = round(dA.x dB.y / dB.x) - dA.y"]
    F -- no --> ND4["N = e.x - round(e.y dB.x / dB.y)<br/>D = dA.x - round(dA.y dB.x / dB.y)"]
    ND1 --> Z{"D = 0?"}
    ND2 --> Z
    ND3 --> Z
    ND4 --> Z
    Z -- no --> X["point = a0 + round(dA N / D)<br/>each coordinate on its own"]
    Z -- yes --> M["parallel: the middle of the two lines' middles,<br/>each (p + q) >> 1"]
```

A line B of no length counts as a line along x through its point, and
an upright A (or an A of no length) meets a B along x at (A's x, B's
y) without any division. "Parallel" is simply D = 0 after the
rounding, which is why Windows calls some lines parallel that are not
(a short A against a shallow B) and crosses others that nearly are.
An earlier rule in the same interpreter, "parallel when A's direction
crossed with B's 2.14 unit vector rounds to nothing", had fitted every
probe of its round and was wrong: it was a different quantity that
happened to round to zero for the same lines.

The count, over every measured crossing:

| | Wrong before | Wrong after |
| --- | --- | --- |
| the three earlier rounds (435 crossings) | 165 | 0 |
| the dense sweeps (4272) | 2569 | 0 |
| the hold-out round (1128) | 662 | 0 |

## What to take from it

- **Sweep densely before you hypothesise.** Fifteen sample lengths
  looked random; 128 consecutive ones showed a period, and the period
  (the reduced run of one line) named the operand and the operation.
  A periodic error in a fixed-point routine is a rounded product, and
  the period is the reciprocal of the factor.
- **Pin all but one term to exact values**, so that the output
  factors by hand. Starting line A at the origin removed one of the
  two rounded terms and left `n × 37 / round(4n / 9)` in plain sight.
- **Enumerate the roundings by machine and report the space.** Hand
  fitting stops at the first variant that looks right; 83, 7 and 0
  wrong are all "nearly right" by eye.
- **Ties carry the information about rounding**, and only small
  integer inputs produce them.
- **Fit on one set, check on another, then try the inputs that make no
  sense.** Lines of no length are useless to a font and were the only
  way to see the order of the routine's special cases.
- If you write a TrueType interpreter and want Windows' outlines, the
  exact intersection is the wrong answer by up to ten 64ths for short
  lines. The routine above is all of it.
