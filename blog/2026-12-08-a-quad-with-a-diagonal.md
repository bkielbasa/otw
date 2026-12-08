---
title: "A wireframe quad with a diagonal: drawing polygons whole for edge flags and clip planes, and four samples a pixel"
date: 2026-12-08
issue: [196, 197, 198, 199]
tags: [opengl, graphics, performance, testing]
description: "OTW's rasterizer only knows triangles, so glPolygonMode(GL_LINE) outlined the triangles it cut a quad into: diagonals no program drew. Edge flags, user clip planes and feedback all need the polygon a program drew, so the GL layer now clips and outlines whole polygons before triangulating; and multisample framebuffers got real samples, covered one by one and averaged on resolve."
---

OTW runs Windows programs on its own kernel and draws their OpenGL in
software. Four issues were left over from the round that added
selection and feedback (#174), each a function that was accepted and
then ignored:

- **#196**: `glClipPlane` and `GL_CLIP_PLANEi` (and `gl_ClipDistance`
  in GLSL): geometry past a user clip plane was still drawn, and picked.
- **#197**: `glEdgeFlag` and `glEdgeFlagPointer`: in
  `glPolygonMode(GL_LINE)` every edge was drawn.
- **#198**: `glGetPointerv` for the selection and feedback buffers.
- **#199**: multisample textures and renderbuffers kept one sample a
  pixel, so nothing was ever antialiased.

The first two turned out to be one problem, and it was older than
either issue.

## A diagonal nobody drew

`glPolygonMode(GL_FRONT_AND_BACK, GL_LINE)` draws polygons as their
outlines. CAD viewers and modelling programs use it for wireframe
views, often over the filled model. Reading how OTW did it, before
adding edge flags, showed that a wireframe quad came out wrong:

```text
 what the program drew          what OTW drew
 +-----------+                 +-----------+
 |           |                 |         / |
 |           |                 |       /   |
 |           |                 |     /     |
 |           |                 |   /       |
 +-----------+                 +-----------+
```

OTW's rasterizer, shared by OpenGL and Direct3D 11, draws triangles,
lines and points, the way hardware does. The OpenGL layer cuts each
`GL_QUADS` quad, `GL_QUAD_STRIP` quad and `GL_POLYGON` into triangles
before handing them over. Line mode was a flag on the rasterizer that
drew each triangle's three edges, so it outlined the triangles, inner
edges included. A triangle cut by the near plane was worse: the
rasterizer clips it into a polygon and fans that into triangles again,
so the fan's edges showed too. And the flag only looked at the front
face's mode: `glPolygonMode(GL_BACK, GL_LINE)` and `GL_POINT` did
nothing.

This is exactly what edge flags exist for. OpenGL 1.0 programs
triangulate their own meshes too; a quad sent as two triangles has an
inner diagonal in each, and `glEdgeFlag(GL_FALSE)` before a vertex says
"the edge that starts here is not a boundary". In line mode only
boundary edges are drawn, in point mode only the vertices that start
one. The flag means something only for the polygon the program sent,
so it can only be honoured before OTW cuts that polygon up.

## Clipping polygons whole, with their flags

Feedback (#174) already had to rebuild the program's polygons from
the `glBegin` mode, because a quad comes back as one `GL_POLYGON_TOKEN`
of four vertices, not two triangles. That code became the common path:
a draw whose polygons need more than filling, or that has a user clip
plane enabled, is assembled in the GL layer before the rasterizer sees
it:

```mermaid
flowchart TD
    V["vertices after the vertex stage<br/>(clip position, values, edge flag,<br/>distance to each user plane)"] --> A{"user plane enabled,<br/>or a polygon mode<br/>other than GL_FILL?"}
    A -- no --> T["triangles as before<br/>(the fast path)"] --> R[rasterizer]
    A -- yes --> P["the primitives taken whole:<br/>points, lines, polygons"]
    P --> C["clip to the view volume and the user planes<br/>(Sutherland-Hodgman), keeping edge flags"]
    C --> F{"facing by signed area,<br/>cull, glPolygonMode of that face"}
    F -- GL_FILL --> FAN["a fan of triangles"] --> R
    F -- GL_LINE --> L["a line for each boundary edge"] --> R
    F -- GL_POINT --> PT["a point for each vertex<br/>that starts one"] --> R
    P -. GL_SELECT / GL_FEEDBACK .-> S["hit records, feedback tokens<br/>(same clipper)"]
```

Clipping has to carry the flags along, and the specification (2.12 in
OpenGL 1.5) says how: an edge cut off at a new vertex keeps its flag,
and the new edge that runs along the clip plane is a boundary. In
Sutherland-Hodgman terms, for the edge from `a` to `b` against one
plane:

```mermaid
stateDiagram-v2
    direction LR
    state "a in, b in" as II
    state "a in, b out" as IO
    state "a out, b in" as OI
    state "a out, b out" as OO
    II: keep a (its flag)
    IO: keep a (its flag), then the crossing,<br/>flag ON: it starts the edge along the plane
    OI: the crossing, a's flag:<br/>it starts what is left of a's edge
    OO: nothing
```

A unit test pins
the case that matters: a triangle whose hidden edge is cut by a plane
comes back as four vertices whose flags are on, on, off, on, so in line
mode the hidden edge stays hidden and the new edge along the plane
shows.

User clip planes sit on the same path. `glClipPlane` takes a plane in
object coordinates and stores it in eye coordinates, multiplied by the
inverse of the modelview matrix of that moment (moving the model later
does not move the plane). Each vertex gets its distance to each
enabled plane, `p · eye`; distances are linear in clip space, so a
vertex made by clipping just interpolates them, and the clipper treats
them as six more planes after the view volume's. With a GLSL program
the distance is `gl_ClipDistance[i]` if the shader writes it, else the
eye plane against `gl_ClipVertex`, else (the specification leaves
that case undefined) the plane taken into clip space by the inverse
projection and tested against `gl_Position`. Selection and feedback use the same
clipper, so a square on the far side of a plane is no longer a hit.

Draws that need none of this (every polygon filled, no user plane:
nearly all of them) still go straight to triangles.

## Four samples a pixel

#175 had added multisample textures and renderbuffers that store one
value a pixel. Drawing into them was ordinary drawing, a resolve was a
copy, and a shader's `texelFetch(ms, p, i)` got the same colour for
every `i`. #199 makes the samples real, in the way GPUs do it:

- **Storage**: a multisample buffer keeps N planes (N is 2 or 4; a
  request for 3 gets 4, which the specification allows). While a
  multisample framebuffer object is bound, plane 0 is the context's
  ordinary colour and depth buffer and planes 1..N-1 sit beside it.
- **Coverage**: the rasterizer tests the edge functions at each
  sample's position, the standard 2x and 4x patterns, with the same
  top-left fill rule per sample, so two triangles sharing an edge cover
  each sample once. A fragment carries a mask of the samples it covers.
- **Shading once a pixel**: the fragment is shaded once, at the pixel
  centre (even if the centre is outside the triangle, as on hardware
  without centroid interpolation), and the colour is written to each
  covered sample.
- **Depth per sample**: each sample is depth-tested at its own depth.
  Window depth is linear across a triangle, so the rasterizer hands
  over its slope across and down a pixel, and sample k's depth is
  `z + dz/dx * (x_k - 0.5) + dz/dy * (y_k - 0.5)`.
- **Masks**: `glSampleMaski` (`GL_SAMPLE_MASK`), `glSampleCoverage`
  and `GL_SAMPLE_ALPHA_TO_COVERAGE` / `_TO_ONE` narrow the mask;
  `glDisable(GL_MULTISAMPLE)` goes back to the centre and writes all
  samples.
- **Resolve**: `glBlitFramebuffer` from a multisample framebuffer
  averages the samples; `texelFetch` reads the one asked for;
  `glGetMultisamplefv(GL_SAMPLE_POSITION)` reports the pattern (y up,
  where the rasterizer counts y down).

The per-sample tests reuse the per-pixel code as it is. The tail of
the fragment pipeline (stencil, depth test, blending, the write) works
on "the colour and depth buffers"; for sample k it swaps plane k into
those two fields, which for Rust `Vec`s is swapping three words each,
runs the same code, and swaps back:

```mermaid
sequenceDiagram
    participant R as rasterizer
    participant T as fragment stage
    participant B as buffers (plane 0 = context's)
    R->>T: pixel (x, y), mask 0b0110, z, dz
    T->>T: shade once (fixed function or GLSL), alpha test
    T->>T: mask &= sample mask, coverage, alpha to coverage
    loop each sample k in the mask
        T->>B: swap plane k in
        T->>T: depth test at z + dz·(pos_k − ½), blend, write
        T->>B: swap plane k out
    end
```

The stencil buffer, colour attachments past the first and float
colour copies stay one value a pixel: they are updated for the first
covered sample only, so a stencil increment does not count four times.

## Keeping one sample as fast as before

The single-sample loop is the one every program uses, including the
video path that #164 and #176 tuned, so it was timed: 100 large
smooth-shaded, depth-tested triangles at 1024x768 through the fixed
function (an ignored unit test, best of seven), with this branch's
OpenGL and rasterizer sources and master's swapped in place on the same
machine, release build, alternating.

The first version was measurably slower although no single-sample
work had been added: the multisample code only sat next to it. The
per-pixel work was a closure called from both loops, and the
multisample merge (the per-sample loop with its buffer swaps) sat in
the middle of the fragment function. Both made the functions the
compiler had to optimise as one larger, and it gave up inlining and
registers in the hot loop:

| step | this branch, ms | master, ms |
|---|---|---|
| first version | 518, 517, 516 | 461, 454, 455 |
| multisample merge in its own `#[inline(never)]` function | 484, 477, 487 | 458, 456, 460 |
| sample coverage loop in its own `#[inline(never)]` function, the per-pixel work a macro | 453, 518, 462 | 472, 465, 527 |

```mermaid
flowchart LR
    T["raster_triangle"] -->|samples = 1| L["the pixel loop as before<br/>(emit! expanded in place)"] --> F["Target::fragment_at<br/>merge inlined"]
    T -->|samples > 1| C["cover_samples<br/>#[inline(never)]"] --> F2["fragment_at"] --> M["merge_samples<br/>#[inline(never)]:<br/>swap plane k in, merge, swap out"]
```

After the second step 13% had become 5%; after the third the two are
within the run-to-run noise (the best of three is 453 ms against
465 ms). The lesson is an old one, but easy to forget in Rust, where
closures and generic helpers look free: code that never runs can
still cost, by what it does to the code beside it.

The whole-rectangle path that draws video frames in integers (#164) is
not taken for multisample targets and is unchanged otherwise.

## Testing

Each behaviour has unit tests of OTW's OpenGL alone: `tests_clip.rs`
(clip planes in eye coordinates, lines and points clipped, selection
and feedback clipped, `gl_ClipDistance` and `gl_ClipVertex`, the edge
flag rules, quads in line mode without diagonals, point mode, separate
front and back modes, edge flag arrays and `glGetPointerv` through the
API) and `tests_multisample.rs` (an edge resolving to the share of
samples covered, 2x and 4x, `texelFetch` of each sample, sample mask
and coverage, alpha to coverage, per-sample depth, clears and blits
reaching every sample, the queries), plus two rasterizer tests of the
coverage masks. Two test programs, 64- and 32-bit, check themselves
with `glReadPixels`: `GLPICK.EXE` clips a yellow square in half,
picks on both sides of the plane, reads a clipped triangle back as a
polygon of four, outlines two squares of triangles in cyan with their
diagonals hidden (once by `glEdgeFlag`, once from arrays) and reads the
buffers' addresses back; `GL33.EXE` gained a row with a resolved 4x
triangle, `glSampleMaski`, a shader averaging `texelFetch` of each
sample, and a square halved by `gl_ClipDistance`. `tests/opengl_vm.rs`
runs them headless. On OTW's bare-metal kernel in a QEMU test VM,
started from the Start menu's search, all four (GLPICK, GLPICK32, GL33,
GL3332) drew the new rows (the half yellow square, two cyan outlines
without diagonals, a 4x triangle whose edge steps through half green,
a half-green average and a halved orange square) and the kernel log
ended each with `exited with 0`.

## What it teaches

A flag on the last stage of a pipeline can only see what reached that
stage. Line mode is a property of the polygon the program drew; once
the polygon is triangles, nothing can tell a boundary edge from one
OTW made, so the outline has to be drawn where the polygon still
exists. The same is true of edge flags, of clip-generated edges, and
of feedback, which all wanted the polygon whole: moving the work up
one stage fixed a bug nobody had reported along with the two features
that were asked for.
