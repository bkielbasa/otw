---
title: "Mipmaps without a quad: helper pixels by re-execution, a geometry stage and BC1 to BC7 in a software Direct3D 11"
date: 2026-12-06
issue: [66]
tags: [graphics, d3d11, testing]
description: "OTW's software Direct3D 11 shaded one pixel at a time, so a pixel shader's ddx and ddy were zero and every texture sampled its top level. Running the shader again for the pixel's quad neighbours gave it derivatives, mip selection and room for block-compressed textures and geometry shaders; 32-bit programs came with stdcall vtables and narrower structures."
---

OTW runs Windows programs on its own kernel, and Direct3D 11 is one of
the APIs it reimplements: a software device that interprets the
program's compiled shaders (DXBC bytecode) and rasterizes on the CPU. It
was enough for Firefox's compositor, which draws textured quads one to
one. Issue #66 asked for the next step: 32-bit programs, the geometry
stage, and block-compressed (BC) mipmapped textures, the way games ship
their textures.

Two of those turned out to depend on one thing the device did not have:
**derivatives**.

## The symptom: every texture sampled its top level

A pixel shader's `tex.Sample(sampler, uv)` doesn't say which mip level
to read. The hardware works it out from how fast `uv` changes across the
screen: if one pixel step moves four texels, the texture is minified 4:1
and level 2 (log2 4) is the one whose texels match the pixels. That rate
of change is `ddx(uv)` and `ddy(uv)`, the same values a shader can ask
for itself with the `ddx`/`ddy` instructions (`deriv_rtx`, `deriv_rty` in
DXBC).

OTW's interpreter ran the pixel shader once per pixel, alone. It had
nothing to difference against, so `ddx` and `ddy` returned 0, the level
of detail was log2(0) = -inf, and every sample came from level 0. A
32x32 texture drawn on a 4x4 quad shimmered instead of reading its 4x4
level; a shader that used `ddx` for its own purposes (edge
antialiasing, normal maps) got zeros.

## How GPUs do it: the 2x2 quad

GPUs never shade a pixel by itself. They shade 2x2 **quads** in
lockstep, and a derivative is a difference between neighbours in the
quad: `ddx(v)` = v(right column) - v(left column), `ddy(v)` = v(bottom
row) - v(top row). Pixels of the quad that the triangle doesn't cover
still run, as **helper pixels** whose outputs are thrown away, so that
an edge pixel has neighbours to difference with.

OTW's rasterizer (shared with its OpenGL) hands out fragments one by
one. Rewriting it to emit quads would have touched the OpenGL side too.
The interpreter, though, can run a shader as many times as it likes.

## The fix: run the neighbours first

When a pixel shader uses derivatives (the decoder flags any `deriv_*`,
`sample`, `sample_b`, `sample_c` or `lod` instruction), each pixel is
shaded three times:

1. Its horizontal neighbour in the quad, `(x ^ 1, y)`, runs in
   **record** mode: every time the program reaches a derivative point
   (a `deriv_*` or an implicit-LOD sample), the value being
   differentiated is appended to a list.
2. Its vertical neighbour, `(x, y ^ 1)`, runs the same way.
3. The pixel itself runs in **use** mode: at the n-th derivative point,
   `ddx` is the difference between its own value and the horizontal
   neighbour's n-th recorded value (sign flipped if the pixel is the
   right-hand one of its pair), `ddy` likewise with the vertical one.

```mermaid
sequenceDiagram
    participant R as rasterizer
    participant D as draw (pipeline.rs)
    participant P as Plane (triangle's attribute plane)
    participant S as pixel shader (DXBC interpreter)
    R->>D: fragment (x, y), interpolated inputs
    D->>P: inputs at (x^1, y)
    P-->>D: neighbour's inputs
    D->>S: run, Record mode
    S-->>D: values at each derivative point [a0, a1, ...]
    D->>P: inputs at (x, y^1)
    D->>S: run, Record mode
    S-->>D: [b0, b1, ...]
    D->>S: run (x, y), Use mode with the two lists
    Note over S: ddx = v - a[n] (sign by x parity)<br/>ddy = v - b[n] (sign by y parity)<br/>sample: lod from ddx, ddy
    S-->>D: colour
```

This matches the quad as long as the three runs reach their derivative
points in the same order, which is what the D3D rules require anyway:
derivatives inside divergent control flow are undefined on hardware too.

The neighbours may lie outside the triangle, exactly like helper
pixels, so their inputs can't come from the rasterizer. They come from a
`Plane` built once per triangle: the three clip-space vertices give the
homogeneous barycentric coordinates of any pixel, which are then
perspective-corrected (or not, for `noperspective` inputs; flat inputs
stay as they are). A unit test pins the plane against the rasterizer:
for every fragment of a perspective triangle, the plane's values at that
pixel equal the rasterizer's to 1e-3.

With derivatives in hand, the sampler gets the standard level of detail:

```
lod = log2(max(|ddx(uv) * size|, |ddy(uv) * size|)) + bias + sampler.MipLODBias
lod = clamp(lod, MinLOD, MaxLOD)
```

then magnification or minification filter by the sign of `lod`, a point
mip filter rounding to the nearest level and a linear one blending the
two around it. Tests drive the real shaders (our HLSL, compiled with
vkd3d): a 16x16 texture on quads of 16, 8, 4 and 2 pixels samples levels
0 to 3, at every pixel of each quad including its edges; a quad of 11
pixels with a trilinear sampler blends levels 0 and 1 by
log2(16/11) = 0.54; `ddx(u)` across a quad 16 pixels wide is 1/16
everywhere.

## Block-compressed textures

BC formats store 4x4 texel blocks: BC1 is two RGB565 endpoints and 2-bit
indices (8 bytes), BC2 and BC3 add 4-bit or interpolated alpha (16
bytes), BC4 and BC5 are one and two interpolated channels, and BC7 has
eight modes with up to three partitions, P-bits and per-mode index
widths. OTW keeps the blocks as the program uploaded them (a texture's
"element" is a block, so pitches, `Map`, `UpdateSubresource` and
`CopySubresourceRegion` work in rows of blocks) and decodes a
subresource once per draw, the first time a shader samples it.

The decoders are checked against an independent one: Pillow's BCn
decoder produced reference texels for BC1 to BC5 and two blocks of every
BC7 mode, and the tests compare them (exact for BC7's integer
arithmetic, within 1 for BC1 to BC5, which Direct3D specifies in floats
and Pillow computes in integers). One difference was not a bug: Pillow
decodes BC4 as grey (v, v, v), Direct3D as red alone (v, 0, 0, 1).

## The geometry stage

A geometry shader takes a whole primitive (`v[vertex][register]`
inputs) and emits vertices with `emit`, ending strips with `cut`. The
interpreter keeps each `emit` as a snapshot of the output registers and
a `cut` as a break; the pipeline turns the strips into triangles, lines
or points by the shader's declared output topology and rasterizes those.
The new sample, D3D11GS, draws one point per quad; the geometry shader
expands each into a 4-vertex strip with texture coordinates 0..1.

## 32-bit programs

A 32-bit program calls the same COM methods through vtables of 4-byte
entries, pushes every argument on the stack and expects the method to
pop it (stdcall). Every D3D11 and DXGI argument is one slot, so each
method needed only its slot count; floats come by value in a slot (the
depth of `ClearDepthStencilView` is slot 3 on x86, XMM3 on x64, S0 on
ARM64). The structures with pointers inside are what changed:

| structure | x64 | x86 |
|---|---|---|
| D3D11_SUBRESOURCE_DATA | 16 bytes | 12 bytes |
| D3D11_INPUT_ELEMENT_DESC | 32 bytes, fields from 8 | 28 bytes, fields from 4 |
| D3D11_MAPPED_SUBRESOURCE | RowPitch at 8 | RowPitch at 4 |
| DXGI_SWAP_CHAIN_DESC | OutputWindow at 48 | OutputWindow at 44 |
| DXGI_ADAPTER_DESC | three SIZE_Ts of 8 | three SIZE_Ts of 4 |

Writing that table turned up a 64-bit bug as well: the swap chain read
its `BufferCount` at offset 44, the padding before x64's `OutputWindow`,
rather than at 40.

## What it teaches

- A derivative is a property of a group of pixels, not of one, and a
  software renderer that shades singly can still get it by recomputing
  the group on demand: three runs per pixel, only for shaders that need
  it, without touching the rasterizer.
- An independent decoder is the cheapest oracle for a format with as
  many corner cases as BC7, but check what it means by a channel before
  calling a difference a bug.
- Laying a structure out for a second pointer size is a good audit of
  the first.

D3D11TRI32 and D3D11GS (64- and 32-bit) are in `binaries/guests`, built
from `scripts/guests/` by `scripts/build-graphics-guests.sh`; each checks
its own frame through a staging copy, and `tests/d3d11_vm.rs` runs them
headless and looks for their colours in the window.
On the bare-metal kernel (QEMU, x86_64) all four start from the Run
dialog and exit with 0. D3D11GS32's window shows six rows of four quads,
one row per format: for BC1, BC2 and BC3 a red 32-pixel quad, then green,
blue and yellow ones of 16, 8 and 4 pixels (levels 0 to 3); BC4's row in
reds that get darker level by level, BC5's in red-green mixes, and BC7's
like BC1's.
