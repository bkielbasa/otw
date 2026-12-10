---
title: "Helpers leave no trace: a pixel counter that counted three times, and OpenGL's fragments in quads"
date: 2026-12-10
issue: [322, 323]
tags: [graphics, d3d11, opengl, performance, testing]
description: "A Direct3D 11 pixel shader that took derivatives and wrote a UAV wrote it three times per pixel, twice with its neighbours' inputs: the runs that only had to supply derivatives were full runs. Teaching the 2x2 quad interpreter UAVs, with helper lanes that write nothing, fixed it; the same interpreter now shades OpenGL's fragments, 2 to 3.5 times faster where they take derivatives."
---

The [last post](2026-12-10-four-pixels-in-lockstep.md) moved OTW's
software Direct3D 11 pixel stage to 2 × 2 quads: four pixels run each
instruction together, and `ddx`/`ddy` are differences between lanes. A
quad pixel outside the triangle still runs, as a *helper lane*, so that
its neighbours have something to subtract. Two loose ends were left over:
programs that write UAVs (unordered access views: buffers and textures a
pixel shader may write anywhere) still ran a pixel at a time, and so did
every OpenGL fragment shader. This post is about both, and about the bug
the first one was hiding.

## A counter that counted three times

The test is the one the issue asked for: a pixel shader that takes
`ddx(u)` and does an `InterlockedAdd(counter, 1)`, drawn over a triangle
with uneven corners into a 32 × 32 target. N pixels drawn, so the
counter should end at N. A pixel at a time it could only end at **3 N**:
every pixel ran the program three times.

The reason is how the pixel-at-a-time path gets derivatives. Before
shading pixel (x, y), it runs the program for (x ^ 1, y) and (x, y ^ 1),
recording the values at each derivative point; then it runs the pixel
itself and subtracts. #260 cut those neighbour runs down to a *helper
program*, only the instructions the derivative points depend on. But
`helper.rs` gives up on anything whose effects reach past the registers
(UAVs, subroutines), and then the neighbour runs are the **whole**
program, `atomic_iadd` and stores included:

```mermaid
sequenceDiagram
  participant P as pixel stage
  participant X as run for (x^1, y)
  participant Y as run for (x, y^1)
  participant S as run for (x, y)
  participant U as UAV counter
  P->>X: record derivative points
  X->>U: atomic_iadd +1  (a neighbour's!)
  P->>Y: record derivative points
  Y->>U: atomic_iadd +1  (another neighbour's)
  P->>S: use the recorded points
  S->>U: atomic_iadd +1
  Note over U: 3 per pixel; stores land with<br/>the neighbours' inputs, maybe outside the triangle
```

Direct3D 11 is explicit about this: helper invocations exist only to feed
derivatives, and their writes to UAVs and their atomics have no effect.
A UAV store from a neighbour run is worse than a miscount: it writes with
the *neighbour's* inputs, at the neighbour's address, for a pixel that
may lie outside the triangle.

## UAVs in the quad interpreter

`dxbc::quad` now takes `ld_uav_typed`, `store_uav_typed`, `ld_raw`,
`ld_structured`, `store_raw`, `store_structured`, the `atomic_*` and
`imm_atomic_*` families, the append/consume counters and the
memory-fence `sync`. The rule is one mask:

| lanes | loads | stores, atomics, counters |
|---|---|---|
| a pixel, running, not discarded | yes | yes |
| a pixel that executed `discard` (now a helper) | yes | no |
| a helper (outside the primitive) | yes | no; `imm_atomic_*` returns 0 (undefined in D3D) |

Memory operations go one lane after another in lane order, so a quad
leaves memory exactly as its pixels' own runs would, one after another.
A test runs a hand-assembled program (derivative, `discard`, an atomic
add, an `imm_atomic_iadd`, a raw store at the pixel's own address, a
typed store, `imm_atomic_alloc`) 200 times with random pixel masks and
discards, against scalar runs of each pixel: memory equal bit for bit,
outputs equal, and the number of writes exactly five per pixel that was
not discarded. With lane 3 a helper and lane 1 discarded, the counter
ends at 2, the stores land only at lanes 0's and 2's addresses, and lane
0's `ddx` still comes from lane 1's value.

The pixel-at-a-time fallback, for the programs quads still can't take
(subroutines, interfaces, doubles), got the same rule: a run that records
derivative points is a helper, and skips UAV writes and atomics. The
triangle test now counts N both ways.

## OpenGL's fragments in quads

OpenGL's fragment stage used the same scheme as D3D used to: three runs
per fragment when the program needs derivatives (an explicit
`dFdx`/`dFdy`/`fwidth`, or a mipmapped texture whose level comes from
them). Its programs compile to the same decoded form, so moving it over
was mostly plumbing:

- The fragment gatherer (`raster::quads`) moved out of the D3D pipeline so
  both stages share it; it now keeps a fragment's sample mask and depth
  slopes too, which GL's multisampling needs.
- GL's per-fragment work was split in three: `admits` (pixel ownership
  and the early depth test, at gather time), `shade_quad`, and `complete`
  (fog, alpha test, stencil, depth, blending, per lane).
- GL's window y grows upwards while the rasterizer's rows grow downwards,
  so `dFdy` is the negated row difference. A `y_up` flag on the quad flips
  the sign the same way the old code did, so the bits come out the same.
- VLC's NV12 and I420 programs never get here: they are affine, and go
  through the integer-rectangle path untouched.

```mermaid
flowchart LR
  R[rasterizer] --> A{admits?<br/>owner, early depth}
  A -- no --> X[dropped]
  A -- yes --> G[gather by quad,<br/>a pair of rows]
  G --> Q[shade_quad:<br/>execute_quad, helpers from the plane]
  Q --> C[complete per lane:<br/>fog, alpha, stencil, depth, blend]
  L[lines, points,<br/>programs quads can't take] --> F[fragment at a time]
```

## Same pictures

A test draws six programs (a mipmapped texture, an `fwidth`-antialiased
circle, explicit `dFdx`/`dFdy`, a `discard` before a texture lookup, a
loop with `break` and `discard`, plain math) over uneven triangles in a
45 × 37 window, an odd height on purpose, both ways:

| program | pixels differing |
|---|---|
| no derivatives (2 programs) | 0 |
| mipmapped texture, `fwidth` circle, `dFdx`/`dFdy` | 0 of 965 |
| `discard`, then derivatives | 27 of 703 |

The 27 are the point of the change rather than a regression: a fragment
whose neighbour discarded used to get a derivative of 0, because the
neighbour's recording run stopped at the `discard`. In a quad the
discarded lane runs on as a helper. A separate test discards every other
column and checks that `dFdx(s)` is right: 0.5 in quads, 0 before. On a
rectangle with corners on pixel boundaries every other program draws
the same picture bit for bit both ways, and all of OpenGL's existing
tests pass unchanged.

## Numbers

`gl_quads_bench`, a 512 × 512 window covered by two triangles, the six
programs above, profiling build on the Mac (M5), the same picture both
ways in every case:

| program | a fragment at a time | quads | |
|---|---|---|---|
| mipmapped texture | 102 ms, 0.39 µs/pixel | 40 ms, 0.15 µs/pixel | 2.5 × |
| `fwidth` circle | 148 ms, 0.57 µs/pixel | 42 ms, 0.16 µs/pixel | 3.5 × |
| `dFdx`/`dFdy` | 105 ms, 0.40 µs/pixel | 35 ms, 0.13 µs/pixel | 3.0 × |
| `discard` + texture | 85 ms, 0.32 µs/pixel | 27 ms, 0.10 µs/pixel | 3.2 × |
| loop + `discard` | 199 ms, 0.76 µs/pixel | 93 ms, 0.35 µs/pixel | 2.1 × |
| math, no derivatives | 36 ms, 0.14 µs/pixel | 27 ms, 0.10 µs/pixel | 1.3 × |

```mermaid
xychart-beta
  title "µs per pixel, one M5 core: fragments, then quads"
  x-axis ["mip texture", "fwidth", "dFdx/dFdy", "discard+tex", "loop", "math"]
  y-axis "µs" 0 --> 0.8
  bar [0.39, 0.57, 0.40, 0.32, 0.76, 0.14]
  bar [0.15, 0.16, 0.13, 0.10, 0.35, 0.10]
```

The programs with derivatives lose their two neighbour runs per
fragment, which alone predicts up to 3 ×; one decode per four fragments
does the rest. The loop gains less: its lanes leave the loop at
different trip counts, and a lane that is off still pays for the
instruction. Plain math, with no neighbour runs to drop, still gains
30 % from the shared decode. VLC's frames don't move: its programs go
through the integer-rectangle path, as before.

## What it teaches

- **Side effects make "extra runs" visible.** Running a pixel's
  neighbours to learn their values is harmless while the shader only
  writes registers. The first atomic counter turned each of those runs
  into a real write.
- **Hardware's rules for helpers are the spec.** "Helpers write nothing,
  their atomics are undefined" is one mask in a lockstep interpreter.
  Without lanes, the rule has to be bolted onto separate runs.
- **Share the machinery, not just the idea.** OpenGL got quads by reusing
  the D3D interpreter and gatherer. The only GL-specific part is one sign.
