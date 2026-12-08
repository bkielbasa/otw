---
title: "A click that selected nothing: OpenGL's selection and feedback modes, and a sample number read as a mip level"
date: 2026-12-08
issue: [174, 175]
tags: [opengl, graphics, testing]
description: "CAD programs pick with glRenderMode(GL_SELECT): OTW returned zero hits, so every click missed. Selection and feedback now clip, cull and record what reaches the view as the GL 1.x specification lays it out; the same round gave glPixelMap its tables and found texelFetch on a multisample texture reading a mip level that did not exist."
---

OTW runs Windows programs on its own kernel and draws their OpenGL in
software. Two issues collected what OpenGL 1.x and 3.x features were still
accepted and then ignored:

- **#174**: `glRenderMode(GL_SELECT)` with `glSelectBuffer` and the name
  stack, and `GL_FEEDBACK` with `glFeedbackBuffer`. `glRenderMode`
  returned 0, so it said "no hits" to every pick.
- **#175**: `glPixelMap` (accepted, the tables thrown away),
  `glCopyTexSubImage3D` (no effect) and multisample textures
  (`glTexImage2DMultisample`, `sampler2DMS`: no effect).

The first is the one a user notices. A modelling or CAD program written
for OpenGL 1.x does not find out what is under the mouse by ray casting
its own scene: it asks OpenGL. It draws the scene a second time, with a
projection narrowed to a few pixels around the cursor, in selection
mode, and reads back which named objects would have been drawn. With
zero hits every click lands on empty space.

## How picking works

Selection mode draws nothing. Each primitive goes through the vertex
stage, clipping and culling as usual; if anything of it is left, it
sets a *hit flag* and widens the hit's depth range to the window depths
of what survived clipping. The program brackets its objects with a stack
of 32-bit *names*. When the name stack changes, or when `glRenderMode`
leaves selection, a pending hit becomes a *hit record* in the program's
buffer: the number of names, the minimum and maximum depth scaled to
0..2³²-1, then the names from the bottom of the stack. `glRenderMode`
returns the number of records, or -1 if they did not fit.

```mermaid
sequenceDiagram
    participant P as Program
    participant GL as OTW OpenGL
    participant B as select buffer
    P->>GL: glSelectBuffer(64, buf); glRenderMode(GL_SELECT)
    P->>GL: gluPickMatrix(x, y, 4, 4, viewport); glOrtho(...)
    P->>GL: glInitNames(); glPushName(0)
    P->>GL: glLoadName(1); draw square 1
    Note over GL: clipped to the pick region:<br/>something left, hit flag set,<br/>depth range 0.5..0.5
    P->>GL: glLoadName(2)
    GL->>B: record: 1 name, 0x7FFFFFFF, 0x7FFFFFFF, [1]
    P->>GL: draw square 2 (outside the region)
    Note over GL: clipped away: no hit
    P->>GL: glLoadName(3); draw square 3 behind
    P->>GL: glRenderMode(GL_RENDER)
    GL->>B: record: 1 name, 0xBFFFFFFF, 0xBFFFFFFF, [3]
    GL-->>P: 2 (hit records)
```

Three details decide whether a real program gets the right object:

- **Depths come from what is left after clipping.** A long line that
  starts behind the camera and crosses the pick region must report the
  depth where it enters the region, not the depth of its far end. OTW
  now clips each polygon (Sutherland-Hodgman against the six planes
  -w ≤ x, y, z ≤ w) and each line (parametric clipping) in clip space,
  and takes the depths of the clipped vertices. A unit test draws a
  line from depth 0.25 to 0.75 of which only the half from 0.5 on is in
  the view, and expects 0.5..0.75.
- **Records are written late.** Nothing is recorded per primitive; the
  record for a name is written when the *next* name stack command comes,
  so a `glPushName` with no hit since the last record writes nothing.
  `glLoadName` on an empty stack is `GL_INVALID_OPERATION`; past 64 names
  `glPushName` is `GL_STACK_OVERFLOW`. The name commands go into display
  lists (picking code often calls the same lists the frame draws), while
  `glRenderMode`, `glSelectBuffer` and `glFeedbackBuffer` run at once.
- **Culled polygons are not hits**, and a valid `glRasterPos` is one
  (programs pick text labels that way).

The narrowed projection is `gluPickMatrix`, and OTW's `glu32.dll` did not
have it at all: a program importing it would not have loaded. It is a
translation and a scale that make a `dx` x `dy` region around the cursor
fill the clip volume, multiplied onto the projection before the
program's own `glOrtho` or `gluPerspective`.

## Feedback

Feedback mode also draws nothing; it returns the primitives themselves,
clipped, in window coordinates, as floats in the program's buffer. Each
starts with a token: `GL_POINT_TOKEN`, `GL_LINE_TOKEN` or
`GL_LINE_RESET_TOKEN` (the first segment after the line stipple starts
over: each segment of `GL_LINES`, the first of a strip),
`GL_POLYGON_TOKEN` followed by the vertex count, and for pixel
rectangles `GL_BITMAP_TOKEN`, `GL_DRAW_PIXEL_TOKEN` or
`GL_COPY_PIXEL_TOKEN` with the raster position. `glPassThrough(v)` puts
a `GL_PASS_THROUGH_TOKEN` and `v` in the stream, which programs use as
markers. What a vertex carries is the buffer's type:

| type | values per vertex |
|---|---|
| `GL_2D` | x, y |
| `GL_3D` | x, y, z |
| `GL_3D_COLOR` | x, y, z, r, g, b, a |
| `GL_3D_COLOR_TEXTURE` | x, y, z, r, g, b, a, s, t, r, q |
| `GL_4D_COLOR_TEXTURE` | x, y, z, w, r, g, b, a, s, t, r, q |

x and y are window coordinates, z the depth after `glDepthRange`, w the
clip-space w. OTW's rasterizer cuts quads and polygons into triangles;
feedback does not use those: it rebuilds the primitives from the
`glBegin` mode so that a quad comes back as one polygon of four vertices
(and a triangle clipped at one edge as one polygon of four), and a quad
drawn with `glPolygonMode(GL_LINE)` as four edges, not five with the
diagonal.

Both modes hook in at one place: the function that takes a draw's
transformed vertices and starts rasterizing them. In `GL_SELECT` or
`GL_FEEDBACK` it hands them to the picking code and returns before the
framebuffer is touched, so immediate mode, vertex arrays, display lists,
GLU quadrics and GLSL programs all select and feed back alike. `glClear`,
`glAccum`, `glDrawPixels`, `glCopyPixels` and `glBitmap` draw nothing in
those modes either (a bitmap still moves the raster position).

## Pixel maps

`glPixelMap` loads ten lookup tables that pixel rectangles go through.
With `glPixelTransfer(GL_MAP_COLOR, GL_TRUE)` each colour component,
after scale and bias, is replaced by `map[round(c × (size - 1))]` of its
`R_TO_R`... table, in `glDrawPixels`, `glCopyPixels` and `glReadPixels`.
`GL_COLOR_INDEX` pixels (which OTW did not draw at all) are shifted,
offset and looked up in `I_TO_R`, `I_TO_G`, `I_TO_B` and `I_TO_A`, and
`GL_STENCIL_INDEX` pixels (also new: drawn into and read from the stencil
buffer) go through `S_TO_S` with `GL_MAP_STENCIL`. `glPixelMapuiv` and
`usv` give colour entries as fractions of 2³²-1 and 65535; index tables
must be a power of two long, because an index is wrapped with
`index & (size - 1)`.

## A sample number read as a mip level

Multisample textures came next. OTW's rasterizer samples each pixel once
at its centre, so a multisample texture keeps one sample a texel and
reports the sample count it was given; resolving it with
`glBlitFramebuffer` is then a copy. That much was storage. Reading how
the GLSL compiler would treat a shader that fetches from one, before
writing the test, showed it would read black:

```glsl
uniform sampler2DMS ms;
void main() { o = texelFetch(ms, ivec2(4, 4), 3); }
```

For an ordinary sampler `texelFetch`'s third argument is the mip level;
for `sampler2DMS` it is the sample. OTW's GLSL compiler treated every
sampler type it did not know specially as a `sampler2D`, so sample 3
became "level 3" of a texture with one level, and an out-of-range fetch
returns zero. The compiler now has multisample sampler kinds: their
`texelFetch` reads level 0 whatever the sample, `textureSize(ms)` takes
no level argument (it was a "no coordinates" compile error), and the
uniform reports `GL_SAMPLER_2D_MULTISAMPLE` to `glGetActiveUniform`.

```mermaid
flowchart LR
    A["texelFetch(ms, p, 3)"] --> B{sampler kind}
    B -- "before: D2 (fallback)" --> C["LD at level 3"] --> D["no level 3: 0,0,0,0"]
    B -- "now: Ms" --> E["LD at level 0"] --> F["the texel drawn"]
```

`glCopyTexSubImage3D` reads the read framebuffer into one slice of a 3D
texture or one layer of an array, as a sub-image upload at z. Writing it
showed that `glCopyTexImage2D` and `glCopyTexSubImage2D` had always
written into the `GL_TEXTURE_2D` binding whatever their target: a copy
into a cube map's face (how programs render dynamic environment maps on
old hardware) replaced the 2D texture bound beside it. They now go to
the target named.

## Testing

Each behaviour has a unit test of OTW's OpenGL alone (`tests_select.rs`
for #174, `tests_textures.rs` for #175: 30 new tests). Two test programs,
built 64- and 32-bit, exercise them as Windows programs and check their
own output: `GLPICK.EXE` picks three squares under `gluPickMatrix`
(expecting names 1 and 3 at depths 0.5 and 0.75), reads a triangle and a
`glPassThrough` back through `GL_3D_COLOR` feedback, and draws blue
through an inverted red map (magenta), colour index 1 through the index
maps (orange) and stencil index 1 mapped to 5, which a stencil test then
lets green through; `GL33.EXE` gained a row for `glCopyTexSubImage3D`
into a slice and a layer, and a multisample texture fetched by sample 3
and resolved. The two bugs above were found by reading the code each
feature touched, not by a failing test; the tests now pin them.
`tests/opengl_vm.rs` runs both programs headless, and they were started
on OTW's bare-metal kernel in a QEMU test VM.

## What it teaches

A stub that returns a plausible value is worse than one that fails.
`glRenderMode` returning 0 is a valid answer ("nothing there"), so
nothing ever complained; the program just looked broken in a way that
pointed at its own hit testing. And a fallback that maps unknown types
to the most common one (`sampler2DMS` to `sampler2D`) compiles and
runs, which hides the one argument whose meaning differs.
