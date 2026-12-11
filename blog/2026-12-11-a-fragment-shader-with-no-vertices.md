---
title: "A fragment shader with no vertices: glDrawPixels and glBitmap under a GLSL program"
date: 2026-12-11
issue: [357]
tags: [opengl, graphics, testing]
description: "With a GLSL program bound, OpenGL shades the fragments of glDrawPixels, glCopyPixels and glBitmap with the program's fragment shader, yet no vertex shader runs for them. OTW now feeds that shader from where the fixed function keeps the pixel's colour and the raster position's coordinates."
---

OTW runs Windows programs on its own kernel, and its `opengl32.dll` draws
OpenGL in software. The [previous post](2026-12-11-a-pixel-rectangle-is-a-draw.md)
made the colours of `glDrawPixels`, `glCopyPixels` and `glBitmap` into
fragments that go through the depth test, blending and the rest. One piece
was left over: those fragments were always coloured by the fixed function,
even with a GLSL program bound.

## The symptom

A program that draws text with `glBitmap` or a sprite with `glDrawPixels`
while its shader is current saw the raw colours. The shader's tint, colour
conversion or `discard` never applied. In OpenGL 2.1, sections 3.6.4, 3.7
and 3.11 say the fragment shader replaces texturing, colour sum and fog for
*every* fragment the GL makes. That includes the fragments of pixel
rectangles and bitmaps.

## What the shader reads when no vertex ran

A draw call runs the vertex shader for each vertex. The vertex shader's
outputs are interpolated, and the fragment shader reads them as its inputs.
A pixel rectangle has no vertices. Its fragments carry:

- the pixel's own colour after the transfer operations, or, for a bitmap,
  the raster colour;
- the texture coordinates captured when `glRasterPos` or `glWindowPos` ran;
- the raster position's depth.

So the fragment shader's `gl_Color` and `gl_TexCoord[n]` must come from
those values, not from the vertex shader's outputs. That holds even when
the program has a vertex shader, because that vertex shader never runs for
these fragments. A user-declared `varying` has no source here, so it reads
zero.

```mermaid
flowchart LR
    subgraph draw["glDrawArrays"]
        V[vertices] --> VS[vertex shader] --> I[interpolated outputs]
    end
    subgraph pix["glDrawPixels / glCopyPixels / glBitmap"]
        P["pixel colour<br/>(or raster colour)"] --> L
        R["raster position:<br/>texcoords, depth"] --> L
        L["fixed-function layout<br/>colour 0..3, texcoord 4..7"]
    end
    I --> FS[fragment shader]
    L --> FS
    FS --> PF["per-fragment operations<br/>(depth, stencil, blend, mask)"]
```

OTW's fragment stage already handled a related case: a program with a
fragment shader but no vertex shader. There, the fixed function transforms
the vertices and leaves their values in its own layout, with the colour in
values 0 to 3, unit 0's coordinates in 4 to 7, and fog at 8. The code that
maps a fragment shader's inputs (`fragment_sources`) reads from that layout
whenever it is given no vertex shader.

The pixel-rectangle fragments were already built in exactly that layout,
for the fixed function. So the fix was small. The fragment-program setup
was split out of `begin_program` into `Context::fragment_program`, and a
new `Context::pixel_program` builds it with no vertex shader. When a
program with a fragment shader is current, `pixel_fragments` hands that
program to the same per-fragment stage a triangle uses.

The rest comes for free:

- `gl_FragCoord` is the pixel centre and the raster depth;
- `discard` drops the fragment;
- `gl_FragDepth` replaces the depth;
- the textures the program samples are taken and given back around the
  rectangle as they are around a draw.

A program without a fragment shader keeps the fixed function.

## Pinning it down

These are three unit tests in `tests_pixel_ops.rs`, with the values worked
out by hand:

| Call | Shader | Input | Expected |
|---|---|---|---|
| `glDrawPixels`, with a pass-through vertex shader | `vec4(gl_Color.g, gl_Color.r, gl_TexCoord[0].s, 1)` | green `0xFF00FF00`; red 128 | red `0xFFFF0000`; green 128 `0xFF008000` |
| `glBitmap` | same | raster colour red, s = 0.5 | `0xFF00FF80` (0.5 × 255 + 0.5 = 128) |
| `glCopyPixels`, raster z = 0.25 | `discard` past x = 3, else `vec4(gl_FragCoord.z, gl_Color.g, 0, 1)` | two green pixels | `0xFF40FF00` at x 2.5, nothing at x 3.5 |

The first test also binds a program with only a vertex shader. The pixel
keeps its colour, because the fixed function still shades it.

## What it teaches

"Shaded by the program" doesn't mean "run through the whole program". A
fragment stage with no vertex stage behind it needs a defined place to read
its built-in inputs from, and the fixed function's own value layout already
was that place. Reusing it turned a new path into a second use of an
existing one.
