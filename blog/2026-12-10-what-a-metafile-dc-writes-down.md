---
title: "What a metafile DC writes down: inclusive boxes, a failed call recorded anyway, and a frame that rounds"
date: 2026-12-10
issue: [201]
tags: [gdi, graphics, testing]
description: "OTW now records GDI drawing into enhanced metafiles and plays them back. Checked byte for byte against dumps Wine's tests took on Windows, the records show what Windows actually writes: rectangles one pixel smaller than the call, a PolyPolyline that failed but was still recorded, a 32-bit DIB that turns into BI_BITFIELDS, and a frame that is rounded where Wine truncates."
---

An enhanced metafile (EMF) is a recording of GDI calls. A program calls
`CreateEnhMetaFile` and gets a device context. It draws on that DC as it
would on a window, and `CloseEnhMetaFile` hands back a picture that can be
played onto any other DC, at any size, or put on the clipboard as
`CF_ENHMETAFILE`. Word, charting libraries and printing code all use them.

OTW already had a player for EMF records, inside its GDI+ (`Metafile`,
`Graphics::DrawImage`), but no GDI recorder: `CreateEnhMetaFileW` returned
NULL and `PlayEnhMetaFile` did nothing (#201). This post is about what it
took to record EMFs the way Windows does. The answer comes from reading
the bytes Windows produces, not from the documentation.

## The yardstick: Wine's dumps

[MS-EMF] says what each record holds, but not what Windows puts in it. For
example, it doesn't say which bounds a `RECTANGLE` gets, or whether a
32-bit DIB is written as `BI_RGB`. Wine's `dlls/gdi32/tests/metafile.c`
answers that. Its tests draw on a metafile DC and compare the result
byte for byte with dumps taken on Windows (`EMF_BITBLT_32BIT_888_4X4`,
`EMF_POLYPOLYLINE_BITS`, `EMF_PATH_BITS` and dozens more). Wine's
`compare_emf_bits` checks these fields:

- the header's type, size, bounds, byte count and record count;
- every record exactly, except text scales and the bounds of a Bézier.

OTW's unit tests copy eighteen of those dumps, make the same calls through
OTW's GDI32, and run the same comparison. All eighteen match. These are
the things they forced.

```mermaid
sequenceDiagram
    participant P as Program
    participant M as Metafile DC (OTW)
    participant F as EMF records
    participant T as Target DC
    P->>M: SelectObject(red brush)
    M->>F: CREATEBRUSHINDIRECT #1, SELECTOBJECT #1
    P->>M: Rectangle(2,2,12,12)
    M->>F: RECTANGLE (2,2,11,11), bounds grow to (2,2,11,11)
    P->>M: CloseEnhMetaFile
    M->>F: EOF, header (bounds, frame rounded from bounds)
    P->>T: PlayEnhMetaFile(hemf, rect)
    F->>T: CreateBrushIndirect, SelectObject, Rectangle(2,2,12,12)<br/>under world = frame→rect
```

## Boxes are inclusive, so the call is one pixel bigger than its record

`Rectangle(hdc, 10, 10, 20, 20)` is recorded as `RECTANGLE (10,10,19,19)`.
In the default graphics mode (`GM_COMPATIBLE`), GDI leaves out a
rectangle's right and bottom edges. The metafile stores the box it
actually covers, which is inclusive. The same goes for `Ellipse`,
`RoundRect`, `Arc`, `Chord` and `Pie`.

The player has to undo this. Windows plays a metafile in `GM_ADVANCED`,
where a rectangle includes its edges, so the inclusive box draws the same
pixels. OTW's own rectangle code always leaves out the right and bottom
edges, so OTW's player adds the pixel back: it calls
`Rectangle(l, t, r + 1, b + 1)`. A unit test draws a scene (rectangles,
an ellipse, a line, a polygon, a pixel, a PatBlt, a stretched DIB, a
filled region and a USER32 `FillRect`) twice: directly on one DC, and
through a metafile onto another. It then checks that all 1,600 pixels
match.

## A call that fails is still recorded

Wine's `test_emf_PolyPolyline` makes five calls, and four of them fail:
no points at all, then counts of `{0,1}`, `{1,1}` and `{2,1}` (a polyline
needs at least two points). They return FALSE with
`ERROR_INVALID_PARAMETER`. The Windows dump still has five
`POLYPOLYLINE` records:

| Call | Return | Record | rclBounds |
| --- | --- | --- | --- |
| `PolyPolyline(NULL, NULL, 0)` | FALSE | POLYPOLYLINE16, 0 polys | (0,0,-1,-1) |
| counts {0,1} | FALSE | POLYPOLYLINE16 | (0,0,-1,-1) |
| counts {1,1} | FALSE | POLYPOLYLINE16 | (0,0,-1,-1) |
| counts {2,1}, one x = 0x9000 | FALSE | POLYPOLYLINE (32-bit) | (0,0,-1,-1) |
| counts {2,2} | TRUE | POLYPOLYLINE (32-bit) | (10,20,36864,500) |

So the recording happens before the call is checked. The only thing that
depends on validity is the bounds: a failed call gets the empty rectangle
(0,0,-1,-1), and the header's bounds don't grow. The table also shows the
16-bit choice: a `*16` record is used when every point fits in a SHORT.
The fourth call has one x of 0x9000, which doesn't fit, so it gets a
32-bit record.

## Paths: the figures don't count, the fill does

Drawing inside `BeginPath`/`EndPath` is recorded with empty bounds and
doesn't grow the picture. What grows it is the `FILLPATH`,
`STROKEPATH` or `STROKEANDFILLPATH` record, whose bounds are the box of
the path's region. In `EMF_PATH_BITS`, the second `StrokeAndFillPath`
(the path is already used up) is recorded anyway, with empty bounds. A
second `EndPath` with no open path is recorded too.

```mermaid
stateDiagram-v2
    [*] --> Drawing
    Drawing --> InPath: BeginPath (recorded)
    InPath --> InPath: LineTo, Arc, PolyDraw ...<br/>recorded, bounds empty,<br/>extent kept aside
    InPath --> Ended: EndPath (recorded)
    Ended --> Drawing: StrokeAndFillPath<br/>record bounds = path box,<br/>header bounds grow
    InPath --> Drawing: AbortPath (extent dropped)
```

## A 32-bit bitmap becomes BI_BITFIELDS

`BitBlt` from a DIB section to a metafile DC stores the source bits in an
`EMR_BITBLT`. A 24-bit section is written as it is (`BI_RGB`, a 40-byte
header). A 32-bit `BI_RGB` section is not. Windows writes it as
`BI_BITFIELDS` with the masks `00FF0000`, `0000FF00` and `000000FF`
appended, so the BITMAPINFO is 52 bytes. A 16-bit 5-5-5 section gets
`BI_BITFIELDS` with `7C00`, `03E0` and `001F`. An 8-bit section with one
colour in use gets all 256 palette entries, with `biClrUsed` 0.

The record also keeps the source DC's world transform (the test sets x/2,
and the dump has `0.5`), and its background colour.

`StretchDIBits` and `SetDIBitsToDevice` are the opposite case. They keep
the program's own BITMAPINFO, except that `biSize` is forced to 40, a core
header is widened to a full one, and the colour table is cut to
`biClrUsed` entries (or `1 << bpp` when that is 0).

## The frame is rounded

When the program gives no frame, `CloseEnhMetaFile` works one out from
the bounds. The bounds are in the reference device's pixels; the frame is
in 0.01 mm. Wine's comparison skips the frame, but the dumps still carry
it. In `EMF_POLYPOLYLINE_BITS` the reference screen is 1441 pixels and
508 mm wide, and the bounds start at x = 10:

    10 × 508 × 100 / 1441 = 352.53  →  the dump says 353 (0x161)
    20 × 296 × 100 /  839 = 705.6   →  the dump says 706 (0x2C2)

Windows rounds. Wine's `emfdc.c` uses integer division, which truncates
to 352. OTW rounds.

The rounding matters when the picture is played back at its own size. The
player maps the frame onto the target rectangle with a scale of
`W(rect) × 100 / W(frame) × mm / pixels`. Because the frame was rounded,
that scale comes out very slightly off 1, such as 0.99997. OTW treats a
scale as exactly 1 when it is within half a frame unit of it. That
difference can only come from the rounding, so a metafile played into its
own rectangle draws the pixels that were recorded.

## What it teaches

The format specification describes the containers, but only the bytes
tell you what goes in them. Wine's dumps are a free, already-captured
record of Windows' behaviour. Reusing them as unit tests turned "looks
plausible" into "matches Windows" for every record kind they cover. They
are also why the GDI recorder and the GDI+ player now share one EMF reader
and writer (`emf.rs`): a record is parsed and laid out in one place, and
that place is checked against Windows.
