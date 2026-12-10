---
title: "Drawn in the colour it had: telling a drawn pixel from an untouched one by asking, not by comparing"
date: 2026-12-10
issue: [321, 269, 267]
tags: [gdi, graphics, testing]
description: "OTW decides which pixels of a DIB section a GDI call left alone so it can keep their extra bits. It used to guess from the colour: same colour as before, not drawn. GradientFill into 6- and 4-bit formats lands on the old colour often enough to show up in Windows' hashes. The fix is to record which pixels each call writes."
---

OTW draws a program's GDI calls itself. A DIB section is a bitmap whose
pixels live in the program's own memory, in whatever format the program
picked: 555, 565, 10-10-10, or a 32-bit pixel with 6 bits per channel.
OTW draws into a host copy of each section at 8 bits per channel. Before
a call it decodes the program's pixels into that copy, and afterwards it
encodes them back.

For most formats that round trip is exact. It is not exact for fields
longer than 8 bits, or for bits that no mask covers: the unused top bit
of a 555 pixel, or the 14 bits a 6-6-6 pixel leaves over in 32. Windows
leaves the pixels it does not draw exactly as they were, those bits
included. #269 made OTW do the same by guessing which pixels were not
drawn.

## The guess

```mermaid
flowchart LR
    O[old pixel] --> D1[decode]
    N[new pixel, encoded from the surface] --> D2[decode]
    D1 --> C{same colour?}
    D2 --> C
    C -- yes --> K["keep the old bits (taken as not drawn)"]
    C -- no --> W[write the new pixel]
```

A pixel that a call drew in exactly the colour it already had looks just
like one it never touched. Windows writes a drawn pixel whole: the fields,
and 0 everywhere else. So in that one case OTW kept bits that Windows
clears.

## How it showed up

Wine's `dlls/gdi32/tests/dib.c` fills a 512x512 section with `0xCC` bytes,
draws GradientFill rectangles and triangles into it, and compares the
SHA-1 of the bits with hashes recorded on Windows. In #267 the hashes
matched through GDI in every format except two, and only for the
triangles: r6g6b6 (32 bits, masks `0x3F000`, `0xFC0`, `0x3F`) and r4g4b4
(16 bits, `0xF00`, `0xF0`, `0xF`). The same arithmetic, written straight
into a buffer without the round trip, matched Windows in both.

In those formats `0xCCCCCCCC` decodes to a colour that a smooth gradient
crosses. With 6 or 4 bits a channel there are few colours to land on, so
some triangle pixels landed exactly on it:

| format | old pixel | its fields | drawn in that colour, Windows writes | OTW kept |
|---|---|---|---|---|
| r6g6b6 | `0xCCCCCCCC` | `0x0C`, `0x33`, `0x0C` | `0x0000CCCC` | `0xCCCCCCCC` |
| r4g4b4 | `0xCCCC` | `0xC`, `0xC`, `0xC` | `0x0CCC` | `0xCCCC` |

The rectangles never reach that colour, which is why they matched.

## Asking instead of comparing

The host surface now carries an optional bitset, one bit per pixel. While
a drawing call runs on a section whose round trip loses bits, every pixel
the call writes sets its bit. This happens in `Surface::put` (the one
place almost all drawing goes through), in the row copy used for plain
blits, in the GL frame copy, and for the rows `SetDIBits` and the bytes
`SetBitmapBits` are given. The write-back then needs no guessing:

```mermaid
sequenceDiagram
    participant P as program's bits
    participant G as GDI call (with_dc / blit)
    participant S as host surface
    G->>P: read and decode
    G->>S: start tracking (all bits clear)
    G->>S: draw (put sets the pixel's bit)
    G->>S: take the bitset
    G->>P: encode: drawn pixels whole, others keep their old bytes
```

The comparison is still there as a fallback, for a surface changed in a
way nothing tracked (a resize). Two details came out of writing the
tests. The bitset counts the surface's top-down rows, while a bottom-up
section stores its lines from the bottom, so the write-back has to map
each line to its row. And a 16-bit row of odd width ends in two
bytes of padding that belong to no pixel. The old comparison walked the
bits as one flat run of 2-byte values, so it treated the padding as a
pixel: encoded as 0, which decodes to a different colour from `0xFFFF`,
so it was "drawn" and zeroed. The new walk goes row by row, so the bitset
lines up with the pixels, and it leaves the padding as it was.

## Checked

The #267 tests now check the r6g6b6 and r4g4b4 triangle hashes from
Windows through the whole GDI path, as they already did for the other
formats. A 3x2 bottom-up 555 section of `0xFF` bytes pins the rest:
`SetPixel` in white writes `0x7FFF` over `0xFFFF`, `PatBlt(WHITENESS)` does
the same for the pixels it covers, a `BitBlt` from a white bitmap does it
for the pixel it copies, and `SetDIBits` for the line it is given. The
pixels nobody drew, and the padding, keep their bytes. The #269 tests,
which check that untouched pixels keep their extra bits, still pass
unchanged.

## What it teaches

"Did this change?" and "was this written?" are different questions. They
give the same answer only when no write can produce the value that was
already there. A lossless format makes the difference invisible, and the
coarser the format, the more often a write repeats the old value. When an
emulator mirrors memory the program owns, it needs to know what it wrote,
not work it out from what it sees.
