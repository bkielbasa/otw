---
title: "Offsets that look like pointers: OpenGL's unpack path as the mirror of pack, pixel buffer objects, and 24 bits of depth in a float"
date: 2026-12-10
issue: [318, 319, 320]
tags: [opengl, graphics, testing]
description: "OTW's texture uploads read only two of the eight unpack modes, treated a pixel buffer's offset as an address, and had no depth-and-stencil format. Making unpacking the mirror of packing fixed the first, a null pointer that is offset 0 the second, and a half-ulp bound shows why a 24-bit depth survives a float."
---

OTW runs Windows programs on its own kernel, and its `opengl32.dll` draws
OpenGL in software. #286 rewrote the *pack* path: how `glReadPixels` and
`glGetTexImage` lay pixels out in the program's memory under the eight
`GL_PACK_*` modes. This post is about the other direction, *unpacking*:
`glTexImage*`, `glTexSubImage*`, `glDrawPixels`, `glBitmap` and
`glPolygonStipple` reading the program's pixels. It also covers the two
features that sit on both paths: pixel buffer objects and the
`GL_DEPTH_STENCIL` format.

## The symptoms

Three problems were found while doing #286:

- **#318.** The unpack side read `GL_UNPACK_ALIGNMENT` and
  `GL_UNPACK_ROW_LENGTH` and nothing else. `glPixelStore` accepted the
  other six unpack modes and threw them away. A program that uploads a
  tile out of a larger image with `GL_UNPACK_SKIP_PIXELS` and
  `GL_UNPACK_SKIP_ROWS` got the image's top-left corner instead. A
  big-endian file uploaded with `GL_UNPACK_SWAP_BYTES` came out as noise.
  `glBitmap` ignored `GL_UNPACK_LSB_FIRST`. On top of that, a
  `GL_UNSIGNED_INT` colour was divided by 255 instead of 2^32 - 1, so any
  value above 255 was white.
- **#319.** With a buffer bound to `GL_PIXEL_UNPACK_BUFFER`, the `pixels`
  argument of `glTexImage2D` is an offset into that buffer, not an
  address. OTW did not know the target, so it read guest address 0x40 or
  similar, and treated offset 0 as "no data".
- **#320.** `GL_DEPTH_STENCIL` with `GL_UNSIGNED_INT_24_8` (and the
  32-bit float variant) was rejected with `GL_INVALID_ENUM`, on both
  paths.

## Unpacking is packing read backwards

OpenGL 2.1 defines both paths with one placement rule. Section 3.6.4 says
where the i-th group of the j-th row comes *from* for `glDrawPixels`.
Section 4.3.2 says `glReadPixels` writes it to the same place, under the
pack modes instead. The eight modes have the same meaning on both sides;
only their names differ (table 3.1 and table 4.5), and the names are
16 apart:

| unpack | pack | meaning |
|---|---|---|
| `0x0CF0` SWAP_BYTES | `0x0D00` | reverse each element's bytes |
| `0x0CF1` LSB_FIRST | `0x0D01` | bitmaps: bit 0 is the first pixel |
| `0x0CF2` ROW_LENGTH | `0x0D02` | groups a row (0: the width) |
| `0x0CF3` SKIP_ROWS | `0x0D03` | rows before the first |
| `0x0CF4` SKIP_PIXELS | `0x0D04` | groups before the first in a row |
| `0x0CF5` ALIGNMENT | `0x0D05` | rows start at a multiple of 1, 2, 4, 8 |
| `0x806D` SKIP_IMAGES | `0x806B` | 3D: images before the first |
| `0x806E` IMAGE_HEIGHT | `0x806C` | 3D: rows an image (0: the height) |

The fix gives the client state two copies of the same structure,
`PixelStore`, one for each side. `glPixelStore` maps an unpack name to its
pack twin and sets the field on the unpack copy. The unpack readers then
take the `Layout` that the pack path already computes (bytes per group,
per row, per image, and the start after the skips), and read each group
at `Layout::offset(x, y, z)`. Before, they computed their own row stride.

```mermaid
flowchart LR
    subgraph client["client state"]
        U["PixelStore (unpack)"]
        P["PixelStore (pack)"]
    end
    U --> L["packing::layout<br/>group, row, image, start"]
    P --> L
    L --> R["Unpack: glTexImage, glDrawPixels,<br/>glBitmap, glPolygonStipple"]
    L --> W["Pack: glReadPixels, glGetTexImage,<br/>glGetPolygonStipple"]
    B[("pixel buffer object<br/>or client memory")] <--> R
    B <--> W
```

### Swapping bytes over the whole span

`SWAP_BYTES` reverses the bytes of every 2- or 4-byte element (table 3.7).
On the pack side the element is swapped as it is written. On the unpack
side it is simpler to swap the whole span once, chunk by chunk from the
pointer, and then read it as if no swap had been asked for. That only
works if every element starts a whole number of elements past the pointer,
and it does. A group is `n` elements, so its size is a multiple of the
element size `s`. A row is either `n l` elements (when `s >= a`) or
rounded up to the alignment `a`. Both are multiples of `s`, because `s`
and `a` are powers of two and `a > s` in the second case. The skips count
groups, rows and images. So every element of the block, the padding
included, sits at a multiple of `s`, and swapping the span in `s`-byte
chunks swaps each element exactly once.

## A null pointer that is offset 0

ARB_pixel_buffer_object, which OpenGL 2.1 took into the core (sections
3.6.1 and 4.3.2), reuses the pointer arguments. When a buffer is bound to
`GL_PIXEL_UNPACK_BUFFER`, the `pixels` of `glTexImage2D` is an offset into
it. When one is bound to `GL_PIXEL_PACK_BUFFER`, the `pixels` of
`glReadPixels` is one. Issue 19 of the extension makes a point that
matters for any implementation that checks for null: with a buffer bound,
`NULL` is offset 0, a real upload, and not "allocate without data".

```mermaid
sequenceDiagram
    participant App
    participant GL as OTW opengl32
    participant Buf as buffer object data
    App->>GL: glBindBuffer(GL_PIXEL_PACK_BUFFER, 7)
    App->>GL: glReadPixels(..., GL_RGB, GL_UNSIGNED_SHORT_5_6_5, 0)
    GL->>GL: span 4 bytes at offset 0: fits, aligned, not mapped
    GL->>Buf: write F8 1F F8 1F (with GL_PACK_SWAP_BYTES)
    App->>GL: glBindBuffer(GL_PIXEL_UNPACK_BUFFER, 7)
    App->>GL: glTexImage2D(..., GL_RGB, GL_UNSIGNED_SHORT_5_6_5, NULL)
    Note over GL: NULL is offset 0, not "no data"
    Buf->>GL: read 4 bytes, swap, unpack
    App->>GL: glGetTexImage(GL_RGB, GL_UNSIGNED_BYTE)
    GL-->>App: 255 0 255, 255 0 255
```

The checks happen before anything is read or written, and a failure
leaves everything as it was (issue 10 of the extension). Each raises
`GL_INVALID_OPERATION`:

- the span the block reaches, from the offset, passes the end of the
  buffer's data;
- the offset is not a multiple of the type's size in table 3.5 (4 for
  `GL_UNSIGNED_INT_8_8_8_8`, 2 for `GL_UNSIGNED_SHORT`). `glBitmap`,
  `glPolygonStipple` and compressed images are in bytes and have no such
  rule;
- the buffer is mapped (section 2.9, and Mesa's "PBO is mapped").

The same goes for the calls that are easy to forget: `glBitmap`,
`glPolygonStipple` and `glGetPolygonStipple`, `glPixelMap*v` and
`glGetPixelMap*v`, and `glCompressedTexImage*`. The polygon stipple is
also defined as a 32 x 32 `GL_COLOR_INDEX` `GL_BITMAP` unpack (section
3.5.6), so it now follows `GL_UNPACK_LSB_FIRST` and the skips too.

## Depth and stencil in one word

GL 3.0 (from EXT_packed_depth_stencil) adds the `GL_DEPTH_STENCIL` format
with two types:

```
GL_UNSIGNED_INT_24_8               one 32-bit word
  31                        8 7        0
  [ depth, 24 bits unsigned ][ stencil ]

GL_FLOAT_32_UNSIGNED_INT_24_8_REV  two 32-bit words
  word 0: depth as a float
  word 1: [ unused, 24 bits ][ stencil ]
```

The group is a single element, 4 or 8 bytes. The format takes only these
two types (`GL_INVALID_ENUM` otherwise, as Mesa), and the two types go
with no other format (`GL_INVALID_OPERATION`, the usual rule for packed
types). For textures, GL 3.0 section 3.8.1 adds that depth data goes only
into depth textures and the other way round. A `GL_DEPTH24_STENCIL8`
texture given RGBA data is an error, while depth-only data for it is fine
and leaves its stencil zero.

OTW's textures keep texels as 8-bit ARGB unless the format is a float or
integer one. A depth texture uploaded as `GL_UNSIGNED_INT_24_8` and read
back would have lost 16 of its 24 depth bits, so depth textures now keep
their depth as floats, and the stencil indices in a plane of their own.

### Why 24 bits of depth survive a float

The round trip test uploads words and expects `glGetTexImage` to return
the same words. The depth goes from a 24-bit integer `k` to the float
`k / (2^24 - 1)` and back through `round(d (2^24 - 1))`. A float has 24
bits of significand, so it is not obvious that this is exact. For `d` in
[0.5, 1), floats are 2^-24 apart, so the stored value is off by at most
half of that, 2^-25. Multiplied by 2^24 - 1, the error is at most

```
2^-25 (2^24 - 1) = 1/2 - 2^-25  <  1/2
```

so the rounding lands on `k` again. Below 0.5 the floats are closer
together and the error is smaller still. The test's words (0xFFFFFF2A,
0x12345678, 0x800000FF, 0x00000001) all come back byte for byte. A
`GL_FLOAT_32_UNSIGNED_INT_24_8_REV` texture comes back with the float as
it was and the unused 24 bits zero, which is what Mesa writes.

## What it teaches

The pack path of #286 was written so that one function knows where a
group lies. Using it on the unpack side as well removed a second stride
calculation and made the six ignored modes work. Pixel buffer objects
then only had to choose where the bytes of that span come from or go to.
Most of the bugs were in the copies: two places that computed a layout,
two meanings of a null pointer, and two precisions for one depth value.
