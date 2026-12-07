---
title: "GDI+ for WinForms: one renderer, three calling conventions, and the float hiding in FillPieI"
date: 2026-12-07
issue: [56]
tags: [gdi, graphics, dotnet, testing, arm64]
description: "System.Drawing is a thin wrapper over GDI+'s flat API: some 600 functions that take floats. OTW now draws them itself, with one renderer for 32-bit, x64 and ARM64 programs. The hard part was not the rasterizer but the calling conventions: the angles of GdipFillPieI are floats even in the integer variant, and one wrong argument count crashed the 32-bit test program."
---

Every WinForms control that paints itself, and every `OnPaint` override
in a .NET application, goes through `System.Drawing`. That library is a
thin managed wrapper: `Graphics.FillEllipse` becomes a P/Invoke of
`GdipFillEllipse` in `gdiplus.dll`, `Bitmap.LockBits` becomes
`GdipBitmapLockBits`, `Graphics.DrawString` becomes `GdipDrawString`.
The "flat API" behind it is about 600 C functions with handles and
floats. Until now OTW had two small, separate pieces of it: PNG images
for 32-bit programs, and fonts and solid fills (drawn through GDI) for
64-bit ones. Issue #56 asked for the rest: images, text, paths, regions,
transforms, pens and brushes, antialiasing, drawn so they look as they
do on Windows.

## The shape of the work

GDI+ is a vector renderer of its own. It does not draw through GDI: it
keeps a world transform, a page unit and a clip in device space, turns
every shape into a path of lines and cubic Béziers, flattens it, and
fills the polygons with coverage, antialiased or not, through a brush.
So OTW's new `gdiplus` module is that pipeline:

```mermaid
flowchart LR
    A["GdipFillPie(g, brush, x, y, w, h, start, sweep)"] --> B["signature table:<br/>which arguments are floats"]
    B --> C["Path<br/>(GDI+ points + types)"]
    C --> D["world × container × page unit<br/>× pixel offset"]
    D --> E["flatten Béziers<br/>(tolerance 0.25 px)"]
    E --> F["scanline fill<br/>4 sub-scanlines when smoothed"]
    F --> G["coverage mask ∩ clip mask"]
    G --> H["brush: solid, hatch, texture,<br/>linear or path gradient"]
    H --> I["src-over or copy into<br/>bitmap ARGB / window DC"]
```

Pens are widened into polygons first (a band per segment, joins as
miter, bevel, round or clipped miter, caps, dashes measured in pen
widths) and filled with the nonzero rule, which is how GDI+ itself makes
a 5-pixel line out of a path. Text goes the same way: glyph outlines
from OTW's TrueType reader, quadratic curves raised to cubics, laid out
with GDI+'s rules (an em/6 margin on each side in the default format,
none in the typographic one; word wrap, alignment, `&` hotkeys, ellipsis
trimming) and filled as a path. Images are resampled into the
parallelogram the three destination points describe: nearest neighbour,
a box filter when shrinking, bilinear in premultiplied space otherwise.

The canvas is either a GDI+ bitmap (ARGB pixels, possibly living in the
program's own memory when it came from `GdipCreateBitmapFromScan0` with
a buffer) or a device context, whose surface is GDI's.

## Where does the float live?

The first design question was not about pixels. `GdipFillRectangle`
takes `(GpGraphics*, GpBrush*, REAL x, REAL y, REAL width, REAL height)`.
OTW dispatches Windows API calls with their integer arguments already
gathered, so for each function it has to know which parameters are
floats and where the caller put them. That depends on the architecture:

| | `graphics` | `brush` | `x` | `y` | `width` | `height` |
|---|---|---|---|---|---|---|
| x86 stdcall | `[esp+4]` | `[esp+8]` | `[esp+12]` (bits) | `[esp+16]` | `[esp+20]` | `[esp+24]` |
| x64 | RCX | RDX | **XMM2** | **XMM3** | `[rsp+40]` | `[rsp+48]` |
| ARM64 | X0 | X1 | **S0** | **S1** | **S2** | **S3** |

On x86 a float is just four bytes on the stack. On x64 the first four
arguments take a register *by position*: the third argument goes in
XMM2 whether or not the first two were integers, and RCX/RDX/R8/R9 and
XMM0–3 are one sequence. On ARM64 integers and floats are counted
separately: the first float is S0 even when it is the sixth argument,
and both kinds spill to the stack only after eight of their own. The
old 64-bit code had got this right for the handful of font functions
it knew; the new code makes it a table, one letter per parameter
(`p` for an integer, handle or pointer, `f` for a float), and a single
function that turns the signature into slots:

```mermaid
flowchart TD
    S["signature 'ppffff'"] --> X86["x86: every slot from the stack,<br/>floats as their bits"]
    S --> X64["x64: positions 0–3 from RCX…R9 or XMM0–3<br/>by position; the rest from the stack"]
    S --> ARM["ARM64: integers X0–X7 and floats S0–S7<br/>counted separately; then the stack"]
    X86 --> E["one implementation:<br/>api::call(name, Args)"]
    X64 --> E
    ARM --> E
```

The table also gives the 32-bit argument count (the bytes `stdcall`
pops), so a 32-bit program, a 64-bit one and an ARM64 one all reach the
same implementation with the same `Args`. One unit test feeds a 64-bit
`GdipFillRectangle` x and y in "XMM2" and "XMM3" and width and height on
the stack and checks the rectangle that lands; another gives an ARM64
`GdipCreateFont` its em size in S0 between integer arguments in X0 and
X1.

## The float hiding in FillPieI

GDI+ has integer twins of most drawing functions: `GdipFillRectangleI`
takes `INT`s where `GdipFillRectangle` takes `REAL`s. The natural code
reads "the coordinates" with one helper that converts from integers when
the name ends in `I`. The first unit-test run of the new module had 56
of 58 tests passing, and one of the two failures was this:

```
test win32::gdiplus::tests::ellipses_pies_and_arcs_are_curves ... FAILED
assertion `left == right` failed   (pixel (30, 70) of a 0°–90° pie)
  left: 4294901760      ← 0xFFFF0000, red
 right: 0
```

A quarter pie from 0° to 90° covers the lower right quadrant; pixel
(30, 70) is lower *left* and should be empty. It was red because the pie
was the wrong size: `GdipFillPieI` is

```c
GpStatus GdipFillPieI(GpGraphics*, GpBrush*, INT x, INT y, INT width, INT height,
                      REAL startAngle, REAL sweepAngle);
```

The rectangle is integers, the angles are still floats. Reading the
angles through the same "integer when the name ends in I" helper turned
the bit pattern of `90.0f` (0x42B40000) into the integer 1,119,092,736
degrees. The same holds for `GdipDrawArcI`, `GdipDrawPieI`,
`GdipAddPathArcI` and `GdipAddPathPieI`; the tensions of the `Curve2I`
functions were already read as floats. The fix is two characters per
line, `a.f(6)` instead of `n(6)`; the lesson is that "the I variant" is
a property of some parameters, not of a function.

## One argument too many: the 32-bit crash

The 64-bit test program passed every one of its checks and the window
comparison on its first run but one (below). The 32-bit build of the
same C file never got as far as its window:

```
GDIP32.EXE ended before its window was checked: [Ok(3221225477)]
```

3221225477 is 0xC0000005, an access violation. The cause was in the
same table that solved the float problem. On 32-bit x86 the flat API is
`stdcall`: the callee pops its arguments, and OTW, standing in for the
callee, pops as many bytes as the signature has parameters.
`GdipCreateImageAttributes(GpImageAttributes **)` takes one; the table
had it in the two-argument group, next to `GdipCloneImageAttributes`.
So the program pushed 4 bytes and OTW popped 8:

```mermaid
sequenceDiagram
    participant P as GDIP32.EXE (images())
    participant O as OTW gdiplus
    P->>P: push &attributes (ESP -= 4)
    P->>O: call GdipCreateImageAttributes (ESP -= 4, return address)
    O->>O: write the handle to *arg0
    O-->>P: ret 8: ESP += 4 + 8
    Note over P: ESP is 4 bytes too high:<br/>the next pop or ret reads the caller's data
    P->>P: return from images() to a garbage address
    Note over P: 0xC0000005
```

A 64-bit program never notices: on x64 the caller cleans up, and an
argument the callee reads but the caller never passed is just an
unused register. That is why only the 32-bit build crashed, and why
arity bugs in a shared table hide until a 32-bit program calls the
function. The fix is one line; a unit test now pins
`arg_count("GdipCreateImageAttributes") == Some(1)`, and a comparison
of the program's `.def` list (which spells each function's stack bytes,
`GdipCreateImageAttributes@4`) against the table found no other
disagreement among the 112 functions it imports.

## What GDI+ means by a pixel

Two more decisions came from how GDI+ itself behaves, and both are
pinned by tests:

* **Pixel centres.** With the default `PixelOffsetMode`, GDI+ puts pixel
  centres on integer coordinates, so `FillRectangle(10, 10, 20, 20)`
  aliased covers pixels 10 to 29, and antialiased its edges are *half*
  covered. `PixelOffsetModeHalf` and `HighQuality` move the centres to
  half coordinates and the same rectangle is crisp. OTW maps world to
  raster as `device × translate(0.5, 0.5)` unless the mode is Half or
  HighQuality; images are always mapped with offset 0, which is why a
  4× `DrawImage` with nearest neighbour and `PixelOffsetModeHalf` gives
  exact 4-pixel blocks.
* **Path bounds include control points.** `GdipGetPathWorldBounds` of a
  line from (0,0) to (10,0) followed by a Bézier through (20,0),
  (20,10) to (10,10) is 20 wide on OTW, not the 17.5 the curve
  reaches: like Wine's reimplementation, OTW takes the bounds of the
  path's points, the Béziers' control points included, which is what
  the long-standing .NET complaint that `GraphicsPath.GetBounds` is
  "loose for curves" describes. (Clip and region bounds stay tight.)

## Testing against a program, then pinning it

Real WinForms needs the .NET runtime, which OTW cannot host yet (#57,
#58), so the real-program target is a program of our own: `GDIP.EXE`
and `GDIP32.EXE`, one C file built 64- and 32-bit with clang and
`lld-link` against import libraries made from a `.def` list, no SDK
(`scripts/build-gdiplus-guests.sh`). It calls the flat API the way
`System.Drawing` does:

* images: a PNG with a half-transparent pixel written to a temp file and
  loaded with `GdipCreateBitmapFromFile`; a 24-bit BMP and a JPEG loaded
  through an `IStream` the program implements itself, as `GPStream`
  wraps a .NET `Stream`; `DrawImageRect` scaled with nearest neighbour
  and bilinear; `DrawImageRectRect` with a colour key; `LockBits` read
  as 24-bit rows and written as 32-bit ones; a bitmap over the program's
  own memory; `SaveImageToFile` and `SaveImageToStream` as PNG with the
  encoder found through `GdipGetImageEncoders`, then loaded back;
* text: `MeasureString` (fitted characters, lines, box), `DrawString`
  antialiased and one bit per pixel (no ink outside the measured box),
  centred and right alignment, word wrap, the typographic format,
  `MeasureCharacterRanges`, bold, point sizes;
* paths, regions, transforms, pens, brushes as listed in the issue.

Each check counts; the exit code is 0 or 100 × the first failed check
plus the number failed. Then it opens a window and paints a scene
through `GdipCreateFromHDC`, and `tests/gdiplus_vm.rs` compares the
window's pixels with it: the crisp red rectangle's edges, a blended
pixel on the antialiased ellipse's rim, the gradient's ends and middle,
the 4× picture's quadrant boundary at exactly 32 pixels, a diamond
turned 45° about its centre, and a cross hatch clipped to a circle
(only black and yellow inside, 15 black pixels per 8×8 cell).

The one check the 64-bit program failed at first (check 85 of 134)
was the program's own fault: it sampled a tiled black-to-white gradient
exactly at the tile boundary, where "black" and "white" are the same
position and either answer is defensible. It now samples on either side
of it.

Every behaviour the program needed is pinned by unit tests of the
module alone, through both ABIs, with no program and no VM: 58 tests in
`src/win32/gdiplus`, from matrix algebra and Wine's angle "unstretching"
for elliptical arcs to `LockBits` strides, PNG round trips, hatch
patterns, the x64 XMM positions and the ARM64 S registers.

## What it teaches

* A flat API with floats is an ABI problem before it is a graphics
  problem. Write the parameter kinds down once, per function, and derive
  every calling convention from that table.
* Integer variants are per parameter. `FillPieI` is `INT` rectangle,
  `REAL` angles; a helper keyed on the function's name is wrong for
  exactly those functions, and only a pixel test notices.
* "Draws like Windows" is a set of conventions you can write down:
  where pixel centres are, whether bounds include control points, how
  wide a 1-pixel pen is. Each one is a small test.
