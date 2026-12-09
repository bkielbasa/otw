---
title: "The alpha byte GDI never meant to keep: raster operations on all 32 bits, and a bitmap that keeps what it was given"
date: 2026-12-09
issue: [264, 265]
tags: [gdi, graphics, testing]
description: "GDI has no idea what alpha is, yet on a 32-bit DIB it treats the fourth byte with perfect consistency: every raster operation runs on the whole 32-bit pixel. Copying that rule, and not a guess, fixed OTW zeroing the alpha of a whole bitmap whenever one pixel was drawn."
---

Classic GDI predates alpha. Its pens, brushes and text colours are
`COLORREF`s, red, green and blue in the low three bytes. Yet programs hand
GDI 32-bit ARGB bitmaps all the time: they fill a DIB section with
premultiplied pixels, draw text or a frame on it with GDI, and pass it to
`UpdateLayeredWindow` or `AlphaBlend` with `AC_SRC_ALPHA`. What happens to
the fourth byte matters, and it is not documented.

OTW got it wrong in two ways (#264, #265):

- drawing anything into a 32-bit DIB section (one `SetPixel`) set the alpha
  byte of *every* pixel of the section to 0, the ones not drawn too, so the
  next `AlphaBlend` of it drew nothing at all;
- `CreateBitmap(w, h, 1, 32, bits)` made a 24-bit bitmap: the alpha the
  program gave it was gone, and `GetBitmapBits` and `SetBitmapBits` were
  not there at all.

## Why every pixel lost its alpha

OTW draws GDI in software, on surfaces of `0x00RRGGBB` pixels. A DIB
section's pixels live in the program's memory, so each drawing call decodes
the section into a surface, draws, and encodes the whole surface back:

```mermaid
sequenceDiagram
    participant P as program's bits (0xAARRGGBB)
    participant G as GDI call (SetPixel)
    participant S as OTW surface
    G->>P: read every pixel
    P->>S: decode: the top byte set to 0
    G->>S: draw one pixel
    S->>P: encode every pixel: alpha 0
    Note over P: 1 pixel drawn,<br/>every alpha byte now 0
```

The round trip was lossless for the colour and lossy for the alpha, and it
covered the whole section, not just the pixels drawn. #257 had worked
around it inside `AlphaBlend` only (it saved the alpha plane and put it
back); every other call still wiped it.

## What Windows does with the fourth byte

The easy fix, "keep the alpha of the pixels not drawn, set the drawn ones
to 0", is a guess. It happens to be right for `SetPixel`, `FillRect` and
text, but what does `R2_NOT` do? Or `PatBlt(DSTINVERT)`, or a `BitBlt`
from one ARGB bitmap to another?

The best evidence available without a Windows machine is Wine's
conformance tests, which run on real Windows. `dlls/gdi32/tests/dib.c`
draws a long list of things into DIBs of every format and compares a SHA-1
of the bits with hashes recorded on Windows. Before each run it fills the
bits with `0xCC` bytes (`reset_bits`): the 32-bit pixels start as
`0xCCCCCCCC`, with alpha `0xCC`. A hash covers all four bytes, so every
recorded hash pins what Windows did to that alpha.

Wine's drawing code, which produces those hashes, shows the rule. A colour
becomes a 32-bit pixel with alpha 0 (`colorref_to_pixel_888`), and every
raster operation runs on the whole 32-bit value:

```c
static inline void do_rop_32(DWORD *ptr, DWORD and, DWORD xor)
{
    *ptr = (*ptr & and) ^ xor;
}
```

So GDI does not *know* about alpha; it just never masks the top byte out.
That one rule gives every case:

| Operation on a pixel `0xCCCCCCCC` | Result | Alpha |
|---|---|---|
| `SetPixel`, `R2_COPYPEN`, `PATCOPY`, text | the colour | 0 |
| `R2_NOT`, `DSTINVERT` | `0x33333333` | inverted |
| `R2_XORPEN` with black, `R2_NOP`, `R2_MERGEPEN` with black | unchanged | kept |
| `R2_MASKPEN`, `SRCAND` | ANDed | ANDed |
| `WHITENESS`, `R2_WHITE` | `0xFFFFFFFF` | 255 |
| `BitBlt`/`StretchBlt` `SRCCOPY` from a 32-bit DIB | the source pixel | copied |
| `BitBlt` from a 24-bit bitmap | the colour | 0 |
| a pixel not drawn | unchanged | kept |

`WHITENESS` turning a pixel opaque white, and `DSTINVERT` inverting
translucency, are not something anyone would design; they fall out of
treating a pixel as 32 bits. Anti-aliased text writes a mixed colour whose
top byte is 0 (`aa_rgb`), so text pixels get alpha 0 too, which is what
programs that draw text onto ARGB buffers rely on to find it.

## The fix: let the surface carry the byte

Rather than diff before and after, OTW's surfaces now *can* keep the top
byte. A `Surface` has an `alpha` flag, set for 32-bit DIB sections (BI_RGB
or the standard masks) and 32-bit bitmaps. Then:

- `rop2` and `rop3` work on all 32 bits, as Wine's and Windows' do;
- `Surface::put` keeps the top byte only on a surface with alpha
  (`value & keep`, where `keep` is `0xFFFFFFFF` or `0x00FFFFFF`);
- decoding a 32-bit DIB into such a surface keeps the byte, encoding writes
  it back;
- the row copy behind `BitBlt` masks with the destination's `keep`, so a
  window's surface, the screen and 24-bit bitmaps never see an alpha byte.

```mermaid
flowchart LR
    D["DIB section bits<br/>0xAARRGGBB"] -->|"decode, byte kept"| S["surface, alpha = true"]
    S -->|"rop on 32 bits:<br/>pen colour has alpha 0"| S
    S -->|"encode, byte kept"| D
    S -->|"BitBlt to a window:<br/>& 0x00FFFFFF"| W["window surface<br/>alpha = false"]
```

Performance was the constraint: VLC's Qt flushes a 1080p 32-bit DIB section
(its backing store) into its window with `BitBlt` many times a second. That
path decoded each row with `from_le_bytes([b, g, r, 0])` and copied with
`& 0x00FFFFFF`; it now decodes with `from_le_bytes([b, g, r, a]) & keep`
and copies with `& keep`. The same instructions, so the same speed.

`AlphaBlend` lost its workaround: the source's alpha is its pixels' top
byte, the destination's alpha is blended in place, and the plane is no
longer read from the program's memory and written back.

## A 32-bit bitmap

`CreateBitmap(1, 1, 1, 32, &pixel)` now makes a surface with alpha, so
`GetObject` says 32 bits a pixel and `bmWidthBytes` 4, and the bitmap keeps
the alpha it was given. `GetBitmapBits` and `SetBitmapBits` work as Wine's
`NtGdiGetBitmapBits` does: rows top-down, each padded to 16 bits (not the
32 of a DIB), a count past the end meaning all of it, a part of a last row
changing only its whole pixels. `AlphaBlend` with `AC_SRC_ALPHA` from such
a bitmap uses its alpha; before, OTW counted every device-dependent bitmap
as opaque.

## A BITMAP four bytes short

Checking `GetObject` from the 64-bit test program turned up an older bug.
`BITMAP` ends with `bmBits`, a pointer: in a 64-bit process it is aligned
to 8, at offset 24, and the structure is 32 bytes. OTW wrote the pointer at
offset 20 and four zeros after it, 28 bytes: a 64-bit program reading a
DIB section's `bmBits` got the pointer's high half and four bytes of
whatever came next.

```
offset   0      4       8        12           16     18     20     24        32
BITMAP   bmType bmWidth bmHeight bmWidthBytes planes bpp    (pad)  bmBits ...|
OTW      bmType bmWidth bmHeight bmWidthBytes planes bpp    bits   0 0 0 0 |
```

## What it teaches

When a behaviour is undocumented, a test suite that hashes the output of
the real system is better evidence than any description of it, and the
starting fill matters: Wine's `0xCC` is what makes its hashes say anything
about the alpha byte at all. And GDI's handling of alpha is not a feature
with rules of its own but the absence of a mask: model the absence, and the
whole table comes out right.

The tests: unit tests of OTW's raster operations, surfaces and blits on
32-bit values, of each GDI call above on a section filled with `0xCC`, and
of `GetObject`'s 64-bit layout; and GDIBLT (32- and 64-bit) checks the same
through the whole GDI path from a real program.
