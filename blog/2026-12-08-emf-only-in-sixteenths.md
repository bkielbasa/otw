---
title: "Recording GDI+ as plain GDI: whole-number records in sixteenths of a pixel, and gradients as pictures"
date: 2026-12-08
issue: [178]
tags: [gdi, graphics, dotnet, testing, debugging]
description: "An EMF-only metafile has to say everything GDI+ drew in GDI's terms: integer coordinates, opaque brushes, no anti-aliasing. OTW records paths at a sixteenth of a pixel under a world transform, turns what GDI brushes cannot paint into alpha-blended bitmaps, and now plays EMF+ text and GDI text and bitmap records."
---

`GdipRecordMetafile` takes an `EmfType`. Most programs ask for
`EmfTypeEmfPlusDual` or `EmfTypeEmfPlusOnly`, and get a file whose real
content is EMF+ records hidden in GDI comments (see the [earlier post on
EMF+](2026-12-08-emf-plus-in-gdi-comments.md)). The third choice,
`EmfTypeEmfOnly`, asks for a metafile that any GDI program can play: no
EMF+ at all, only `EMR_*` records. Until issue #178, OTW recorded that
type as EMF+ anyway, so a program that asked for a plain EMF (for an old
printer driver, say, or to paste into an old application) got a file the
old application could not read. The same issue listed the other gaps in
OTW's metafiles: EMF+ text records and GDI text and bitmap records were
skipped on playback, and `GdipFillRegion`, `DrawString`'s clip, clips that
aren't rectangles and custom line caps were not recorded.

The interesting part is the first item. What does it take to say what
GDI+ drew in a language that has no floating-point coordinates, no
alpha, no gradients and no anti-aliasing?

## What GDI records can say

| GDI+ draws | GDI can say |
| --- | --- |
| paths in float world coordinates | polygons of `POINTL` (32-bit integers) |
| any brush: solid, hatch, texture, linear and path gradients, with alpha | `CreateBrushIndirect`: a solid colour or a hatch, opaque |
| pens with compound bands, custom caps, alignment, transforms | geometric pens with a cap and a join |
| images with alpha, on any parallelogram | `StretchDIBits` (opaque), `AlphaBlend` (premultiplied alpha), on a rectangle under the world transform |
| clips of any shape | clip regions: lists of rectangles in device pixels |

OTW's renderer already turns every GDI+ drawing call into polygons before
it rasterizes them: a fill flattens its path, a pen is widened into the
polygons it covers (compound bands and custom caps included). So the
recorder does not need GDI pens at all. Every drawing call becomes "fill
these polygons with this brush", and only two cases are left:

```mermaid
flowchart TD
    A[GDI+ drawing call] --> B[polygons in device pixels<br/>fill: the path flattened<br/>pen: the path widened]
    B --> C{brush}
    C -- opaque solid colour --> D[CREATEBRUSHINDIRECT, SELECTOBJECT<br/>POLYPOLYGON in sixteenths of a pixel<br/>DELETEOBJECT]
    C -- transparent --> X[nothing]
    C -- gradient, texture, hatch,<br/>translucent colour --> E[rasterize the polygons through the brush<br/>into a bitmap over their bounds]
    E --> F{every pixel opaque?}
    F -- yes --> G[STRETCHDIBITS, SRCCOPY]
    F -- no --> H[ALPHABLEND, premultiplied,<br/>per-pixel alpha]
    I[DrawImage] --> J[SETWORLDTRANSFORM: source rectangle<br/>onto the parallelogram] --> F
```

Pens become filled polygons, so a dashed compound pen with an arrow cap
comes out as exactly the shape GDI+ would have painted, minus the
anti-aliasing that GDI does not have anyway.

## Integers, but in sixteenths

GDI's polygon records hold whole numbers. A rectangle filled at
(2.5, 2.5) with GDI+'s default half-pixel offset would round to whole
pixels and move by half a pixel. Thin shapes would round to nothing.

GDI has had a way around that since Windows NT: the world transform.
`EMR_SETWORLDTRANSFORM` takes floats. The recorder starts every EMF-only
file with a transform that scales by 1/16, and writes every coordinate
times 16:

```
EMR_SETWORLDTRANSFORM  eM11 = 0.0625  eM22 = 0.0625
EMR_SELECTOBJECT       NULL_PEN (stock object 8)
EMR_SETSTRETCHBLTMODE  HALFTONE (pictures smoothed, see below)
EMR_SETPOLYFILLMODE    ALTERNATE or WINDING, as the path says
EMR_CREATEBRUSHINDIRECT  handle 1, BS_SOLID, COLORREF
EMR_SELECTOBJECT       1
EMR_POLYPOLYGON        (40, 40) (200, 40) (200, 200) (40, 200)   = 2.5 .. 12.5 px
EMR_SELECTOBJECT       WHITE_BRUSH
EMR_DELETEOBJECT       1
```

A unit is then a sixteenth of a device pixel, four bits of fraction,
the same as the 28.4 fixed-point device coordinates NT's GDI works in
internally. The unit test fills (2.5, 2.5, 10, 10) and checks
that the pixels at (3, 3) and (11, 11) are red and (1, 1) and (13, 13)
are not.

Images use the same trick. A `DrawImage` onto a rotated parallelogram is
recorded as a world transform that takes the source rectangle (in
sixteenths) onto the parallelogram's three corners, then an `AlphaBlend`
of the whole source with the destination `(0, 0, 16·w, 16·h)`, then the
1/16 transform back. The test draws a 2×1 picture, a green pixel and a
transparent one, turned a quarter, and finds the green above the white
background and the transparent pixel letting the white show through.

Clips go the other way. A GDI clip region is in device pixels and ignores
the world transform, so the recorder rasterizes GDI+'s clip (a rectangle,
a path, or a tree of combined regions) into the rectangles of its pixels
(`Region::scans`, the code behind `GdipGetRegionScans`) and writes
`EMR_EXTSELECTCLIPRGN` with `RGN_COPY`. `DrawString`'s clip to its
layout rectangle is a `SaveDC`, an `EXTSELECTCLIPRGN` with `RGN_AND`, the
glyph polygons, and a `RestoreDC(-1)`.

## Playing what GDI programs write

The other half of the issue was the player. A plain EMF made by a GDI
program is mostly text and bitmaps: `EMR_EXTCREATEFONTINDIRECTW`,
`EMR_EXTTEXTOUTW`, `EMR_STRETCHDIBITS`, `EMR_BITBLT`. OTW's player knew
shapes only. Two details needed care.

**Text stays upright when the y axis points up.** In `MM_LOMETRIC` and
the other metric mapping modes, logical y grows upwards. Mapping glyph
outlines through the same matrix as the shapes would draw the text upside
down, which GDI never does: the font height is scaled by the mapping,
but glyphs keep pointing up on the screen. The player lays the string out
in its own "text space" (logical units along the mapping's x axis, y at
right angles to it, pointing down) and builds that matrix from the
mapping's x vector:

```
x axis  = M·(1, 0)                         (as the mapping says)
y axis  = (-x.y, x.x) / |x| · |M·(0, 1)|   (at right angles, downwards on screen)
origin  = M·(reference point)
```

then turns it by the font's escapement. The text alignment (`TA_TOP`,
`TA_BASELINE`, `TA_BOTTOM`, `TA_CENTER`, `TA_RIGHT`, `TA_UPDATECP`)
shifts the glyphs inside that space, and the `Dx` array, when there is
one, replaces the font's advances.

**DIB rows are counted from the bottom.** `StretchDIBits` and
`SetDIBitsToDevice` take their source rectangle in the DIB's coordinates,
and for a bottom-up DIB (positive height) row 0 is the bottom one. The
player decodes the DIB top row first, so it flips the source rectangle:
`y = height − ySrc − cySrc`. `BitBlt`, `StretchBlt` and `AlphaBlend`
record a bitmap copied out of a device context, whose coordinates are
already top-down.

**GDI does not smooth pictures unless asked.** The first version
stretched GDI bitmap records the way GDI+ draws images, with bilinear
filtering. Every unit test passed. GDIP.EXE, run headless, did not: it
exited with 22301, which in its encoding means "check 223 failed first,
one check failed". The checks are inlined `if (!ok) failed++` blocks,
264 of them in the 32-bit build. `objdump` shows each as
`incl 0x40e00c`, so OTW's `OTW_TRACE_PC` was set on all 264 addresses
at once, with `OTW_TRACE_API=1`. The one hit came right after
`GdipBitmapGetPixel(canvas, 24, 8)`: the red half of a 2×2 DIB
stretched to 16×32 was not pure red. Bilinear filtering mixes the blue
row in, from the middle of the red half downwards. GDI does that only
in `HALFTONE` stretch mode. In the default `BLACKONWHITE`, and in
`COLORONCOLOR`, `StretchDIBits` picks whole source pixels. The player
now follows `EMR_SETSTRETCHBLTMODE`. The recorder writes `HALFTONE` at
the start of every EMF-only file, because GDI+ smoothed the pictures it
recorded.

```mermaid
flowchart LR
    R[EMR_STRETCHDIBITS<br/>EMR_STRETCHBLT<br/>EMR_ALPHABLEND] --> M{DC stretch mode<br/>EMR_SETSTRETCHBLTMODE}
    M -- BLACKONWHITE default,<br/>WHITEONBLACK, COLORONCOLOR --> N[whole source pixels<br/>nearest neighbour]
    M -- HALFTONE --> H[source pixels averaged<br/>high-quality bilinear]
```

EMF+ text needed the object types the player had skipped: `Font` (em
size, unit, style, family name), `StringFormat` (alignment, flags,
margins, tabs, ranges), and the `DrawString` and `DrawDriverString`
records. `DrawString` goes through the same layout code as
`GdipDrawString`, so a metafile recorded on Windows with real EMF+ text
wraps and aligns as OTW would draw it directly. `DrawDriverString`
places glyphs at given positions (or the first position and the font's
advances, with `DriverStringOptionsRealizedAdvance`), looking characters
up in the font's `cmap` when `DriverStringOptionsCmapLookup` is set.

## The rest of the list

- `GdipFillRegion` records a region object (the tree of
  rectangle, path, empty and infinite nodes under intersect, union, xor,
  exclude and complement) and an `EmfPlusFillRegion` record.
- A clip that is not a rectangle (`GdipSetClipPath`, combined regions) is
  recorded as a region object and `EmfPlusSetClipRegion`; before, it was
  silently dropped and the recorded drawing came back unclipped.
- Custom line caps go into the pen object as `EmfPlusCustomLineCap` data:
  an adjustable arrow by its width, height, middle inset and fill state,
  any other cap by its fill or stroke path, base cap, base inset, stroke
  caps, join and width scale. They used to be written as flat ends.

## How it was checked

All of it is pinned by unit tests of OTW's own code, and by GDIP.EXE,
the GDI+ test program OTW runs headless and on the bare-metal kernel. It
plays two new test pictures (an EMF+ file with a font object and
`DrawString`, a GDI file with `ExtTextOutW` and `StretchDIBits`), then
records the same scene twice, as `EmfTypeEmfPlusDual` and as
`EmfTypeEmfOnly`: a region of two rectangles, a fill through an elliptic
clip, and "WWW" in a rectangle too narrow for it. Both files are read
back from disk and drawn, and the checks are the same for both: red in
both rectangles and white between them, blue inside the ellipse and
white just outside it, ink inside the layout rectangle and none to its
right. The EMF-only file's header says `MetafileTypeEmf`, and it holds no
GDI comments.

I could not compare these files with what Windows' own GDI+ writes for
`EmfTypeEmfOnly`. Windows does not use the 1/16 transform (as far as I
know it records whatever its down-level renderer produces, with bitmaps
for gradients too), so the records differ, but any GDI player draws both
the same way.

## What it teaches

A format with no floats can still carry fractions if it has one float
somewhere that applies to everything else. GDI's world transform is that
float. And a recorder that already reduces every call to "these polygons,
this brush" needs only two kinds of output record to target a much
weaker format: a polygon for whatever that format can paint, and a
picture of the result for everything else.
