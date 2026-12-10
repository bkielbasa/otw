---
title: "Short of the far vertex: GradientFill's arithmetic, read back from Windows' own hashes"
date: 2026-12-10
issue: [267]
tags: [gdi, graphics, testing]
description: "GradientFill looks like a function with one obvious answer. On Windows it truncates rather than rounds, never reaches the far vertex's colour, follows triangle edges from right to left, dithers 16-bit targets with a 4x4 Bayer matrix and writes alpha into some 32-bit bitmaps and not others. OTW reproduces Wine's dib.c drawing and checks the SHA-1 of the result against the hashes recorded on Windows."
---

`GradientFill` (MSIMG32, which forwards it to GDI32's `GdiGradientFill`)
shades rectangles and triangles between coloured vertices. Programs use it
for toolbar, caption and button backgrounds, and themed controls fill
whole windows with it. OTW did not have it at all (#267): the call failed
and those backgrounds stayed whatever was under them.

The interface is small:

```c
typedef struct { LONG x, y; COLOR16 Red, Green, Blue, Alpha; } TRIVERTEX;
BOOL GradientFill(HDC, TRIVERTEX *v, ULONG nv, void *mesh, ULONG nmesh, ULONG mode);
/* mode: GRADIENT_FILL_RECT_H, GRADIENT_FILL_RECT_V, GRADIENT_FILL_TRIANGLE */
```

and the documentation says what a gradient is, not which pixels it covers
or which value each gets. A linear blend has many reasonable
implementations, and they differ by one in a channel here and a column
there. Those differences show: a theme that draws a gradient next to a
bitmap of the same gradient gets a seam.

## Where the exact answer is

Wine's conformance tests run on real Windows, and
`dlls/gdi32/tests/dib.c` draws into a 512x512 DIB of each format, then
compares a SHA-1 of the bits with a hash recorded on Windows. Before each
drawing it fills the bits with `0xCC` bytes. For gradients it draws two
horizontal rectangles, moves the vertices 250 down and draws them as
vertical ones, and hashes; then seven triangles, moved 100 down, seven
more, and hashes again. Wine's DIB engine
(`dlls/win32u/dibdrv/primitives.c`) passes those comparisons for the 32-,
24- and 16-bit formats. For 8 bits and fewer the comparison is marked
`todo_wine`: "Wine's 8-bit dithering isn't identical to Windows".

So the arithmetic is Wine's, and the proof that it is Windows' is a hash.
OTW's tests do what dib.c does, with the same vertices, and compare the
SHA-1 of the result with Windows':

```mermaid
flowchart LR
    V["dib.c's vertices<br/>and meshes"] --> G["OTW GdiGradientFill<br/>(512x512 section of 0xCC)"]
    G --> H["SHA-1 of the bits"]
    W["hash recorded on Windows<br/>(sha1_graphics_a8r8g8b8 ...)"] --> C{"equal?"}
    H --> C
```

A hash cannot be nearly right. Matching it means every one of 262,144
pixels, alpha byte included, is what Windows wrote. The first run of
OTW's implementation printed eight hashes, two pictures in four formats,
and every one was in dib.c, at the same two consecutive places in the
right format's list (`sha1_graphics_a8r8g8b8[57]` and `[58]`, the same
entries of the bitfields and 24-bit lists, `sha1_graphics_r5g5b5[56]` and
`[57]`):

| format | rectangles | triangles |
|---|---|---|
| a8r8g8b8 (BI_RGB) | `e462052a...` | `a27917d4...` |
| a8r8g8b8, BI_BITFIELDS | `0cda6b32...` | `b2c8e1eb...` |
| 24 bits | `354b9200...` | `8dc9cb7d...` |
| r5g5b5 | `295ec165...` | `d98b0561...` |

## What the hashes pin down

**Truncation, not rounding.** A channel is 16 bits; a pixel's is 8. Each
pixel of a horizontal rectangle is, per channel,

```c
(c0 * (len - pos) + c1 * pos) / len / 256      /* unsigned 32-bit */
```

with `pos` its column from the left vertex and `len` the width. Dividing by
256 drops the low byte: a vertex with `Red = 0x80FF` is red 0x80, and
`0x00FF` is 0. Only the high byte of a constant colour counts.

**Up to the far vertex, not onto it.** The rectangle spans from the left
vertex's x up to, not including, the right one's, as a `RECT` does, so
`pos` runs from 0 to `len - 1` and the last column never reaches the right
vertex's colour. Red 255 to 0 over four columns is 255, 191, 127, 63:

| column | 0 | 1 | 2 | 3 | 4 |
|---|---|---|---|---|---|
| `0xFF00 * (4 - x) / 4 / 256` | 255 | 191 | 127 | 63 | (not drawn) |

**Vertices are sorted first.** For `GRADIENT_FILL_RECT_H` the two vertices
are put in x order (their colours go with them) and the rectangle covers
the rows between their two y; for `RECT_V` the other way round. A mesh
entry may name its corners either way.

**Triangles follow their edges from right to left.** The three vertices
are sorted by y. Each row from the top vertex's y up to (not including)
the bottom one's runs between the long edge and one of the short ones.
Wine's `edge_coord` computes an edge's x with an integer division that
truncates toward zero, and it always starts from the edge's right end
("to get correct rounding"): starting from the left end truncates the
other way and moves a pixel at one side of the triangle. The colour is the
barycentric mix, in 64-bit integers:

```c
(c0 * l1 + c1 * l2 + c2 * (det - l1 - l2)) / det / 256
```

where `det` is twice the triangle's signed area. For red at (0, 0), green
at (4, 0) and blue at (0, 4):

```
        x=0      x=1      x=2      x=3
y=0   FF0000   BF3F00   7F7F00   3FBF00     4 pixels, x=4 left out
y=1   BF003F   7F3F3F   3F7F3F              3
y=2   7F007F   3F3F7F                       2
y=3   3F00BF                                1     (y=4 left out)
```

**A triangle with no area fails, if it has rows.** `det` of zero makes
the fill fail, but only when there is something to draw: Wine's
`test_GdiGradientFill` shows Windows accepts the triangle `{1, 1, 1}` (all
three corners one vertex, no rows) and refuses `{0, 1, 1}` (two distinct
points, rows between them), without setting an error. The other triangles
of the call are still drawn.

**Alpha, sometimes.** Into a 32-bit `BI_RGB` DIB the `Alpha` channel is
interpolated like the colours and written to the fourth byte. Into a
32-bit DIB made with `BI_BITFIELDS`, even with the standard masks, it is
not: the alpha byte is 0 ("Windows bug: no alpha on a8r8g8b8 created with
bitfields", Wine's comment; the two formats have different hashes for the
same drawing). Since #264 OTW's 32-bit surfaces keep their alpha byte, so
the gradient can write it.

**Dithering below 24 bits.** A 16-bit target gets 5 bits a channel from
the 16-bit value divided by 128, plus a 4x4 Bayer threshold (0 to 15),
divided by 16:

```mermaid
flowchart LR
    C["16-bit channel"] -->|"/ 128"| S["0..511"]
    S -->|"+ bayer_4x4[y % 4][x % 4]"| T["0..526"]
    T -->|"/ 16, at most 31"| F["5-bit channel"]
```

A flat red of `0x8400` (264 after the division) is 16 where the threshold
is under 8 and 17 elsewhere: the checkerboard that makes 16.5 out of
whole numbers. Paletted targets get each channel as 0, 127 or 254 by a
16x16 Bayer matrix, then the palette's nearest entry; a monochrome bitmap
is the nearest of black and white.

**Errors.** Not a DC, no vertices, no mesh, or a mode past
`GRADIENT_FILL_TRIANGLE` fail with `ERROR_INVALID_PARAMETER`; a mesh index
past the vertices fails without touching the last error. The vertices go
through the DC's mapping mode and transform, and the pixels are clipped to
its clip region; clipping does not move the gradient, since each pixel's
value depends only on where it is.

## In OTW

The arithmetic is a module of its own (`src/win32/gradient.rs`): sorting
the vertices, the rectangle or triangle's pixels inside a clip region, and
each pixel's value in one of three forms (8 bits a channel with alpha,
dithered 5-5-5, dithered palette levels). `GdiGradientFill` in GDI32
checks its arguments as Windows does, moves the vertices through the DC,
picks the form from the destination (a DIB section's own depth and masks,
else 8 bits a channel), and puts the pixels into the surface; MSIMG32's
`GradientFill` calls it.

The tests check dib.c's two pictures against Windows' hashes through the
whole GDI path (a DIB section in guest memory, `GdiGradientFill`, the bits
read back) for 32 bits with alpha, with bitfields, as a8b8g8r8 and as
r10g10b10, for 24 bits and for 16-bit r5g5b5. The 16-bit one needed #269,
which landed the same day: a 16-bit `BI_RGB` pixel's unused top bit is set
in `0xCC` bytes, Windows leaves it alone in pixels it does not draw, and
OTW's section round trip used to drop it.

Two formats show the limit of that round trip. In r6g6b6 (32 bits) and
r4g4b4 (16 bits) the rectangles match through GDI and the triangles do
not, while the same arithmetic written straight into a buffer gives
Windows' hash for both. With 6 or 4 bits a channel, some triangle pixels
land on exactly the colour the `0xCC` bytes already decode to; OTW's round
trip takes "same colour as before" to mean "not drawn" and keeps the old
bits outside the masks, where Windows writes the pixel whole (#321). The
hash notices even a few such pixels in a quarter of a million.

GDIBLT, the GDI test program, checks the same rules from a real 32- and
64-bit program.

## What it teaches

"Interpolate between two colours" has a dozen correct answers, and only
one is Windows'. A recorded hash of the real system's output is the most
exact specification there is: it does not explain anything, but once a
reimplementation reproduces it, the explanation (truncate, stop short,
walk edges from the right, dither by Bayer) is known to be complete. And
the test that fills every byte with `0xCC` first again says more than it
seems to: it is what makes the hash see which bytes GDI leaves alone.
