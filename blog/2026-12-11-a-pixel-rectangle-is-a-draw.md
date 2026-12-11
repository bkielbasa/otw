---
title: "A pixel rectangle is a draw: glDrawPixels and glBitmap through the depth test, and depth read from the framebuffer it was asked of"
date: 2026-12-11
issue: [342, 343, 344]
tags: [opengl, graphics, testing]
description: "OTW's glDrawPixels, glCopyPixels and glBitmap wrote colours straight into the framebuffer, past the depth test, blending and the colour mask. Making them fragments fixed that; depth and stencil reads now come from the read framebuffer; and compressed sub-images got the block rules S3TC sets."
---

OTW runs Windows programs on its own kernel, and its `opengl32.dll` draws
OpenGL in software. The previous post made `glDrawPixels` of *depth* build
fragments that go through the per-fragment operations. That left the
colour path, which is the common one, as the odd one out. This post covers
three follow-ups to that work.

## The symptom: text that showed through walls

`glBitmap` draws the glyphs that `wglUseFontBitmaps` makes, and old
programs use it to label things in a 3D scene. `glDrawPixels` of colour
draws sprites and HUD images. In OTW both wrote the colour straight into
the colour buffer. Only the scissor applied. The depth test, blending,
the alpha and stencil tests, the colour mask, texturing, fog and the
extra draw buffers were all skipped. So a label behind a wall was drawn
over the wall, a half-transparent sprite replaced what was under it
instead of blending, and a `glColorMask(GL_FALSE, ...)` pass still
painted.

OpenGL 2.1 is clear about this. Section 3.6.4 says each pixel of a
`glDrawPixels` rectangle becomes a fragment. Section 3.7 says each set bit
of a bitmap does too. Those fragments get the raster position's z and
texture coordinates, and go through chapter 4 like a triangle's
fragments. `glCopyPixels` (section 4.3.3) is a read followed by such a
draw.

```mermaid
flowchart LR
    subgraph before["before (#342)"]
        A1["glDrawPixels / glBitmap"] --> S1["scissor"] --> C1[("colour buffer")]
    end
    subgraph after["after"]
        A2["glDrawPixels / glCopyPixels / glBitmap"] --> F["fragment:<br/>pixel colour (or raster colour),<br/>raster z, raster texcoords"]
        F --> T["Target: scissor, texturing, fog,<br/>alpha, stencil, depth tests,<br/>blending, colour mask, draw buffers,<br/>every sample"]
        T --> C2[("colour, depth, stencil")]
    end
```

## The fix

The depth path already had `Context::pixel_fragments`, which hands
fragments to the same `Target` a triangle uses. It now takes a colour per
fragment, so colour rectangles pass their pixels' colours (after the
pixel transfer) and bitmaps pass the raster colour.

The unit tests compute their results by hand. Red at alpha 128/255 is
drawn over blue with `GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA`:

| channel | computation | byte |
|---|---|---|
| R | 0.502 x 1 + 0.498 x 0 | 128 |
| B | 0.502 x 0 + 0.498 x 1 | 127 |
| A | 0.502 x 0.502 + 0.498 x 1 = 0.750 | 191 |

The test expects 0xBF80007F. The first guess was 0x80 for blue, because
it treated alpha 0x80 as exactly one half. The test caught that.

A bitmap at raster depth 0.5 behind a stored depth of 0.25 is hidden. The
next one, after the advance, lands on depth 1.0, so it is drawn and its
depth written.

One more detail changed. The old code put a rectangle's first pixel at
`floor(x)`. Section 3.6.4 says a pixel rectangle covers the window
pixels whose **centres** fall in its span. From a raster x of 0.7, the
first pixel's span [0.7, 1.7) holds the centre 1.5, so the first pixel
is window pixel 1, not 0. Bitmaps keep `floor`, because section 3.7
defines them that way.

## Depth from the framebuffer it was asked of (#343)

`glReadPixels`, `glCopyPixels` and `glCopyTexImage` read from the *read*
framebuffer. OTW read colour that way, but read depth and stencil from the
buffers being drawn into. With a framebuffer object bound for drawing and
the window for reading, a copy of depth copied the object onto itself.

`Context::read_depth_stencil` now looks the value up where it lives:

```mermaid
flowchart TD
    Q["read_depth_stencil(x, y)"] --> S{"read == draw?"}
    S -->|yes| D[("the context's buffers<br/>(rows from the top)")]
    S -->|"no, read = 0"| W[("the window's kept depth<br/>and stencil")]
    S -->|"no, an object"| O{"attachment"}
    O -->|renderbuffer| R[("its depth and stencil,<br/>rows from the top")]
    O -->|texture| T[("its depth values or float level,<br/>its stencil plane, bottom row first")]
```

The two orders in that diagram are a real trap. The context and
renderbuffers keep rows from the top, the way the screen is laid out.
Textures keep OpenGL's order, bottom row first. Each branch converts the
window y in its own way.

One existing test had relied on the old behaviour. It bound a
framebuffer object for drawing only and then copied stencil "within" it,
while the read framebuffer was still the window. A program would bind
both with `glBindFramebuffer(GL_FRAMEBUFFER, ...)`. The test now does
the same.

## Compressed sub-images (#344)

S3TC, RGTC and BPTC store 4 x 4 blocks, so a sub-image has to line up
with them. `glCompressedTexSubImage*` now checks, in this order:

- `imageSize` must be the size of the blocks given
  (`GL_INVALID_VALUE`), for whole images too.
- The region must lie inside the level (`GL_INVALID_VALUE`).
- The format must be the level's own (`GL_INVALID_OPERATION`).
- The offsets must be multiples of 4, and the size must be a multiple of
  4 unless it reaches the level's edge (`GL_INVALID_OPERATION`).

On a 10 x 6 level, a 2 x 2 sub-image at (8, 4) is allowed, because it
ends at the edge. A 3 x 4 one at (0, 0) is not.

`glCompressedTexSubImage1D` and `glCompressedTexSubImage3D` were added.
A 3D sub-image patches the kept blocks of each layer it covers, so
`glGetCompressedTexImage` of a 2D array gives back exactly the bytes that
were put in.

## What it teaches

A fast path that skips the general one is only correct while nothing
else in the general path matters. Writing pixels straight into the
framebuffer was right for the first program that used `glDrawPixels`,
with no depth test and no blending. It stopped being right once programs
used either. Routing everything through one per-fragment stage removes
that whole class of bug.
