---
title: "Playing the rest of an EMF: brushes that pick their colours when they paint, raster operations as truth tables, and fonts the program brought"
date: 2026-12-08
issue: [187, 188]
tags: [gdi, graphics, fonts, testing]
description: "A GDI record is not a picture of what to draw but an instruction to a device context, so a monochrome pattern brush has no colours until it paints and a mix mode needs the pixel underneath. How OTW's GDI+ now plays arcs, round rectangles, region paints, MaskBlt, PlgBlt and TransparentBlt from EMF files, and finds fonts the program added itself."
---

GDI+ can draw an EMF file: `Image::FromFile("chart.emf")`, then
`Graphics::DrawImage`. When the file holds only GDI records (no EMF+ in
its comments), GDI+ hands them to GDI, and whatever GDI does with each
record is what the picture is. OTW plays those records with its own GDI+
renderer (`src/win32/gdiplus/metafile.rs`). After #178 it understood
rectangles, ellipses, polygons, paths, text and the common bitmap records,
and skipped the rest without a word: a chart with rounded bars, a pie
chart drawn with `Pie`, a sprite drawn with `TransparentBlt` came out with
holes.

Issue #187 listed what was missing: `EMR_ROUNDRECT`, `ARC`, `CHORD`,
`PIE`, `ARCTO`, `ANGLEARC`, `POLYDRAW`; `MASKBLT`, `PLGBLT`,
`TRANSPARENTBLT`; `FILLRGN`, `FRAMERGN`, `INVERTRGN`, `PAINTRGN`; pens
with pattern or hatch brushes, `CREATEDIBPATTERNBRUSHPT`,
`CREATEMONOBRUSH`; and the state records `SETMITERLIMIT`,
`SETARCDIRECTION` and `SETROP2`. Most of them are geometry and were quick.
Three were not, and they share a lesson: an EMF record is an instruction
to a device context, not a description of pixels, so playing it means
keeping the DC's state the way GDI keeps it.

## A brush with no colours

`CreatePatternBrush` on a 1-bit bitmap makes a brush whose bits are not
colours. GDI's rule: a 0 bit paints in the DC's *text* colour, a 1 bit in
its *background* colour, both as they are when the brush is used, not when
it was made. The EMF keeps that: `EMR_CREATEMONOBRUSH` carries the bits and
a two-entry palette that GDI ignores, and the colours come from whatever
`EMR_SETTEXTCOLOR` and `EMR_SETBKCOLOR` said last before each fill.

Hatched brushes have the same kind of late binding: the gaps between the
hatch lines are the background colour when the background mode is
`OPAQUE` and untouched when it is `TRANSPARENT`. The player used to turn
`EMR_CREATEBRUSHINDIRECT` straight into a GDI+ brush with transparent
gaps, which is right for one mode only.

So the player no longer turns GDI brushes into GDI+ brushes when the
records create them. It keeps what the record said:

```rust
enum GdiBrush {
    Plain(Brush),
    Hatch { style: u32, fore: u32 },
    Mono(Mono),      // bits, not colours
    Pattern(Bitmap), // a DIB, tiled from the device origin
}
```

and resolves the selected one each time something is filled or stroked,
against the DC state of that moment. A pen is the same: `EMR_EXTCREATEPEN`
has a `LOGBRUSH` inside it, so a pen can be hatched or patterned, and its
brush resolves the same way.

```mermaid
sequenceDiagram
    participant EMF as EMF records
    participant DC as Player's DC state
    participant R as GDI+ renderer
    EMF->>DC: CREATEMONOBRUSH #4 (8x8 bits)
    Note over DC: stored as bits: no colours yet
    EMF->>DC: SETTEXTCOLOR red, SETBKCOLOR blue
    EMF->>DC: SELECTOBJECT #4
    EMF->>DC: RECTANGLE
    DC->>R: texture: 0 bits red, 1 bits blue
    EMF->>DC: SETTEXTCOLOR green
    EMF->>DC: RECTANGLE
    DC->>R: texture: 0 bits green, 1 bits blue
```

## A mix mode needs the pixel underneath

`SetROP2` sets how a pen or brush combines with what is already there:
`R2_XORPEN`, `R2_NOT`, `R2_MERGEPEN` and thirteen more. Each is a two-input
truth table over the pen colour P and the destination D, applied bit by
bit, and its number minus one *is* the table: `R2_COPYPEN` is 13, and
12 = `1100` in binary has its bits set exactly where P = 1. OTW's GDI
already evaluated those tables (`gfx::rop2`); what the GDI+ renderer lacks
is a way to apply one, since it composites colours with coverage and
alpha.

The player wraps the canvas instead of changing the renderer. For any mode
but `R2_COPYPEN` it draws aliased, as a copy, onto a canvas whose `put`
reads the pixel underneath and writes the operation of the two:

```rust
fn put(&mut self, x: i32, y: i32, argb: u32) {
    if argb >> 24 == 0 {
        return; // a hatch's gap in TRANSPARENT mode
    }
    let d = self.inner.get(x, y);
    self.inner.put(x, y, 0xFF00_0000 | gfx::rop2(self.mode, argb & 0xFF_FFFF, d & 0xFF_FFFF));
}
```

`EMR_INVERTRGN` is the same canvas with `R2_NOT`. The bitmap records go a
step further: a `BitBlt` or `StretchBlt` with anything but `SRCCOPY` runs
a three-input table (pattern, source, destination: the high word of the
ROP is the table, `0xCC` is "source") over every destination pixel, with
the source pixel picked whole. `MaskBlt` adds a monochrome mask that picks
between two tables per pixel, the ROP4's foreground one where the mask is
1 and its background one where it is 0; `PlgBlt` maps the source onto any
parallelogram and copies only where its mask is 1; `TransparentBlt` skips
the source pixels of one colour.

```mermaid
flowchart LR
    M{"mask bit at<br/>(x - xDest + xMask,<br/>y - yDest + yMask)"} -- 1 --> F["foreground ROP3<br/>(ROP4 bits 16-23)"]
    M -- 0 --> B["background ROP3<br/>(ROP4 bits 24-31)"]
    F --> T["truth table over<br/>P (brush), S (source), D (page)"]
    B --> T
    T --> D[destination pixel]
```

The unit tests pin each of these with a few pixels: `SRCINVERT` of white
over red is cyan, `DSTINVERT` of red is cyan, `PATINVERT` of a blue brush
over red is magenta, and `MAKEROP4(SRCCOPY, DSTCOPY)` with a mask whose
left half is set copies only the left half of the source.

## A specification that says integer

`EMR_SETMITERLIMIT` is documented in MS-EMF as holding the limit as an
unsigned 32-bit integer. Windows' GDI writes the `FLOAT` that
`SetMiterLimit` takes. Read as an integer, Windows' 10.0 is 1092616192;
read as a float, an integer 10 is 1.4e-44. The player accepts both: the
value as a float when that is a sane limit (1 or more, finite), else the
integer. The test checks a 6-pixel mitered join of two lines meeting at 62
degrees, whose point reaches 5.8 pixels past the corner at the default
limit of 10 and is bevelled at a limit of 1, written either way.

## Fonts the program brought

Issue #188 was about text. A metafile names fonts by family only: an EMF+
font object holds the family name and the size, a GDI `LOGFONT` the face
name. The player looked them up among the system's fonts. A program that
ships its own font and loads it at run time, with a GDI+ private font
collection (`PrivateFontCollection` in .NET) or with
`AddFontResourceEx(..., FR_PRIVATE)`, draws in that font on screen; play a
metafile of the same drawing and the text fell back to the default face.

The fonts a process added already have one home in OTW,
`ttfont::State` in the process's shared state: `GdipPrivateAddFontFile`
and `GdipPrivateAddMemoryFont` are built on `AddFontResourceEx` and
`AddFontMemResourceEx`, and both GDI's `CreateFont` and GDI+'s
`DrawString` look there first. The player was the one caller that built
an empty `State::default()` for itself. Now `metafile::play` takes the
process's state, and `GdipDrawImage*` passes a copy of it (cheap: the font
data is behind an `Arc`) before taking the canvas, whose DC path holds the
shared state borrowed.

```mermaid
sequenceDiagram
    participant P as Program
    participant G as GDI+ (OTW)
    participant S as ttfont::State (per process)
    participant M as Metafile player
    P->>G: GdipPrivateAddFontFile("box.ttf")
    G->>S: AddFontResourceExW(FR_PRIVATE)
    P->>G: GdipDrawImageRectI(metafile)
    G->>S: clone (Arc'd faces)
    G->>M: play(..., &fonts)
    M->>S: "OTW Box"? (private fonts first)
    S-->>M: the box font
```

To see the difference in a test the font has to be unmistakable, and no
font file can be committed for it, so the tests build one: a TrueType font
of nine tables and one glyph, "I", which is a box the whole advance wide
from the baseline to the ascent. At 20 pixels to the em the box is 20 by
16 pixels, 320 dark pixels; any real font's "I" is a stem of 40 or so.
The unit test and GDIP.EXE both play an EMF+ `DrawString` and a GDI
`ExtTextOutW` naming "OTW Box": under 150 dark pixels before the font is
added, over 250 after.

## Checking it like a program would

GDIP.EXE and GDIP32.EXE, the GDI+ test programs, gained two sections.
`metafile_records` plays `gdimore.emf`, a 64-by-64 file of sixteen
16-pixel cells, one or two of #187's records each, and checks a few
pixels per cell. `private_fonts` plays the two text metafiles, adds
the box font with `AddFontResourceExW(FR_PRIVATE)` and checks the GDI one,
then with `GdipPrivateAddFontFile` and checks the EMF+ one (on Windows,
GDI's playback sees only GDI's private fonts). Both run headless through
OTW's test session and on OTW on bare metal in a VM, where the kernel's
serial log reports each program's exit code: 0 means every check passed.

What it teaches: when a file format is a recording of calls, the
receiver's state is part of the meaning of every record. Resolving
"what colour is this brush" or "which font is this name" at the moment
of creation is the natural shortcut and gets it wrong exactly when a
program changes the state in between.
