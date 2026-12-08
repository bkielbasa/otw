---
title: "One stencil value for four samples, and an outline with no slope: finishing multisampling and polygon offset"
date: 2026-12-08
issue: [209, 210, 211]
tags: [opengl, graphics, testing]
description: "OTW's first multisampling kept the stencil buffer, extra draw buffers and float colours once a pixel, and tested the stencil on whichever sample came first, so a stencilled edge came out wrong. Now every sample has its own planes, windows can be multisampled through WGL_ARB_multisample, and glPolygonOffset's slope factor and its GL_LINE and GL_POINT switches work, taking the slope from the polygon an outline belongs to."
---

OTW runs Windows programs on its own kernel and draws their OpenGL in
software. The [previous round](2026-12-08-a-quad-with-a-diagonal.md)
(#196-#199) gave multisample framebuffers real samples and made
`glPolygonMode(GL_LINE)` outline the polygon a program drew instead of
the triangles OTW cut it into. It left three things behind:

- **#209**: only the colour and the depth buffer had samples. The
  stencil buffer, draw buffers past the first, and float colours kept
  one value a pixel.
- **#210**: a window could not be multisampled. There was no
  `WGL_SAMPLES_ARB` pixel format. `glDrawPixels`, `glCopyPixels`,
  `glBitmap` and `glClearBuffer*` wrote sample 0 only.
- **#211**: `glPolygonOffset` used its `units` and ignored its
  `factor`. `GL_POLYGON_OFFSET_LINE` and `GL_POLYGON_OFFSET_POINT` did
  nothing. An outline also lost its polygon's facing:
  `gl_FrontFacing` was always true on it, and two-sided lighting did not
  exist.

## One stencil value a pixel, tested on whichever sample came first

#199 stored the other samples beside the context's own buffers (which
are sample 0). For each covered sample, the context swapped that
sample's colour and depth in, ran the per-fragment `merge` (stencil test,
depth test, blend), and swapped them back. The stencil buffer was not
swapped, because there was only one. So that the single stencil value
was not updated once per sample, `merge` took a `first` flag and ran the
stencil test only for the first covered sample:

```rust
// before (#199)
let mut first = true;
for k in 0..count {
    if mask & (1 << k) == 0 { continue; }
    // swap sample k's colour and depth in, then:
    self.merge(at, zk, color, raw, f.front, first);
    first = false;
}
// merge(): the stencil test only `if first`; a failure returns from
// *this sample's* merge.
```

"First" meant the first sample that was covered, not sample 0. When the
stencil test failed, `merge` returned for that sample only. The loop
went on, and the later samples were drawn without a stencil test.

Here is the case GL33 now draws. A triangle marks the stencil
(`GL_ALWAYS`, `GL_REPLACE`, colour writes off), then a blue square over
the whole buffer is drawn `GL_EQUAL 1`:

```mermaid
sequenceDiagram
    participant R as Rasterizer
    participant M as merge (one pixel on the diagonal)
    participant S as stencil (one value)
    Note over R,S: pass 1: the triangle covers samples 2 and 3 of 0..3
    R->>M: sample 2 (first covered)
    M->>S: GL_REPLACE: the pixel's stencil = 1
    R->>M: sample 3
    Note over M: no stencil work (not first)
    Note over R,S: pass 2: the square covers all four samples
    R->>M: sample 0 (first covered)
    M->>S: test 1 == 1: passes
    M-->>R: blue into sample 0
    R->>M: samples 1, 2, 3
    Note over M: no test: blue
    Note over R,S: resolved: fully blue, where half blue was right
```

The pixel resolved fully blue where it should have been half blue. When
the mark covered a pixel's later samples but not its first one, the
stencil was never written at all, and that edge was jagged in the other
direction. With `GL_INCR` stencil shadows the counts were per pixel, and
a shadow's edge stayed aliased however many samples the buffer had.

The fix stores a whole plane for each sample, not only colour and
depth:

```rust
pub struct SamplePlane {
    pub color: Vec<u32>,
    pub depth: Vec<f32>,
    pub stencil: Vec<u8>,
    pub floats: Option<Vec<[f32; 4]>>,
    pub extra: Vec<ExtraBuffer>, // GL_COLOR_ATTACHMENT1..
}
```

`merge_samples` swaps every buffer of the plane in around the full
`merge`. The `first` flag is gone, so each sample runs the stencil test,
the depth test and the write to each draw buffer on its own values.
`glRenderbufferStorageMultisample(GL_DEPTH24_STENCIL8)` keeps a stencil
byte per sample. Multisample float textures keep float samples, which a
shader's `texelFetch(sampler2DMS, p, k)` reads back. Multisample depth
textures keep depth samples. Resolving averages each channel, rounding
to nearest (`(sum + n/2) / n`).

Swapping costs nothing for single-sampled drawing. The context has no
sample planes then, and `merge_samples` is not on that path.

## A window with four samples a pixel

On Windows a program asks for a multisample window through
`WGL_ARB_multisample`. The usual sequence is: create a throwaway window
with a plain pixel format, make a context on it, use that context to get
`wglChoosePixelFormatARB`, and ask for a format with
`WGL_SAMPLE_BUFFERS_ARB 1, WGL_SAMPLES_ARB 4`. The program then destroys
the throwaway window and sets that format on its real window. Pixel
formats cannot be changed once set, which is why the dance is needed.
OTW now offers two more formats, 4x and 2x double-buffered, and
`wglChoosePixelFormatARB` returns them fewest samples first, among those
with at least the samples asked for. A context made on such a format
gets sample planes for the window. Resizing rebuilds them. Binding a
framebuffer object puts them aside, and binding the window back restores
them. `SwapBuffers` presents the resolved colour, and `glReadPixels`
reads it.

Once the window has samples, every way of writing pixels must reach all
of them, not just the rasterizer's:

| Write | Before | Now |
|---|---|---|
| triangles, lines, points | every covered sample | same |
| `glClear` | sample 0 | every sample's colour, depth, stencil, draw buffers |
| `glClearBuffer{fv,iv,fi}` | sample 0, no stencil | every sample; `fi` clears depth *and* stencil |
| `glDrawPixels`, `glBitmap` | sample 0 | every sample (the spec: a pixel rectangle covers all of them) |
| `glCopyPixels` | sample 0, read unresolved | reads resolved, writes every sample; depth/stencil copies per sample |
| `glAccum(GL_LOAD/ACCUM)` | sample 0 | reads the resolved colour |

## Polygon offset: a slope for an outline

`glPolygonOffset(factor, units)` moves a polygon's depth by

  *o* = *factor* · *m* + *units* · *r*,  *m* = max(|∂z/∂x|, |∂z/∂y|)

where *r* is the smallest resolvable depth step (1/2²⁴ here) and *m* is
the polygon's depth slope in window coordinates. OTW added `units · r`
and dropped the `factor` term. A tilted polygon drawn twice therefore
still z-fought with itself unless the program used a large `units`.

For filled triangles the fix belongs in the rasterizer. `Setup` gains
`depth_bias` and `slope_bias`. When either is set, `raster::triangle`
takes the plane through the triangle's (or the clipped polygon's)
corners on the screen and adds `depth_bias + slope_bias · m` to each
corner's *z* before rasterizing. That is a few multiplications per
triangle and no work per pixel. Where exactly to put those few lines
turned out to matter, as the next section shows.

Lines and points are harder. `GL_POLYGON_OFFSET_LINE` applies to a
polygon drawn as lines (`glPolygonMode(GL_LINE)`), not to `GL_LINES`, and
its slope is the *polygon's* slope. A line on its own has none. This is
why the hidden-line technique works: draw the solid polygon, then its
outline pulled forward by its own slope, so the outline wins the depth
test along the whole edge even on a steep polygon. In OTW the outline
is produced in the GL layer's assembler (#197), which still has the
whole clipped polygon. The slope comes from there, from Newell's normal
over the polygon's window-space vertices (*n*):

  *m* = max(|*n*ₓ|, |*n*ᵧ|) / |*n*_z|  (0 when the polygon is edge-on)

```mermaid
flowchart LR
    P["polygon<br/>(clipped, whole)"] --> F{"polygon mode"}
    F -- FILL --> T["triangles<br/>Setup.depth_bias + slope_bias<br/>(rasterizer, per triangle)"]
    F -- LINE --> L["edges, with<br/>(offset, facing) each<br/>offset = factor·m + units·r<br/>if OFFSET_LINE"]
    F -- POINT --> V["vertices, with<br/>(offset, facing) each<br/>if OFFSET_POINT"]
    P -. "m: Newell's normal<br/>in window space" .-> L
    P -.-> V
```

Each edge and each vertex now carries a pair, its depth offset and the
facing of the polygon it came from. The pass sets the target's depth
offset per primitive and hands the facing to `raster::line_facing` and
`raster::point_facing`. Before this, every line and point was "front".
So `gl_FrontFacing` was always true on an outline, and the back-face
stencil state (`glStencilFuncSeparate(GL_BACK, ...)`) never applied to
it.

### Two-sided lighting

Facing matters most for the colour itself: with
`glLightModeli(GL_LIGHT_MODEL_TWO_SIDE, 1)`, a polygon whose back is
seen is lit with the back material and the normal turned around. OTW
had no back material at all, so `glMaterial(GL_BACK, ...)` was ignored.
Lighting runs per vertex, before anyone knows which way the polygon will
face, so with two-sided lighting the vertex stage lights each vertex
twice and appends the back colour to the vertex's values. The assembler
knows the facing once it has the polygon. For a back-facing polygon it
copies the back colour over the front one before filling, outlining or
dotting it. With flat shading the provoking vertex's back colour is
taken too. Programs with a vertex shader are not affected (they would
use `gl_BackColor` and `GL_VERTEX_PROGRAM_TWO_SIDE`, filed as a
follow-up).

## Checks

Unit tests pin down each behaviour (`tests_multisample.rs`,
`tests_clip.rs`):

- per-sample stencil values, stored and cleared each
- every draw buffer's samples, and float samples
- a 4x window that antialiases and reads back resolved
- the pixel formats `wglChoosePixelFormatARB` offers, and a context
  made on one reporting `GL_SAMPLES 4`
- `glDrawPixels`, `glBitmap`, `glCopyPixels` and the stencil pixel
  paths reaching every sample
- the slope factor on a tilted fill, and none on a flat one
- the line and point offset switches
- an offset outline showing over its own fill
- `gl_FrontFacing` on outlines and vertices
- two-sided lighting's back material and turned-around normal

The test programs check the same on Windows' terms. GL33 (64- and
32-bit) draws the stencilled square above into a 4x
`DEPTH24_STENCIL8` framebuffer and checks that its diagonal resolves to
`0x000080`. GLPICK now opens its window on a 4x pixel format found
through the throwaway-window dance, so all its earlier checks
(selection, feedback, clip planes, edge flags) run multisampled. It also
checks a triangle's antialiased edge (`0x008000`), a hidden-line outline
over a tilted quad (white on every edge, grey inside), and a red back
face beside a green front one under two-sided lighting. Both run
headless and on bare metal in a VM.

## Three lines per triangle, 13% per pixel

The first version put the offset inside `raster_triangle`, the function
that holds the single-sample inner loop. It reused the depth-slope
computation that was already there for multisampling (a closure over
the edge equations). The corner array became `let mut s` so the bias
could be added to it. Nothing changed per pixel in the source. The
timing test, 100 large smooth depth-tested triangles at 1024x768 in
release on an Apple Silicon Mac, alternating with a build of master,
said otherwise:

| build | best of 7, three rounds |
|---|---|
| master | 466, 472, 481 ms |
| offset inside `raster_triangle` | 554, 560, 521 ms |

That is 13% slower for code that never runs when the offset is off.
Moving the offset and the slope into `#[cold] #[inline(never)]` helpers
called from `raster_triangle` recovered only part of it. A third build,
master with only the new `raster/mod.rs`, ran 500-529 ms. So the cost
was in that one file, and in the function whose loop is hot. At about
12 ns a pixel, a few percent is a register or two. A mutable corner
array that a closure also borrows is enough to make the compiler reload
values in the loop that it kept in registers before.

The fix was to leave `raster_triangle` exactly as it was on master,
word for word, and apply the offset in its caller, `raster::triangle`,
on the screen corners before they are passed in. Over ten alternating
rounds:

| build | min | median |
|---|---|---|
| master | 468 ms | 473 ms |
| this change | 476 ms | 484 ms |

That is within 2%, against 13% before. The #164 band-split rectangle
fill is not on this path: it runs only for plain draws with no depth
test, and its code is unchanged.

```mermaid
flowchart TB
    subgraph before["first try: 13% slower"]
        T1["raster::triangle"] --> R1["raster_triangle<br/>let mut s; depth_slopes closure;<br/>if bias { s[i].z += bias }"]
        R1 --> L1["single-sample loop<br/>(per pixel)"]
    end
    subgraph after["now: within 2%"]
        T2["raster::triangle<br/>if bias { offset_screen(screen) }"] --> R2["raster_triangle<br/>(as on master)"]
        R2 --> L2["single-sample loop<br/>(per pixel)"]
    end
```

## What it teaches

- **A flag that says "first" hides an order dependence.** The shortcut
  "update the shared stencil value once" was correct only if the first
  covered sample was the same for every primitive, and it is not. Giving
  each sample its own state was simpler than any rule for sharing it.
- **Polygon offset belongs to polygons.** `GL_POLYGON_OFFSET_LINE`
  only makes sense if the outline still knows its polygon: its slope
  for the offset and its facing for lighting, stencil and
  `gl_FrontFacing`. Outlining whole polygons in the GL layer (#197) is
  what made this a few lines rather than a redesign.
- **Keep the hot function's source as it was.** The offset is a
  per-triangle cost, but adding it inside the function that holds the
  per-pixel loop cost 13% per pixel. Out-of-line helpers were not
  enough. Moving it to the caller, so the hot function stayed
  unchanged, was. When a change must not slow a loop, timing it
  against master, alternating builds on the same machine, is the
  only way to know.
