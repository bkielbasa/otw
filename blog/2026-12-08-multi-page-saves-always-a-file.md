---
title: "A multi-page save that is a whole file after every page: rewriting a stream from the first changed byte"
date: 2026-12-08
issue: [179]
tags: [gdi, graphics, dotnet, testing]
description: "GDI+ writes multi-frame TIFFs and GIFs page by page through SaveAdd. OTW wrote files after every page but streams only at Flush. Now both write as pages come, a stream from the first byte that changed, so the stream holds a readable file between pages; and the JPEG encoder learned 4:4:4 and progressive files."
---

GDI+ saves a picture of several pages in three steps, as `System.Drawing`
exposes them:

```
image.Save(stream, tiffEncoder, { SaveFlag = MultiFrame })   // page 1
image.SaveAdd(page2, { SaveFlag = FrameDimensionPage })      // page 2
image.SaveAdd({ SaveFlag = Flush })                           // done
```

Issue #179 listed three gaps in how OTW did this. Only TIFF took part: a
multi-frame GIF save wrote a single frame. The JPEG encoder wrote baseline
4:2:0 only. And the two kinds of destination behaved differently: a save
to a file rewrote the whole file after every page, while a save to a
stream (an `IStream` the program implements, as WinForms' `GPStream`
wraps a .NET `Stream`) wrote nothing until `Flush`. A program that looked
at its `MemoryStream` between pages found it empty.

## Writing as pages come

The obvious fix for streams is to do what files do: encode all the pages
so far after each page and write them out. A file can simply be
overwritten. A stream cannot: OTW does not own it, it may already hold
data before the picture (a program can write a header, then save an image
after it), and rewriting everything on every page costs time
proportional to the square of the page count.

The fix uses one property of both formats: adding a page changes very
little of what was already written.

- A **GIF** ends with a one-byte trailer, `0x3B`. A file of n + 1 frames
  is the file of n frames without its last byte, then the new frame's
  extension blocks, image descriptor, colour table and data, and a new
  trailer. The encoder now writes frames after the first with colour
  tables of their own, so earlier bytes never depend on later frames.
- A **TIFF** chains its pages through "offset of the next IFD" fields.
  Adding a page changes the last IFD's next pointer from 0 to the new
  IFD's offset, and appends the page.

So after each page the encoder produces the whole file, the save compares
it with what it wrote to the stream last time, and writes only from the
first byte that differs:

```mermaid
sequenceDiagram
    participant P as Program
    participant G as OTW GDI+
    participant S as IStream (the program's)
    P->>G: SaveImageToStream(page 1, MultiFrame)
    G->>S: Seek(0, STREAM_SEEK_CUR) → start
    G->>S: Write(file of 1 page)
    Note over S: a whole GIF/TIFF already
    P->>G: SaveAddImage(page 2, FrameDimensionTime)
    G->>G: encode 2 pages, compare with what was written
    G->>S: Seek(start + first differing byte, STREAM_SEEK_SET)
    G->>S: Write(the rest: new trailer or next-IFD link, page 2)
    P->>G: SaveAdd(Flush)
    Note over G: nothing left to write: the save ends
```

The unit test runs this against a fake `IStream` that logs every
`Write` with its position. It puts four bytes of "head" in the stream
before saving, adds pages through `SaveAddImage` and through
`SaveAdd(FrameDimensionTime/Page)` (which adds the image's own frame on
display), and checks that after each page the stream from byte 4 on
decodes as a file of that many pages, that the second write starts past
the first page, and that `Flush` writes nothing and leaves the head
alone. Files still get rewritten whole, so files and streams now both
hold a whole picture after every page.

## Two numbers the wrong way round

The `EncoderValue` enumeration in `gdiplusenums.h` goes:

```
EncoderValueMultiFrame            18
EncoderValueLastFrame             19
EncoderValueFlush                 20
EncoderValueFrameDimensionTime    21
EncoderValueFrameDimensionResolution 22
EncoderValueFrameDimensionPage    23
```

OTW had `Flush` as 19 and `LastFrame` as 20, and GDIP.EXE, the test
program, passed 19 to `SaveAdd` with a comment saying "Flush". The test
passed because `SaveAdd` ended the save on either value. The difference
mattered for `SaveAddImage`: with `LastFrame` (19), meaning "this page is
the last, finish the file", OTW added the page and kept the save open; a
later `Flush` (20) was then taken as `LastFrame`. Both constants are
fixed, and the test program now passes 20.

## GIF: frames, delays and the loop

A multi-frame GIF save writes the first frame's size as the logical
screen and its palette as the global colour table, and every later frame
with a local colour table. When there is more than one frame, each gets a
graphic control extension with its delay, taken from the frame's
`PropertyTagFrameDelay` (one value per frame of the file it came from, so
the right one for the frame on display), and the first frame's
`PropertyTagLoopCount` becomes a `NETSCAPE2.0` application extension. A
frame with transparent pixels gets a transparent index, and the decoder
shows the frame before through it. I could not check Windows' behaviour
here: Windows' encoder is reported to ignore the delay property when
saving, which the GDIP.EXE check of the delays would then fail on
Windows.

## JPEG: 4:4:4 and progressive

GDI+'s JPEG encoder takes four parameters: Transformation, Quality, and
the luminance and chrominance quantization tables. It has no parameter
for chroma subsampling or progressive scans. OTW's encoder now supports
both, and they are used where GDI+'s own behaviour calls for them:

- **A transformation keeps the file's layout.** On Windows,
  `EncoderTransformation` on a picture read from a JPEG is a lossless
  rotation or flip: the coefficients are moved, not decoded and
  re-encoded, so the file keeps its sampling, its scan order and its
  tables. OTW rotates the pixels and re-encodes them with the source
  file's own layout and quantization tables. The test picture GDIP.EXE
  uses is 4:4:4 (ImageMagick with `-sampling-factor 1x1`), and turning
  it half round now gives a 4:4:4 file again.
- **The program's tables.** `EncoderLuminanceTable` and
  `EncoderChrominanceTable` (64 SHORTs each) replace the scaled Annex K
  tables.
- **Progressive on request.** `EncoderRenderMethod` with
  `EncoderValueRenderProgressive`, or `EncoderScanMethod` with
  `EncoderValueScanMethodInterlaced`, gives a progressive file. Windows'
  JPEG encoder does not list either parameter, so on Windows the result
  would be baseline; both are valid JPEGs.

The progressive writer is the simplest one the standard allows: one DC
scan of all three components interleaved, then one AC scan per component
for coefficients 1 to 63, with no successive approximation. The one
subtle part is which blocks an AC scan codes. An interleaved scan walks
MCUs, so a 4:2:0 picture 21 pixels wide codes two MCUs, four luminance
blocks across. A scan of one component alone walks that component's own
blocks, only as many as the picture covers: ⌈21 / 8⌉ = 3 luminance blocks
across, not 4. Coding the padding block too shifts every later block and
the decoder reads garbage. The unit test encodes pictures of odd sizes
(21×13 and 3×30, subsampled and not) both ways and requires the
progressive file to decode to exactly the same pixels as the baseline
one.

## What it teaches

When a file format can be appended to (a trailer to drop, a link to
patch), "write the whole file again" and "write incrementally" are the
same operation once you diff against what you wrote: the diff finds the
patch point by itself, and no format-specific seek logic is needed.
