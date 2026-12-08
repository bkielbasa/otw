---
title: "The rest of the fixed function: one fragment pipeline for stencil, fog and eight texture units, and derivatives without a 2x2 quad"
date: 2026-12-08
issue: [154, 155]
tags: [opengl, graphics, d3d11, testing, debugging]
description: "OTW's software OpenGL lacked the stencil buffer, fog, glTexGen, the accumulation buffer, texture units past the first, cube maps, 3D and array textures, float and integer texels and multiple render targets. They now share one per-fragment pipeline in GL's order, the Direct3D shader engine samples them all, and shaders get a level of detail from derivatives computed one pixel at a time."
---

OTW runs Windows programs on its own kernel and draws their OpenGL in
software. Until now it covered what the programs we had tried actually
called: OpenGL 1.1 immediate mode with one texture, and GLSL 1.10 to 3.30
compiled to the Direct3D 11 shader interpreter (see *GLSL on a Direct3D
shader interpreter*). Two issues listed what was still missing, and the
list was long:

- **#154**, the old fixed function: `glFog*` (and `gl_Fog` in GLSL),
  `glTexGen*`, the stencil buffer, the accumulation buffer,
  `glLineStipple`, `glPolygonStipple`, `glLogicOp`, `glCopyPixels`,
  `glPixelZoom` and `glPixelTransfer`.
- **#155**, the newer texture and target side: fixed-function texture
  units past unit 0, `glMultiTexCoord`, `glDrawBuffers` (multiple render
  targets), cube maps, `glTexImage3D`, 2D arrays,
  `glCompressedTexImage2D`, float and integer formats, the implicit level
  of detail, `wglShareLists`, sampler objects and queries.

Games and CAD programs written against OpenGL 1.x-2.x use most of these
on their first frame: a stencil for mirrors and shadow volumes, fog for
distance, a second texture unit for lightmaps. A program that asks for a
stencil and gets none does not fail loudly; its reflections simply draw
everywhere.

## One fragment, in GL's order

The OpenGL specification fixes the order of the per-fragment operations,
and several of these features only make sense in it: the stencil test sees
the depth test's result (`glStencilOp` has a separate operation for "depth
failed"), fog is applied after texturing but before the alpha test, the
logic op replaces blending. Before this change OTW's rasterizer had a
short hard-coded path (texture, alpha test, depth, blend). It is now one
function per fragment that runs the stages below, and each draw decides
once, before it starts, which of them it needs:

```mermaid
flowchart LR
    S[line / polygon stipple] --> P{program?}
    P -- GLSL --> SH[fragment shader]
    P -- fixed --> T[texture units 0..7<br/>REPLACE/MODULATE/ADD/<br/>DECAL/BLEND/COMBINE]
    SH --> F[fog]
    T --> F
    F --> A[alpha test]
    A --> ST[stencil test]
    ST --> D[depth test]
    D --> SU[stencil update<br/>sfail / dpfail / dppass]
    SU --> W{writes}
    W -- logic op --> L[op on the stored colour]
    W -- blend --> B[blend]
    W -- MRT --> M[each draw buffer:<br/>bytes or floats]
```

The draw that the earlier VLC work (#161) made fast, a single textured
rectangle with no state beyond a texture, keeps its own fast path: the new
stages are collected in an optional `Extra` that is `None` unless a draw
enables one of them, and the rectangle path is only taken when it is.

Two of the stages needed a decision about where state lives. The stencil
buffer is a byte per pixel next to the depth buffer, in the same top-row
first order, and travels with it when a framebuffer object is bound
(depth-stencil renderbuffers keep their stencil bytes). The accumulation
buffer is four floats a pixel, made on the first `glAccum` and dropped on
a resize.

## Eight texture units through one vertex layout

The fixed-function vertex used to carry a colour and one texture
coordinate. With fog and eight units it carries, after the transform, a
flat array of values that the rasterizer interpolates without knowing
what they mean:

| values | what |
| --- | --- |
| 0..4 | colour |
| 4..8 | unit 0's coordinate, after glTexGen and its texture matrix |
| 8 | fog coordinate (or the eye distance) |
| 9.. | units 1..7, four values each |

A draw that uses neither fog nor a second unit stays at eight values, so
the common case interpolates no more than before. glTexGen runs in the
transform: object-linear against the object coordinates, eye-linear
against the eye coordinates with the plane multiplied by the inverse of
the modelview matrix *at the time `glTexGen` was called* (as the spec
says, which is easy to get wrong), and sphere maps from the reflected eye
vector.

## Derivatives without a 2x2 quad

Mipmapped textures need a level of detail: how many texels one pixel
covers. Hardware gets it from a 2x2 quad of fragments shaded in lockstep,
subtracting neighbours. OTW's interpreter shades one fragment at a time,
and the Direct3D side had already solved this for `deriv_rtx`/`deriv_rty`
by evaluating the attribute planes at the pixel's right and lower
neighbours. That code moved from the Direct3D pipeline into the shared
rasterizer, and OpenGL now uses it three ways:

```mermaid
sequenceDiagram
    participant R as rasterizer
    participant I as shader interpreter
    participant T as texture
    R->>I: fragment (x, y): inputs from the planes
    I->>I: run, recording what dFdx/dFdy/texture need
    R->>I: inputs at (x+1, y) and (x, y+1)
    I->>I: rerun the recorded part for each neighbour
    I->>T: sample(uv, ddx = uv(x+1) - uv, ddy = uv(y+1) - uv)
    T->>T: level = log2(max(|ddx|, |ddy|) * size)
```

- GLSL's `dFdx`, `dFdy` and `fwidth` compile to `deriv_rtx`/`deriv_rty`.
- `texture()` in a fragment shader, on a texture whose filter needs
  mipmaps, samples with the gradient, so the same code path picks the
  level as Direct3D's `sample` does.
- The fixed function takes the texture coordinate's plane directly and
  needs no shader rerun at all.

A shader whose textures are not mipmapped and that has no derivative op
skips the neighbour runs entirely: the cost is only paid where the level
matters.

## Textures of every shape, one sampler

Cube maps, 3D textures, 1D and 2D arrays and rectangle textures are
stored the same way: levels of layers of rows (bottom row first, as
`glTexImage` hands them in), a cube map being six layers. The sampler
picks the face of a cube from the direction's major axis with the same
function Direct3D's `TextureCube` uses, and the shared shader engine
needed only to know the new sampler kinds (`sampler3D`, `sampler2DArray`,
`isampler2D`, ...) to emit its usual `sample`, `ld` and `resinfo`
instructions.

Float formats keep a second copy of their texels as `[f32; 4]`, so a
shader reading `GL_RGBA32F` sees 2.0 and not 1.0. Integer formats were the
subtle one: `texelFetch` on an `isampler2D` must return the integer, but
the interpreter's registers are 32-bit cells that are read as float or as
int by the instruction that uses them. The texel's integers are therefore
stored as `f32::from_bits(n)`: a `ld` moves the bits untouched, and the
codegen gives the result an `ivec4` type, so `float(v.r)` emits a real
int-to-float conversion. Compressed uploads (DXT1/3/5, RGTC) are decoded
once at upload by the BC decoder the Direct3D side already had.

Sampler objects (`glBindSampler`) override a texture's filters and wraps
per unit without touching the texture, which matters for programs that
sample one texture two ways in one frame.

## Multiple render targets

A framebuffer object may now have up to eight colour attachments, routed
by `glDrawBuffers`. The fragment shader's outputs (`layout(location = n)
out`, or `gl_FragData[n]`) go to the attachment the draw buffer names,
`gl_FragColor` goes to all of them, a draw buffer of `GL_NONE` discards
its output. The attachments are taken out of the context with the colour
buffer at the start of a draw and written back at its end, so the draw
still runs without the process lock (#161). An attachment may be a layer:
a cube face, a 3D slice or an array layer, which is how programs render
environment maps.

## Shared contexts and queries

`wglShareLists` and `wglCreateContextAttribsARB`'s share argument put
contexts in a share group. Only one context of a process is current per
thread at a time in the programs we have seen, so the shared objects
(textures, buffers, programs, display lists) live in whichever member ran
last, and move to the next member when it is made current. The test makes
a texture in a second, shared context and samples it in the first.

Occlusion queries count the fragments that pass the depth and stencil
tests; conditional rendering skips a draw whose query counted none.

## How it is tested

Each feature has unit tests that build a small context, draw a quad and
read pixels (`tests_fixed.rs`, `tests_textures.rs`): stencil masking and
every operation including wrap and the separate back-face state, linear
and exponential fog by depth and by fog coordinate, `gl_Fog` in a shader,
the three glTexGen modes, the accumulation buffer, both stipples, logic
ops, zoomed and scaled `glCopyPixels`, two units modulating, the combiner,
cube maps by direction, 3D and array textures, float and integer texels,
DXT1, mip levels picked by screen size in the fixed function and in a
shader, `textureLod`, sampler objects, two render targets, a cube face as
a target, queries and conditional rendering.

Two test programs, written in C and built 32- and 64-bit, run the same
features as Windows programs: `GLFIX.EXE` draws stencil, fog (by distance
and by coordinate), glTexGen, the accumulation buffer, two units, both
stipples, an XOR and `glCopyPixels` in one frame, and `GL33.EXE` gained a
row of squares for two render targets, a cube map, 3D, array, float and
integer textures, a shared context's texture, conditional rendering and a
sampler object's mip level. Each reads its own frame back with
`glReadPixels` and exits with the number of pixels that were wrong.
`tests/opengl_vm.rs` runs all four headless. On OTW's bare-metal kernel in
a QEMU test VM, started one after another from the Run box, the serial log
shows `GLFIX.EXE exited with 0`, `GLFIX32.EXE exited with 0`,
`GL33.EXE exited with 0` and `GL3332.EXE exited with 0` (and the older
`GLSL2.EXE` and `GLTRI.EXE` still exit with 0). In the screenshot GLFIX's
window shows, bottom row first: the blue stencilled half square, the pink
fogged square and the purple one fogged by coordinate, the red/blue square
split by glTexGen; then the purple accumulated square, the light blue
two-unit square, a dashed line and a checkerboard; then the green XOR
square and the small red block beside its dark red, doubled copy. GL33's
shows its earlier red/green framebuffer texture and blue instances, and
on the right two rows of squares: yellow and cyan (the two render
targets), red and magenta (the cube map), blue (the 3D slice), green (the
array layer), brown (the float texel, (2, 1, 0.5) quartered), dark red
(integer 200), magenta (the shared context's texture) and red (the draw
the conditional render skipped left it red).

## What the first runs found

The first run of the new unit tests failed five of them (two because of
the tests' own arithmetic), and the test programs found two more problems
the unit tests had not:

- **A fast path that knew only 2D.** The video work (#161) added an
  *affine* path: a fragment program that only mixes texels by constants
  is turned into linear forms and shaded in integers, two texture
  coordinates a sample, always the base level. A `sampler3D` read the
  first slice, a `sampler2DArray` the first layer, and a mipmapped
  texture never left level 0. The affine path is now only taken when
  every texture the program reads is a plain 2D one, no sampler object is
  bound, and no level of detail is needed.
- **dFdy upside down.** The neighbour below a pixel in the rasterizer is
  one *lower* in GL's window coordinates, where y grows upwards: the
  first `dFdy(gl_FragCoord.y)` came out as -1. The vertical difference is
  now negated for GL (Direct3D's screen y grows downwards, as the
  rasterizer's).
- **A sampler object's filter, decided too late.** GL33's last check
  failed (its exit code, turned into a bit mask of failed checks for one
  run, was `1 << 18`: the 18th check). Whether a draw computes
  derivatives was decided from each texture's own filter, `GL_NEAREST`,
  before the sampler object's `GL_NEAREST_MIPMAP_NEAREST` was applied.
- **One argument too many.** `GL3332.EXE`, the 32-bit build, then died
  with an access violation at `0x0000000a`, right after `SwapBuffers`.
  The API trace showed every call's stack pointer, and it moved by four
  bytes at one call:

  ```
  glBeginConditionalRender esp=0x001ffe30
  ...
  glEndConditionalRender   esp=0x001ffe38
  glBindTexture            esp=0x001ffe34   (was 0x001ffe30 before)
  ```

  `glEndConditionalRender` takes no arguments, but OTW's table of
  signatures listed it with one; with `__stdcall` the callee pops its
  arguments, so OTW popped four bytes the caller never pushed and the
  function returned through a stack slot one off. `glPopDebugGroup` and
  `glReleaseShaderCompiler` had the same mistake, unnoticed so far
  because no 32-bit program had called them. A 64-bit program never sees
  it: the first four arguments go in registers and the caller cleans up.

```mermaid
sequenceDiagram
    participant G as GL3332.EXE (32-bit)
    participant O as OTW opengl32
    Note over G: esp = 0x1ffe3c
    G->>O: call glEndConditionalRender (pushes only the return address)
    O-->>G: ret 4 (pops the return address and 4 bytes more)
    Note over G: esp = 0x1ffe40: every local is one slot off
    G->>G: draw() returns through a wrong slot
    Note over G: eip = 0x0000000a, access violation
```

## What it teaches

- **The per-fragment order is the feature.** Most of #154 is small once
  the stages run in the spec's order; the stencil's depth-fail operation
  and fog-before-alpha are wrong in any other order.
- **One fragment at a time can still have derivatives**: the planes give
  the neighbours' inputs exactly, which is cheaper than shading quads when
  most shaders never ask.
- **Untyped registers make integers cheap**: storing integer texels as
  their bit patterns let the float-oriented interpreter carry them with no
  new instruction.
- **A fast path is a promise about its inputs.** The affine path was right
  for every program it had seen; new texture kinds broke its unstated
  assumption (2D, base level). The check now names what it assumes.
- **A 32-bit stdcall table needs every count right**, including zero: a
  wrong count is silent until the caller returns, and a trace of the stack
  pointer at each call finds it in one read.
