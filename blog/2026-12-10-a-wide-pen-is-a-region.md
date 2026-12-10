---
title: "A wide pen is a region: round corners nobody asked for, gaps in the background colour, and dashes three pixels long"
date: 2026-12-10
issue: [303, 304]
tags: [gdi, graphics, testing]
description: "OTW's ExtCreatePen kept only the pen style, so geometric pens lost their caps, joins, brushes and dashes. Rebuilding pens the way Windows draws them showed that every pen wider than a pixel is a region, that a plain wide pen rounds a rectangle's corners, that an old pen paints its gaps and an extended one does not, and that a cosmetic user style counts in threes."
---

GDI has two kinds of pen. `CreatePen(PS_DASH, 1, colour)` makes the kind
Windows 3.1 had: a style, a width, a colour. `ExtCreatePen` (Windows NT)
makes an *extended* pen. A geometric one (`PS_GEOMETRIC`) has an end cap
(`PS_ENDCAP_ROUND`, `_SQUARE`, `_FLAT`), a join (`PS_JOIN_ROUND`,
`_BEVEL`, `_MITER`, with `SetMiterLimit`), a brush instead of a colour
(hatched, or a bitmap pattern), and optionally its own dash pattern
(`PS_USERSTYLE`). A cosmetic one is always one pixel wide, but it can still
be `PS_ALTERNATE` or have a user style.

Until now OTW's `ExtCreatePen` did this:

```rust
let pen = Pen { style: args[0] & 0xF, width: a(1), color };
```

Everything past the low four bits of the style was dropped, and so was the
brush and the style array. A program asking for a 9-pixel red line with flat
ends and mitred corners got a 9-pixel line with OTW's only kind of end: a
round nib stamped at every pixel. The enhanced metafile recorder from #201
made it visible in another way. It writes an `EMR_EXTCREATEPEN` record for
an extended pen, but there was nothing left to write, so the pen was
recorded as a plain `CREATEPEN` (#304).

The DC brush was a smaller gap of the same kind. `GetStockObject(DC_BRUSH)`
(18) and `DC_PEN` (19) are stock objects that draw in a colour the DC
holds, set with `SetDCBrushColor` and `SetDCPenColor`. OTW's stock table
stopped at 17 (#303).

## Where to find out what Windows draws

The documentation describes pens in words: "PS_JOIN_MITER: joins are
mitered when they are within the current limit". It does not say which
pixels a 9-pixel flat cap covers, or what a mitre that fails the limit turns
into. Wine answers both. Its `dlls/gdi32/tests/dib.c` draws wide pens into
DIBs of every format and compares a SHA-1 of the bits with the hash Windows
produced: "wide pen", "wide pen - flat caps, mitred", "wide pen - square
caps, bevelled", "wide brushed pen", "dashed wide brushed pen". Wine's DIB
driver passes them, so its geometry (`dlls/win32u/dibdrv/objects.c`) is
Windows' geometry. `dlls/gdi32/tests/pen.c` covers the objects themselves:
which `ExtCreatePen` calls fail, and what `GetObject` returns.

OTW now follows that geometry. Each pixel in its tests was worked out by
hand from it, because a hash says *that* a picture differs, not where.

## Every wide pen is a region

The main finding is how Windows draws a pen. A one-pixel cosmetic pen plots
pixels along a Bresenham line. Anything else, meaning any geometric pen or
any pen wider than a pixel, is built as a **region** first and then painted
once with the pen's brush:

```mermaid
flowchart LR
    P[Polyline points] --> S[each segment:<br/>a band as wide as the pen]
    S --> C{ends}
    C -->|round| E[elliptic region<br/>at the end point]
    C -->|square| Q[band lengthened<br/>by half the width]
    C -->|flat| F[nothing]
    S --> J{corners}
    J -->|round| E2[elliptic region<br/>at the corner]
    J -->|miter| M[the faces' intersection,<br/>if within the limit]
    J -->|bevel| B[the faces' corners joined]
    M -->|over the limit| B
    E & Q & F & E2 & B & M --> U[union of all of it]
    U --> R[painted once with the pen's brush<br/>through the DC's ROP2]
```

Three things follow from this.

**Overlaps are painted once.** Where two bands overlap at a corner, the
pixel is in the union once. With `R2_XORPEN` the corner of a polyline is
inverted once, not twice. OTW used to stamp a round nib along the line and
remove duplicates. That got XOR right but drew every end and every corner
round.

**The brush is a real brush.** A pattern pen's bitmap is laid from the DC's
brush origin. A monochrome pattern takes the DC's text colour for its 0 bits
and its background colour for its 1 bits, just as a pattern brush does.

**A plain wide pen has round joins.** `CreatePen(PS_SOLID, 5, red)` has
style 0, and 0 is `PS_ENDCAP_ROUND | PS_JOIN_ROUND`. So `Rectangle` with
that pen draws the four sides as a closed polyline with a round join at
each corner, and the outer corners are rounded. OTW drew the frame as
filled bands with square corners. The test checks the corner pixel: white
with `CreatePen`, red with `ExtCreatePen(PS_GEOMETRIC | PS_JOIN_MITER, …)`.

## A mitre, worked out

For an L-shaped polyline `(10,10) → (30,10) → (30,30)` with a 6-pixel flat
pen, the bands are rows 7–12 (x 10–29) and columns 27–32 (y 10–29). At the
corner each band has a *face*, the short edge across its end. The first
band's end face runs from (29,7) to (29,13), and the second band's start
face runs from (27,10) to (33,10). The mitre point is where the outer edges
meet:

    det = 20·20 − 0·0 = 400
    a = (33·20 − 10·0) / 400 = 1.65      b = (29·0 − 7·20) / 400 = −0.35
    x = 1.65·20 − (−0.35)·0 = 33          y = 0 − (−0.35)·20 = 7

It is (33,7), √18 ≈ 4.24 pixels from the corner point. Windows compares
twice that distance with `miter limit × pen width`. The default limit, 10,
allows up to 60, so the corner is the five-sided polygon through (27,10),
(29,7), (33,7), (33,10), (29,13). Row 7 is then covered from x 29 to 32.
`SetMiterLimit(1.0)` allows only 6, which 8.5 exceeds, so the join falls
back to a bevel: the four face corners. Row 7 then gets only x 29.

| Join | Row 7, x 29…32 |
| --- | --- |
| `PS_JOIN_MITER` | `####` |
| `PS_JOIN_BEVEL` | `#...` |
| `PS_JOIN_MITER`, limit 1 | `#...` |

The band edges have their own asymmetry. A horizontal band covers
`min(x1,x2)` to `max(x1,x2)` with the right edge excluded, whichever way the
line goes. A line drawn right to left therefore leaves out its *start*
pixel, not its end. OTW keeps that rule because Windows' hashes depend on
it.

## Dashes: where the pattern starts, and what fills the gaps

Old pens and extended pens differ most in how they dash.

| | `CreatePen(PS_DASH, 1)` | `ExtCreatePen(PS_COSMETIC \| PS_DASH)` | `PS_GEOMETRIC \| PS_DASH`, width w |
| --- | --- | --- | --- |
| Pattern | 18 on, 6 off (pixels) | 18 on, 6 off | 3w on, 1w off, each dash shortened by w unless the caps are flat |
| Gaps, OPAQUE DC | background colour | left alone | left alone |
| Width > 1 | not dashed at all | (always 1) | each dash is a capped polyline |

Two rules apply to all of them. First, the pattern runs on from one segment
of a polyline to the next, and starts again with each call. A `Polyline`
going 10 pixels right and then down is still in its first dash for 8 more
pixels after the turn. A `LineTo` always starts with a dash. OTW used to
restart the pattern at every segment. Second, the gap colour belongs to old
pens only. In the DC's default OPAQUE mode, a `CreatePen(PS_DOT, …)` line
paints its gaps in the background colour. The same style from
`ExtCreatePen` never does (Wine: `pen_is_ext ? TRANSPARENT :
background_mode`).

Two patterns are less obvious:

- `PS_ALTERNATE` lights every other pixel, starting with the first. Wine's
  `test_ps_alternate` checks it on an 8×1 monochrome bitmap: `LineTo` from
  1 to 4 gives `01010000`. OTW's test runs the same calls and gets the same
  bits.
- A **cosmetic** `PS_USERSTYLE` counts in units of three pixels. The style
  `{1, 2}` draws 3 pixels on and 6 off. A geometric user style counts in pen
  widths. Wine scales the cosmetic array by 3, and OTW follows it.

## What GetObject and the metafile see

An extended pen is a different object type: `GetObjectType` returns
`OBJ_EXTPEN` (11), and `GetObject` fills an `EXTLOGPEN`, which holds the
whole style, the width, the brush style, colour and hatch, and the style
entries. Wine's pen.c sets several edge cases:

- `PS_NULL`, or a geometric pen with a `BS_NULL` brush, returns the stock
  `NULL_PEN` rather than a new pen.
- A cosmetic pen must be one pixel wide and `BS_SOLID`. `PS_INSIDEFRAME` is
  geometric-only and `PS_ALTERNATE` cosmetic-only. A geometric user style
  may not be all zeros or contain a negative entry. More than 16 entries
  fails with `ERROR_INVALID_PARAMETER`, but a count of 0 or −1 fails
  *without* setting an error.
- A pattern pen reports colour 0 and its bitmap handle as the hatch. A
  solid cosmetic pen keeps whatever hatch the program passed (`HS_CROSS`
  in the test), and the metafile dump has that 4 in it too.
- `elpHatch` is pointer-sized, so in a 64-bit process the entries start at
  offset 28 rather than 24.

That last point caused a bug in another place. OTW's `GetObjectW` asks
`GetObjectA` for the size and converts the result if it is 60 bytes, the
size of a `LOGFONTA`. An extended pen with nine style entries is
24 + 9 × 4 = 60 bytes as well, so it would have been "converted" to a
`LOGFONTW`. The wrapper now checks that the object is a font.

`SetMiterLimit(HDC, FLOAT, PFLOAT)` has a float as its second parameter.
A 64-bit program passes it in XMM1, not in RDX, and the pointer arrives in
R8. On ARM64 the float is in S0 and the pointer in X1. OTW's GDI dispatcher
gets the integer registers, so the call reads the float from the vector
register itself. The metafile player sets the recorded limit on the DC
directly rather than going back through the API.

For metafiles there are two of Wine's Windows dumps, and OTW now matches
both byte for byte:

```mermaid
sequenceDiagram
    participant P as Program
    participant M as Metafile DC
    P->>M: SelectObject(DC_BRUSH), SelectObject(DC_PEN)
    Note over M: SELECTOBJECT 0x80000012, 0x80000013
    P->>M: SetDCBrushColor(0x555555)
    Note over M: CREATEBRUSHINDIRECT #1 solid 0x555555, SELECTOBJECT #1
    P->>M: SetDCPenColor(0x554433)
    Note over M: CREATEPEN #2 (PS_SOLID, 0) 0x554433, SELECTOBJECT #2
    P->>M: Rectangle(10,10,20,20)
    P->>M: SetDCBrushColor(0x563412)
    Note over M: DELETEOBJECT #1, CREATEBRUSHINDIRECT #1, SELECTOBJECT #1
    P->>M: CloseEnhMetaFile
    Note over M: DELETEOBJECT #1, DELETEOBJECT #2, EOF
```

A DC colour is recorded as a fresh solid object, and only while the stock
object is selected. Calling `SetDCBrushColor` with another brush selected
records nothing. In `EMF_EXTPEN_BITS`, the extended pens are written whole,
including one spare style entry that Windows adds after the real ones (a
pen with no entries is a 56-byte record, not 52). A pattern pen's bitmap is
written after the `EXTLOGPEN`. Wine has no dump for that case, so OTW
writes it the way its own player reads it, and a test checks that drawing
the pens through a metafile gives the same pixels as drawing them directly.

## What it teaches

The pen code had looked complete because thin solid lines were right, and
most programs draw only those. The details of the wide case come from the
region model. Once a pen is treated as a region painted with a brush,
round corners on a wide `Rectangle`, single XOR coverage, and pattern
alignment to the brush origin all follow from it rather than needing
separate fixes. Wine's hash tests confirmed that its geometry matches
Windows. They could not show where a pixel differed, so OTW's own tests
pin hand-worked pixels instead.

Still open: arcs and ellipses with wide pens are not yet drawn through the
same region path, `WidenPath` is not implemented, and diagonal bands are
filled with OTW's polygon scan rule. That rule has not been checked
against Windows' polygon regions pixel for pixel.
