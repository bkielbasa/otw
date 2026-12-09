---
title: "One pixel short of the rectangle: MaskBlt's four-operand ROP, PlgBlt's parallelogram, and regions that leave out their right edge"
date: 2026-12-09
issue: [200]
tags: [gdi, graphics, testing]
description: "OTW's GDI32 faked MaskBlt as a BitBlt, drew nothing for FrameRgn and made CreateRoundRectRgn a rectangle. Doing them as Windows does meant reading MaskBlt's ROP4 (two ROP3s, the mask choosing per pixel), mapping PlgBlt's parallelogram back to the source, and learning that an elliptic or round-rect region is one column and one row smaller than the rectangle it was asked for."
---

OTW runs Windows programs on its own kernel and draws their GDI32 calls in
software. Its GDI+ metafile player already played the records for
`MaskBlt`, `PlgBlt`, `TransparentBlt` and the region calls (#187), but GDI32
itself, drawing on a device context, still approximated them (#200):

- `MaskBlt` ignored its mask and did a `BitBlt` with the foreground
  operation;
- `FrameRgn` returned TRUE and drew nothing;
- `CreateRoundRectRgn` made a plain rectangle;
- `PlgBlt` and `TransparentBlt` (MSIMG32) were missing.

All five are old calls that toolbars, image lists, icon drawing and
skinned dialogs still use. Each one hides a detail that is easy to get
wrong.

## MaskBlt: a raster operation of four operands

`BitBlt` takes a ROP3: an 8-bit truth table over pattern, source and
destination (`SRCCOPY` is `0xCC`, the table's index sitting in bits 16-23 of
the documented `0x00CC0020`). `MaskBlt` takes a *ROP4*, built with
`MAKEROP4(fore, back)`:

```c
#define MAKEROP4(fore, back) (DWORD)((((back) << 8) & 0xFF000000) | (fore))
```

The foreground ROP3 keeps its place in bits 16-23; the background one's
index moves up to bits 24-31. The monochrome mask then picks one of them
for each pixel: **1 means the foreground operation, 0 the background
one**. The mask is lined up with the destination, so the mask's
(`xMask`, `yMask`) sits under the destination's top-left corner.

```mermaid
flowchart LR
    M["mask bit at<br/>(xMask + dx, yMask + dy)"] -->|1| F["fore ROP3<br/>rop4 bits 16-23"]
    M -->|0| B["back ROP3<br/>rop4 bits 24-31"]
    F --> R["rop3(P, S, D)"]
    B --> R
    R --> D["destination pixel"]
```

Two things follow that the old shortcut got wrong. First, the background
operation is not "leave the pixel alone": `MAKEROP4(SRCCOPY, BLACKNESS)`
paints black where the mask is 0, and `MAKEROP4(SRCCOPY, PATCOPY)` paints
the brush there. Only a background of `DSTCOPY` (`0xAA`) leaves the
destination as it was. Second, `BLACKNESS` is `0x00000042`, whose index byte
is `0x00`, so `MAKEROP4(SRCCOPY, BLACKNESS)` is just `0x00CC0020`: the same
number as `SRCCOPY` on its own. A `MaskBlt` given that value and a mask has
to read bits 24-31 as a real background operation (black) and not as
"no background given". With no mask (`hbmMask` NULL) the documentation
says it is a `BitBlt` with the foreground operation, and a mask that is not
monochrome is an error.

The old code dropped the mask, so every masked icon came out as a
rectangle.

| mask | `MAKEROP4(SRCCOPY, DSTCOPY)` | `MAKEROP4(SRCCOPY, BLACKNESS)` | old OTW |
|------|------------------------------|--------------------------------|---------|
| 1    | source                       | source                         | source  |
| 0    | destination kept             | black                          | source  |

In OTW the raster loop that does `BitBlt` and `StretchBlt` got a selector:
for each destination pixel it reads the mask bit (the mask repeated past
its edge, as `PlgBlt`'s documentation says its own mask is) and uses
either the blit's ROP3 or the background one. The fast row copy for plain
`SRCCOPY` is skipped when there is a mask.

## PlgBlt: going backwards from the destination

`PlgBlt` takes three points: where the source rectangle's top-left,
top-right and bottom-left corners land. The fourth is `B + C - A`, so the
source becomes any parallelogram: rotated, sheared, mirrored. The
straightforward way to draw it is backwards. For each destination pixel,
take its centre, write it in the parallelogram's own axes
`U = B - A` and `V = C - A`, and solve the 2x2 system:

```
p - A = u·U + v·V
u = ((p-A).x·V.y - (p-A).y·V.x) / det
v = (U.x·(p-A).y - U.y·(p-A).x) / det,   det = U.x·V.y - U.y·V.x
```

The pixel belongs to the parallelogram when `0 <= u < 1` and `0 <= v < 1`;
its source pixel is column `floor(u·width)`, row `floor(v·height)`. A flat
parallelogram (`det` = 0) draws nothing.

```mermaid
flowchart LR
    P["destination pixel centre p"] --> S["solve p - A = u·U + v·V"]
    S --> T{"0 ≤ u, v < 1?"}
    T -->|no| X["leave it"]
    T -->|yes| C["source (floor(u·w), floor(v·h))"]
    C --> K{"mask bit there?"}
    K -->|0| X
    K -->|1 or no mask| W["copy the source pixel"]
```

Sampling at pixel centres has a property worth pinning down in a test:
for an upright rectangle with whole-pixel corners, `PlgBlt` draws exactly
what `StretchBlt` with nearest-neighbour sampling draws, pixel for pixel.
A quarter turn checks the rest: with A=(2,0), B=(2,2), C=(0,0), a 2x2
source of red, green / blue, magenta comes out as blue, red / magenta,
green. The source's top row is now the right column.

`PlgBlt`'s mask works differently from `MaskBlt`'s. It is lined up with the
*source* (the mask's (`xMask`, `yMask`) under the source's top-left), and it
only says copy (1) or leave (0); there is no second operation.

## TransparentBlt: a colour key, and the alpha byte

`TransparentBlt` lives in MSIMG32 and is GDI32's `GdiTransparentBlt`. It is a
stretched copy that leaves out source pixels of one colour. Two details:
it does not mirror (a negative width or height fails instead of flipping
the picture), and for a 32-bit DIB source the comparison ignores the alpha
byte. Wine's test suite checks the second against Windows: a source pixel
`0xFFFFFFFF` with the key `RGB(255, 255, 255)` is transparent. OTW's surfaces
keep a DIB's top byte, so the comparison masks it off.

## The surprise: regions one pixel short

`CreateRectRgn(0, 0, 10, 10)` covers columns 0 to 9: the right and bottom
edges are exclusive, as everywhere in GDI. So it seemed natural that
`CreateEllipticRgn(0, 0, 10, 10)` would be the ellipse in that same 10 by 10
box, which is what OTW made (the spans `Ellipse` fills).

It is not. Windows' elliptic and round-rect regions are one column and one
row smaller: `GetRgnBox` on `CreateEllipticRgn(0, 0, 10, 10)` gives
(0, 0, 9, 9). Wine reproduces this, with the comment "the region is for the
rectangle interior, but only at right and bottom for some reason", and it
traces the corners with Alois Zingl's integer ellipse algorithm, one band
for each of the ellipse's rows, to match Windows' rectangles one for one.
Even a round rectangle whose corners are under 2 pixels, which falls back
to a plain rectangle, keeps the smaller size:
`CreateRoundRectRgn(0, 0, 10, 10, 1, 1)` is (0, 0, 9, 9), not
`CreateRectRgn(0, 0, 10, 10)`.

```
CreateRectRgn(0,0,10,10)    CreateEllipticRgn(0,0,10,10)
##########                  ...###....
##########                  .#######..
##########                  .#######..
##########                  #########.
##########                  #########.
##########                  #########.
##########                  .#######..
##########                  .#######..
##########                  ...###....
##########                  ..........
```

A round rectangle is the same trace with the ellipse's top half and bottom
half pulled apart. The rows in between become one band, the straight
sides. `CreateRoundRectRgn(0, 0, 20, 12, 8, 6)` is six rectangles: two
rows of corner above, a band from row 3 to row 8, and two rows of corner
below.

```mermaid
flowchart TB
    R["right--, bottom--<br/>ew = min(width, abs(ew)), eh = min(height, abs(eh))"] --> Q{"ew < 2 or eh < 2?"}
    Q -->|yes| Rect["rectangle (left, top, right, bottom)"]
    Q -->|no| Z["Zingl trace: inset of each of the eh rows"]
    Z --> H["top half = bottom half mirrored"]
    H --> Band["middle row stretched over the straight sides"]
```

OTW's `CreateEllipticRgn`, `CreateEllipticRgnIndirect` and
`CreateRoundRectRgn` now all build that region (an ellipse is the round
rectangle whose corners are the whole box), and a unit test pins the 10 by
10 ellipse row by row.

## FrameRgn: the region less its inside

`FrameRgn(dc, region, brush, w, h)` paints a band `w` wide on the left and
right edges and `h` high on the top and bottom, following the region's
shape, including inner corners. The region's *inside* is what is left
after moving the region `w` left, `w` right, `h` up and `h` down and
intersecting the four copies. The frame is the region minus that. For a
rectangle that gives the expected border. For an L shape the band follows
the inner corner as well, and a frame thicker than the region fills all of
it.

## Testing it

The behaviour is pinned twice:

- **A guest program**, `GDIBLT.EXE` and `GDIBLT32.EXE` (from
  `scripts/guests/gdiblt.c`), calls each function the way a program does
  (imports from GDI32 and MSIMG32, 64- and 32-bit), on memory DCs and on
  a window's DC, and checks every pixel with `GetPixel`. It exits with 0
  when all checks pass (`tests/gdiblt_vm.rs`, a slow test).
- **Unit tests of OTW's code alone** cover the masked raster loop, the
  colour key without alpha, `PlgBlt` against `StretchBlt` on an upright
  rectangle, the ellipse and round-rect rectangles, and the frame of an L,
  plus dispatch-level tests of each call's arguments and failure cases.

What this teaches: in GDI, "the same rectangle" is not always the same
pixels. Rectangles, ellipses drawn with `Ellipse`, and elliptic regions
each have their own rule for the right and bottom edges, and a program
that clips to `CreateEllipticRgn` and then fills with `Ellipse` gets a
1-pixel difference that Windows has too. An emulation has to keep that
difference, not tidy it away.
