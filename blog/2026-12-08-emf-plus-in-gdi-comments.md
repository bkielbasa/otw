---
title: "A metafile inside a metafile: EMF+ records hiding in GDI comments, played and recorded by one renderer"
date: 2026-12-08
issue: [169]
tags: [gdi, graphics, dotnet, testing]
description: "GDI+ metafiles are ordinary EMF files whose real content sits in GDI comment records that GDI skips. OTW now plays them (GDI records or EMF+ records, never both) and records them, by turning each drawing call into one transform, two objects and one draw record."
---

`System.Drawing.Imaging.Metafile` is the WinForms way to keep a drawing as
a picture that stays sharp at any size: print previews, charts copied to
the clipboard, report engines. Until now OTW's GDI+ could only load
raster images. `GdipCreateMetafileFromFile` didn't exist,
`GdipRecordMetafile` didn't exist, and `GdipGetImageType` always said
"bitmap". Issue #169 asked for metafiles, along with GIF frames, TIFF
pages, a JPEG encoder and EXIF properties. Of those, metafiles were the
interesting part, because an EMF+ file is a file format hidden inside
another one.

## One file, two programs

An EMF file is a list of records, each a type and a size, played in order
by GDI: `EMR_HEADER`, `EMR_CREATEPEN`, `EMR_SELECTOBJECT`,
`EMR_RECTANGLE` and so on, ending with `EMR_EOF`. GDI+ couldn't fit its
own model into those records: anti-aliasing, gradients, alpha, float
coordinates and world transforms on everything. It still wanted its files
to open in any program that reads EMF. So it hides its own record stream
in the one record GDI promises to skip: `EMR_GDICOMMENT` (type 70), with
the signature `"EMF+"` (0x2B464D45) at the start of its data.

```
EMR_HEADER            frame in 0.01 mm, reference device size in px and mm
EMR_GDICOMMENT "EMF+"   EmfPlusHeader   flags: dual?  LogicalDpi 96
EMR_GDICOMMENT "EMF+"   EmfPlusObject (path, id 0)
                        EmfPlusObject (pen, id 1)
                        EmfPlusDrawPath (path 0, pen 1)
                        ...
                        EmfPlusEndOfFile
[EMR_CREATEPEN, EMR_POLYLINE16, ...]   only in a "dual" file: the GDI fallback
EMR_EOF
```

A program that only knows GDI sees comments, plus the fallback records if
the file is *dual* (`EmfTypeEmfPlusDual`). GDI+ itself sees the EMF+
header in the first comment, plays the EMF+ records and skips the GDI
ones. If it played both, a dual file would come out drawn twice, the
second time without anti-aliasing. So the player's first decision is
which program in the file to run:

```mermaid
flowchart TD
    A[EMF file] --> B{second record is a GDI comment<br/>starting with EMF+ and an EmfPlusHeader?}
    B -- no --> G[play GDI records:<br/>mapping mode, pens, brushes,<br/>Rectangle, Polygon16, paths]
    B -- yes --> P[play only the EMF+ records<br/>found in GDI comments]
    P --> S[dual file: its GDI records<br/>are a fallback and are skipped]
```

## Playing: everything is a path through one renderer

OTW's GDI+ already had one renderer, a scanline filler for paths with
brushes, clips and transforms (see the [earlier
post](2026-12-07-gdiplus-one-engine-three-abis.md)). The player is mostly
a translator into that renderer's terms:

- **Coordinates.** A metafile's records are in the reference device's
  pixels. `GdipDrawImageRect(g, mf, x, y, w, h)` maps the metafile's frame
  (from `rclFrame`, in 0.01 mm, times the DPI) onto the destination
  parallelogram. The renderer for each record gets the transform
  *record world × page × frame-to-destination × the caller's world ×
  device*. A 4-pixel pen in a metafile drawn twice as big is 8 pixels,
  and edges stay sharp, because nothing is rasterised before the final
  transform is known.
- **EMF+ objects** (brush, pen, path, image) are stored in a 64-slot
  table, and draw records refer to them by id. An object larger than
  32 KB arrives in several `EmfPlusObject` records with a continuation
  flag and a total size, so the player buffers them until the last piece.
  Solid colours don't need an object at all: the `S` flag (0x8000) on
  `FillRects` or `FillPath` means the brush id *is* an ARGB value.
- **GDI records** go through a small DC state machine: window and viewport
  origin and extent, the mapping mode (`MM_ANISOTROPIC` scales,
  `MM_HIMETRIC` and the other metric modes also flip y), the world
  transform, `SaveDC`/`RestoreDC`, the selected pen and brush (stock
  objects are `0x80000000 | index`), and `BeginPath`…`StrokeAndFillPath`.
  Each shape becomes a path filled with the brush and outlined with the
  pen.
- **The destination is a clip.** Before any record plays, the frame is
  mapped to the destination and intersected with the caller's clip, so an
  `EmfPlusClear` or a stray record can't paint outside the image.

## Recording: a Graphics that writes records instead of pixels

`GdipRecordMetafileFileName(file, hdc, EmfTypeEmfPlusDual, &frame,
MetafileFrameUnitPixel, NULL, &mf)` returns an image. The program then
asks for a Graphics on it and draws with the usual calls. In OTW, that
Graphics targets an image like any other. The difference is at the four
places where drawing reaches the renderer (fill a path, stroke a path,
clear, draw an image): each first checks whether its target is a metafile
being recorded. If so, the call becomes records:

```mermaid
sequenceDiagram
    participant P as Program
    participant G as OTW GDI+ (Graphics on a recording)
    participant R as Recording
    P->>G: GdipTranslateWorldTransform(8, 0)
    Note over G: only the state changes
    P->>G: GdipFillRectangleI(brush, 0, 0, 8, 8)
    G->>R: SetWorldTransform(world × page), if it changed
    G->>R: Object path #0 (the rectangle)
    G->>R: FillPath(path 0, S flag, 0xFF00FF00)
    P->>G: GdipDrawLineI(pen, 8, 12, 16, 12)
    G->>R: Object path #0, Object pen #1
    G->>R: DrawPath(path 0, pen 1)
    P->>G: GdipDeleteGraphics
    G->>R: finish: EMR_HEADER, header comment,<br/>records comment + EndOfFile, EMR_EOF
    R-->>P: file written, image now plays its records
```

Text comes out of the same calls: `GdipDrawString` already turned the
glyphs into a path before filling it, so a recorded string is a
`FillPath` of its outlines. It is exact, needs no font in the file, and
plays the same anywhere. Images go in as an `EmfPlusImage` object holding
a PNG (the "compressed" bitmap kind) and a `DrawImagePoints` record.

The frame unit decides how big the picture is: `MetafileFrameUnitPixel`,
`Point`, `Inch`, `Document` (1/300 in), `Millimeter` or `GdiCompatible`
(0.01 mm, the EMF header's own unit). With a NULL frame, the frame is the
bounds of what was drawn.

## How it was checked

All the test pictures come from our own script (`gdip_images.py`), not
from Windows:

| file | what it has | what GDIP.EXE checks |
|---|---|---|
| `quad.emf` | GDI records only: `MM_ANISOTROPIC` window 160 to viewport 16, null pen, three `Rectangle`s, a `Polygon16` | type `MetafileTypeEmf`, 16x16 from the header, the four quadrants drawn at 32x32 |
| `quadplus.emf` | EMF+ only: `Clear`, `FillRects` with the S flag, `SetWorldTransform`, a brush object by id | type `EmfPlusOnly`, the same quadrants |
| recorded | `GdipRecordMetafileFileName`, dual, three fills under a world transform and a 4 px line | played from memory and again from the file it wrote, scaled 2x |

GDIP.EXE (x64) and GDIP32.EXE (x86) run these checks, and the same
program checks GIF frames, two-page TIFFs written with
`SaveAddImage`/`Flush`, JPEG quality and EXIF orientation. They pass
under the test runner and on OTW booted in QEMU. The Rust unit tests run
the same calls through the 32-bit and the x64 ABI. On x64 a
`PropertyItem` is 24 bytes, not 16, and an `EncoderParameter` is 32, not
28, because the value pointer is 8-aligned.

## What it teaches

- **Look for the private format inside the public one.** EMF+ is
  readable only once you know GDI comments carry it. A GDI-only reader
  that plays the dual fallback gets a coarser picture with no error.
- **"Dual" means choose one, not play both.** The GDI records in a dual
  file repeat the drawing for old readers.
- **A renderer that already works in paths makes vector formats cheap.**
  Both directions are thin. Playing is "records → paths + transforms",
  and recording is "paths + transforms → records", so the metafile looks
  the same at every size because it never stopped being geometry.
