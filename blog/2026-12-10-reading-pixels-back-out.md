---
title: "Reading pixels back out: OpenGL's pack path, a luminance that is a sum, and a packed type read backwards"
date: 2026-12-10
issue: [286]
tags: [opengl, graphics, testing]
description: "glReadPixels and glGetTexImage wrote only bytes and floats and ignored the pack state. Writing OpenGL 2.1's whole pack path showed that glReadPixels' luminance is R + G + B while glGetTexImage's is R, and that the unpack side had been reading GL_UNSIGNED_INT_8_8_8_8 as its _REV twin."
---

OTW runs Windows programs on its own kernel, and its `opengl32.dll` draws
OpenGL in software. Programs get pixels back out of OpenGL with two calls:
`glReadPixels` (from the framebuffer) and `glGetTexImage` (from a
texture). When #279 added `glGetTexImage`, it reused the encoder that
`glReadPixels` already had. That encoder knew two types. `GL_FLOAT` came
out as floats. Every other type came out as one unsigned byte per
component, so `GL_UNSIGNED_SHORT` and `GL_UNSIGNED_SHORT_5_6_5` produced
data of the wrong size. It also ignored every pack mode except
`GL_PACK_ALIGNMENT` (#286).

## The symptom

A program that asks for `GL_RGBA, GL_UNSIGNED_SHORT` gives OpenGL a
buffer of 8 bytes a pixel and gets 4, all of them in the first half of
the buffer. A program that sets `GL_PACK_ROW_LENGTH` to read a tile into
a larger image gets the tile packed tightly at the start. A screenshot
tool that reads `GL_BGRA, GL_UNSIGNED_INT_8_8_8_8_REV` was the lucky case,
because that layout is the same bytes as `GL_BGRA, GL_UNSIGNED_BYTE` on a
little-endian machine.

## What the pack path is

OpenGL 2.1 section 4.3.2 defines reading pixels as unpacking in reverse.
Section 3.6.4 says where the i-th group of the j-th row comes *from* for
`glDrawPixels`. Section 4.3.2 says it is *written* to the same place, under
the `GL_PACK_*` modes instead of the `GL_UNPACK_*` ones. Before the
groups are placed, each component goes through table 4.7: `c = (2^N - 1) f`
for every unsigned type and for each bitfield of a packed type.

```mermaid
flowchart LR
    FB["read buffer or<br/>texture level"] --> T["pixel transfer<br/>(glReadPixels only)"]
    T --> L["Conversion to L<br/>ReadPixels: L = R+G+B<br/>GetTexImage: table 6.1, L = R"]
    L --> C["clamp to [0, 1]<br/>table 4.7 per type"]
    C --> P["packed types:<br/>bitfields (tables 3.9-3.11)"]
    P --> S["SWAP_BYTES per element"]
    S --> M["placement: ALIGNMENT, ROW_LENGTH,<br/>SKIP_PIXELS/ROWS,<br/>IMAGE_HEIGHT/SKIP_IMAGES (3D)"]
```

Placement takes four numbers: `n` elements a group, `s` bytes an
element, `l` groups a row (`GL_PACK_ROW_LENGTH` if set, else the width),
and `a`, the alignment. Rows are `k` elements apart (equation 3.13):

```
k = n l              if s >= a
k = (a / s) ceil(s n l / a)   otherwise
```

Because `s` and `a` are powers of two, that is the row's bytes rounded
up to the alignment. The skips move the start by
`SKIP_PIXELS * n + SKIP_ROWS * k` elements. A 3D `glGetTexImage` also
skips `SKIP_IMAGES` images of `IMAGE_HEIGHT` rows. For example, three RGB
byte pixels a row, with the default alignment of 4, with
`ROW_LENGTH = 5`, `SKIP_PIXELS = 2` and `SKIP_ROWS = 1`:

```
bytes  0 ............. 14 15 | 16 ... 21 | 22 23 24 | 25 26 27 | 28 29 30 | 31
       row 0: skipped (15 + 1 pad) | 2 pixels  |  px 0    |  px 1    |  px 2    | pad
                               SKIP_PIXELS
       row length 5 x 3 = 15 bytes, padded to 16; first group at 2*3 + 1*16 = 22
```

Whatever lies between the groups (the skipped pixels, the alignment's
padding) belongs to the program. The new code reads the span the block
reaches, writes the groups into it, and writes it back. The bytes around
the groups keep their values, and the tests fill the buffer with 0xAB to
check that they do.

## Surprise 1: luminance is a sum, except when it isn't

Asked for `GL_LUMINANCE`, OTW's old encoder wrote the red component.
Section 4.3.2 of the 2.1 specification has a step called "Conversion to
L" that comes after the pixel transfer:

> A value L is computed as L = R + G + B ... The single computed L
> component replaces the R, G, and B components in the group.

The final conversion then clamps to [0, 1]. So `glReadPixels` of a mid-grey
pixel (0.5, 0.5, 0.5) as `GL_LUMINANCE` returns 1.0, not 0.5. The 3.0
specification still says the same. It is not a weighted luma: the
specification says nothing about weighting R, G and B.

`glGetTexImage` (section 6.1.4) works differently. It first assigns the
texture's components to R, G, B and A by table 6.1:

| base internal format | R | G | B | A |
|---|---|---|---|---|
| ALPHA | 0 | 0 | 0 | A |
| LUMINANCE | L | 0 | 0 | 1 |
| LUMINANCE_ALPHA | L | 0 | 0 | A |
| INTENSITY | I | 0 | 0 | 1 |
| RGB | R | G | B | 1 |
| RGBA | R | G | B | A |

A luminance texture puts L in red with green and blue zero, so L comes
back as itself whether the readback sums the components or not. OTW
stores a luminance texel as (L, L, L, 1), which is what sampling needs.
Without table 6.1, a sum would have returned 3L. With table 6.1 in place,
`glGetTexImage` reads L as R, which is also what Mesa does. An RGB texture
read back as `GL_LUMINANCE` then gives its red component.

```mermaid
sequenceDiagram
    participant App
    participant GL as OTW opengl32
    App->>GL: glTexImage2D(GL_LUMINANCE8, L = 10)
    Note over GL: stored texel (10, 10, 10, 255)
    App->>GL: glGetTexImage(GL_RGBA, GL_UNSIGNED_BYTE)
    GL-->>App: 10, 0, 0, 255 (table 6.1)
    App->>GL: glGetTexImage(GL_LUMINANCE)
    GL-->>App: 10 (L = R; a sum of the stored texel would be 30)
    App->>GL: glReadPixels(GL_LUMINANCE) of a (0.2, 0.4, 0) pixel
    GL-->>App: 153 = 51 + 102 + 0 (L = R + G + B)
```

## Surprise 2: the unpack side read 8_8_8_8 backwards

Packed types put the first component in the most significant bits.
Types whose names end in `_REV` put it in the least significant bits
(tables 3.9 to 3.11). On a little-endian machine, `GL_RGBA,
GL_UNSIGNED_INT_8_8_8_8` therefore puts the bytes in memory as A, B, G, R.
OTW's unpack path handled `8_8_8_8` and `8_8_8_8_REV` with the same
line: "byte i is component i". That is right for `_REV` and backwards
for the plain type. A texture uploaded as `GL_RGBA,
GL_UNSIGNED_INT_8_8_8_8` came out with red and alpha swapped, and green
and blue swapped too. None of the other packed types (5_6_5, 4_4_4_4,
5_5_5_1, 3_3_2, 10_10_10_2 and their reverses) were known to the unpack
side. It read them as `components x 4` bytes a texel.

Both directions now use one table: each packed type's size and field
widths, and whether it is reversed. Each field's shift is computed from
that entry:

```
shift_i = total - sum(bits[0..=i])   (first component high)
shift_i = sum(bits[0..i])            (_REV: first component low)
```

The same `Packed::field` places a field when packing and extracts it when
unpacking. A round-trip test (upload each format and type with
`glTexImage2D`, read it back with `glGetTexImage` in the same format and
type, compare the bytes) catches either direction going wrong.

The round-trip test turned up one more bug on the unpack side. An
upload as `GL_RGBA_INTEGER` computed its row size as if the format had
one component, because the function that sizes rows did not recognise
the `_INTEGER` names. As a result, an `GL_RGBA32I` texel kept only its
red component. The function that decoded the texels did map
`GL_RGBA_INTEGER` to `GL_RGBA`, but it received only those first 4 bytes.

## Signed types: mirror the unpack, not the 2.1 formula

Table 4.7 in 2.1 converts to a signed type with `c = [(2^b - 1) f - 1] / 2`.
That formula is the inverse of 2.1's unpack rule `f = (2c + 1) / (2^b - 1)`.
OTW's unpack uses the later rule (`f = c / (2^(b-1) - 1)`, which OpenGL
4.2 adopted so that 0 maps to 0). Packing with the 2.1 formula would turn
a `GL_SHORT` of 1000 into 999 on a round trip through a float texture. So
packing uses `round((2^(b-1) - 1) f)`. Through a float texture
(`GL_RGBA32F`) a `GL_SHORT` image, negative values included, comes back
byte for byte.

## Errors

Table 3.8 ties each packed type to the formats with its number of
components. `GL_RGB` with `GL_UNSIGNED_SHORT_4_4_4_4` is
`GL_INVALID_OPERATION`. `GL_BITMAP` is only for index formats
(`GL_INVALID_ENUM` otherwise). An RGBA framebuffer has no colour indices
to read (`GL_INVALID_OPERATION`). `glGetTexImage` refuses
`GL_STENCIL_INDEX` and `GL_COLOR_INDEX` with `GL_INVALID_ENUM`. It refuses
a depth format for a colour texture, and an integer format for a texture
that is not an integer one, with `GL_INVALID_OPERATION`. `glPixelStore`
refuses an alignment other than 1, 2, 4 or 8 and negative counts. In
each case nothing is written.

## What it teaches

- "Reading is drawing in reverse" is how the specification is written,
  and it is the best way to implement it: one table describes the
  formats, types and placement, and both directions use it. Two
  hand-written encoders that are each nearly right drift apart; here the
  unpack side had been wrong about `8_8_8_8` for as long as it existed.
- `GL_LUMINANCE` readback is not luma, and it is not the same for the
  two readback calls. `glReadPixels` sums R, G and B. `glGetTexImage`
  reads the texture's own L, through a table that puts it in R and zeroes
  G and B.
- A round-trip test (upload with a format and type, read back with the
  same ones, compare bytes) checks every format and type in both
  directions with a few lines per case.
