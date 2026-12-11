---
title: "Thirty-two bits a pixel: the display's depth, compatible bitmaps, and the alpha byte GDI writes as 0"
date: 2026-12-11
issue: [268]
tags: [gdi, graphics]
description: "OTW told programs the screen had 24 bits a pixel and made their compatible bitmaps 24-bit, so a premultiplied ARGB picture put into one lost its alpha. Windows has drawn at 32 bits since Vista, and its compatible bitmaps keep the fourth byte, which GDI's own drawing sets to 0."
---

A program that wants a picture with soft edges on a window (an icon with a
shadow, a rounded button, a fading splash screen) often builds it like
this:

1. `CreateCompatibleBitmap(screenDC, w, h)`: a bitmap in the display's
   format.
2. `SetDIBits` with 32-bit premultiplied ARGB pixels into it.
3. `AlphaBlend(windowDC, ..., memoryDC, ..., {AC_SRC_OVER, 0, 255, AC_SRC_ALPHA})`.

On OTW, step 3 drew the picture as an opaque rectangle. The shadow came out
as black and the rounded corners as squares. Nothing failed: every call
returned success.

## What OTW said about the screen

Before this change, OTW's GDI answered:

| question | OTW | Windows 10 |
|---|---|---|
| `GetDeviceCaps(hdc, BITSPIXEL)` | 24 | 32 |
| `GetDeviceCaps(hdc, COLORRES)` | 24 | 24 |
| `EnumDisplaySettings` `dmBitsPerPel` | 24 | 32 |
| `CreateCompatibleBitmap(screen)` | 24-bit, no alpha | 32-bit, alpha kept |

24 was not a wild guess. The screen really shows 24 bits of colour, and
`COLORRES` still says so on Windows. But a WDDM display has been 32 bits a
pixel since Vista: the fourth byte is padding to the hardware, and a
device-dependent bitmap (DDB) made "compatible" with it has the same 32-bit
layout. GDI keeps that byte through a copy. #264 and #265 taught OTW to keep
it in 32-bit DIB sections and in `CreateBitmap(w, h, 1, 32, bits)` bitmaps.
Compatible bitmaps, the most common kind, were still 24-bit surfaces whose
fourth byte is always 0. `AlphaBlend` refuses `AC_SRC_ALPHA` from a source
that is not 32 bits a pixel. A 24-bit DDB was let through as opaque, so a
program at least saw its picture.

```mermaid
flowchart LR
    subgraph before["Before: 24 bits"]
        A1[SetDIBits ARGB] --> B1["24-bit surface<br/>alpha byte dropped"]
        B1 --> C1["AlphaBlend AC_SRC_ALPHA<br/>taken as opaque"]
        C1 --> D1[black shadow, square corners]
    end
    subgraph after["After: 32 bits"]
        A2[SetDIBits ARGB] --> B2["32-bit surface<br/>alpha byte kept"]
        B2 --> C2["AlphaBlend AC_SRC_ALPHA<br/>s + d × (255 − a) / 255"]
        C2 --> D2[soft shadow, round corners]
    end
```

## The change

The display now says 32 everywhere a program can ask: `BITSPIXEL`,
`dmBitsPerPel` in `EnumDisplaySettings`, and the `wParam` of
`WM_DISPLAYCHANGE`. All of these come from one
constant in OTW's display adapter. `CreateCompatibleBitmap` and
`CreateDIBitmap` for a colour DC make the same 32-bit surface with alpha
that `CreateBitmap(.., 32, ..)` makes since #265. A DC with a monochrome
bitmap selected still gets monochrome bitmaps, as on Windows.

## The other side of the fourth byte

Keeping the byte has a consequence that is the same on Windows and is easy
to trip over. GDI's own drawing (`FillRect`, `TextOut`, `BitBlt` from a
24-bit source, `SetPixel`) treats a 32-bit pixel as 32 bits and writes the
colour's top byte, which is 0. A compatible bitmap drawn only with GDI is
therefore fully transparent to `AlphaBlend` with `AC_SRC_ALPHA`. Its
premultiplied colour is simply added to what is under it. One of OTW's
tests had pinned the old fallback: red copied into a compatible bitmap and
blended with `AC_SRC_ALPHA` came out red. It now comes out as red added to
white, which is white, and the same blend without `AC_SRC_ALPHA` is red, as
on Windows. Programs that draw with GDI and then blend use
`SourceConstantAlpha` without `AC_SRC_ALPHA`, or fill in the alpha
themselves, because on Windows they have to.

Two more tests had used a compatible bitmap to mean "a 24-bit bitmap". They
now make one with `CreateBitmap(w, h, 1, 24, NULL)`, so they still check
what they were written for. A blit from a 32-bit DIB section into a
compatible bitmap now keeps the section's alpha in it.

## Tests

`the_display_is_32_bits_a_pixel_and_its_compatible_bitmaps_keep_alpha`
follows the three steps above:

- `CreateDCA("DISPLAY")` reports `BITSPIXEL` 32, `PLANES` 1 and `COLORRES`
  24.
- A compatible bitmap's `BITMAP.bmBitsPixel` is 32.
- `SetDIBits` puts a half-transparent premultiplied red pixel and a
  transparent one into it, and `AlphaBlend` with `AC_SRC_ALPHA` over white
  gives pink (red 0xFF, green and blue about 0x7F) and leaves white.
- `GetDIBits` gives the alpha back.
- `CreateDIBitmap` makes the same 32-bit bitmap, and a DC with a
  monochrome bitmap still makes monochrome ones.

The display test that enumerates modes now checks `dmBitsPerPel` against
32 itself, not against the constant it comes from.

## What it teaches

A colour depth is two numbers, and Windows reports them separately.
`COLORRES` is how many bits of colour the screen shows. `BITSPIXEL` is how
the pixels are laid out in memory, and the layout is what programs build
bitmaps from. Giving the first number where the second is asked for kept
every picture on screen, and quietly threw away the one byte some programs
had put there on purpose.
