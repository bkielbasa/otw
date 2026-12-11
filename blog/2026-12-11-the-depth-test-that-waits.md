---
title: "The depth test that waits: a pixel shader with UAVs runs for hidden pixels, and lines and points in quads"
date: 2026-12-11
issue: [333, 334]
tags: [graphics, d3d11, opengl, performance, testing]
description: "Testing depth before the pixel shader is an optimisation only while nobody can tell. A Direct3D 11 shader that writes a UAV can: unless it declares [earlydepthstencil], it runs for pixels that then fail the test, and OTW skipped them. Also: OpenGL's lines and points now shade a 2x2 quad at a time, bit for bit as before."
---

The [last post](2026-12-10-helpers-leave-no-trace.md) taught OTW's
software Direct3D 11 pixel stage to run shaders that write UAVs
(unordered access views: buffers and textures a pixel shader may write
anywhere) a 2 × 2 quad at a time, and OpenGL's triangles to do the same.
It left two loose ends. One is a rule about *when* the depth test runs,
which a UAV makes visible; the other is OpenGL's lines and points, which
still ran a fragment at a time.

## When the depth test runs

A pipeline's depth and stencil tests are, on paper, after the pixel
shader: the shader may write its own depth (`SV_Depth`) or `discard`,
and both change what the test sees. Every GPU tests *early*, before the
shader, whenever it can prove the result is the same, because a pixel
that fails needs no shading at all. OTW's pixel stage did the same:

```rust
let early_depth = ps.is_none_or(|ps| !ps.writes_depth() && !ps.uses_discard());
```

That proof has a third condition, and the condition was missing. A
shader that writes a UAV or does an atomic has an effect that does not go
through the output merger. If it runs only for pixels that pass, a pixel
behind another never writes. D3D11's rule:

| the pixel shader | depth/stencil test | runs for a hidden pixel |
|---|---|---|
| no UAVs, no depth output, no `discard` | early (not observable) | no |
| writes depth or may `discard` | late | yes, its colour dropped |
| declares UAVs | late | **yes, and its UAV writes stay** |
| declares `[earlydepthstencil]` | early, whatever it does | no |

`[earlydepthstencil]` is the shader author saying "test first, I know
what I am giving up". In the bytecode it is one bit,
`D3D11_SB_GLOBAL_FLAG_FORCE_EARLY_DEPTH_STENCIL` (bit 13), in the
`dcl_globalFlags` declaration that every SM5 shader starts with. OTW's
decoder skipped that declaration whole.

```mermaid
sequenceDiagram
  participant R as rasterizer
  participant D as depth buffer
  participant S as pixel shader
  participant U as UAV counter
  Note over R,U: a pixel behind the front square, no [earlydepthstencil]
  R->>S: run (D3D11: the test waits)
  S->>U: InterlockedAdd +1
  S->>D: late test: 0.8 < 0.2? no
  Note over D: colour dropped, the count stays
  Note over R,U: OTW before #333
  R->>D: early test: fails
  Note over S,U: never runs: the count misses it
```

Who notices? Anything that counts or records every rasterized pixel:
order-independent transparency's per-pixel linked lists, overdraw and
occlusion counters, debug views. Those that want only the visible pixels
declare `[earlydepthstencil]`, and get the early test even with a
`discard` in the program (the depth is written before the shader runs,
and a later `discard` does not take it back).

The fix is the table: decode the flag, and test early only when it is set
or when the shader has no depth output, no `discard` and no UAVs. A test
draws two full-window squares, the front one first, with depth `LESS`
and a shader that does `atomic_iadd` on a UAV it declares, with and
without the flag, with and without a `discard`, a quad at a time and a
pixel at a time:

| shader | count over 32 × 32 pixels | depth buffer |
|---|---|---|
| no flags | 2048 (both squares) | the front square's everywhere |
| `refactoringAllowed` only | 2048 | the front square's |
| `[earlydepthstencil]` | 1024 (the front one) | the front square's |
| `[earlydepthstencil]` + `discard` | 1024 | the front square's |

Before the fix the first row counted 1024.

## Lines and points in quads

#323 gathered a triangle's fragments into 2 × 2 quads and ran the four
lanes in lockstep; lines and points still went through `Target::fragment`
one at a time. They have no plane (no attribute equations to extrapolate
a helper's inputs from), so a quad of a line has no helpers, and its
derivatives are 0, exactly what the fragment-at-a-time path gave them.
What they gain is the shared decode: one instruction fetch and dispatch
for up to four fragments.

The ordering is what needed care. A fragment at a time, each fragment is
shaded, tested and written before the next is rasterized. In quads, a
primitive's fragments wait for their quad, so three things that are per
primitive have to stay with it:

- **The depth offset.** A point's or a line's polygon offset is set on the
  target per primitive (`depth_offset`), and read when the fragment is
  merged. Each point and each line now shades its waiting quads before
  the next one sets its own.
- **The line stipple counter.** It counts fragments as the rasterizer
  produces them, so it stays where it was, in the rasterizer's callback,
  before a fragment is gathered.
- **The order of a pixel's fragments.** The gatherer already shades what
  is waiting when a fragment would land on a lane that is taken, so two
  fragments of one pixel are never in one batch.

```mermaid
flowchart LR
  P[point / line<br/>its depth offset set] --> R[rasterizer<br/>stipple counts here]
  R --> A{admits?<br/>owner, early depth}
  A -- yes --> G[gather by quad]
  G -- lane taken / next row pair --> Q[shade_quad, no helpers]
  G -- end of the primitive --> Q
  Q --> C[complete per lane:<br/>fog, alpha, depth, blend]
```

A wide line is drawn as copies of the line moved across its direction,
one after another. For an exactly horizontal line the copies are rows next
to each other, and since the gatherer keeps a pair of rows, two copies
fill the top and bottom of the same quads: flushing at the end of the
whole line, not of each copy, is what lets them meet. The numbers below
show where that stops working.

A test draws points of four sizes, lines one to six pixels wide (strips
and separate lines, stippled and not) and a triangle in `GL_LINE` mode
with a polygon offset, overlapping at equal depths under `GL_LEQUAL` so
that the order of a pixel's fragments shows, with each of the six
programs of #323's tests. Colour and depth come out the same bit for
bit as a fragment at a time, with no helper lanes, and more than two
pixel lanes per quad on average.

## Numbers

`gl_quads_bench`, profiling build on the Mac (M5), one core, the same
picture both ways in every case. The triangles of #323 for reference
(512 × 512 window), then 64 lines 8 pixels wide, slightly sloped, and
32 × 32 points 16 pixels across, about 262,000 fragments each:

| program | triangles | points 16 across | lines 8 wide |
|---|---|---|---|
| mipmapped texture | 2.5 × | 0.11 → 0.08 µs, 1.3 × | 0.14 → 0.13 µs, 1.1 × |
| `fwidth` circle | 3.5 × | 0.21 → 0.12 µs, 1.8 × | 0.24 → 0.20 µs, 1.2 × |
| `dFdx`/`dFdy` | 3.1 × | 0.13 → 0.09 µs, 1.5 × | 0.16 → 0.15 µs, 1.0 × |
| `discard` + texture | 3.0 × | 0.11 → 0.08 µs, 1.4 × | 0.13 → 0.12 µs, 1.1 × |
| loop + `discard` | 2.2 × | 0.67 → 0.31 µs, 2.2 × | 0.73 → 0.54 µs, 1.4 × |
| math | 1.4 × | 0.10 → 0.07 µs, 1.5 × | 0.13 → 0.12 µs, 1.1 × |

```mermaid
xychart-beta
  title "µs per fragment, points 16 across: fragments, then quads"
  x-axis ["mip texture", "fwidth", "dFdx/dFdy", "discard+tex", "loop", "math"]
  y-axis "µs" 0 --> 0.7
  bar [0.11, 0.21, 0.13, 0.11, 0.67, 0.10]
  bar [0.08, 0.12, 0.09, 0.08, 0.31, 0.07]
```

Points and lines never had the neighbour runs that made triangles 3 ×
faster (they have no plane, so no derivatives), so all they can gain is
the shared decode. Points, whose fragments fill whole quads, get 1.3 to
2.2 ×. The wide lines get almost nothing, and the reason is the gatherer:
it keeps one pair of rows, and a sloped line's copy steps to the next
pair every few dozen pixels, which shades what is waiting. Each copy's
fragments are shaded before the next copy's arrive, so a quad holds two
lanes, not four.

```mermaid
flowchart TB
  subgraph P["rows y and y+1"]
    A["copy 0: row y<br/>lanes 0, 1"] -.-> W1["waiting quads"]
  end
  A -- steps to rows y-2, y-1 --> F["shade: 2 lanes of 4"]
  B["copy 1: row y+1<br/>arrives later"] --> F2["new quads: lanes 2, 3"]
```

Gathering a wide line's copies together needs a gatherer that holds more
than one pair of rows; that is #346.

## What it teaches

- **An optimisation is legal only while nobody can tell.** Early depth is
  safe for a shader whose only effects are its outputs. A UAV is an
  effect the depth test cannot cancel, and the API's answer is to make
  the author choose.
- **Read every declaration.** A decoder that skips `dcl_globalFlags` as
  "nothing to execute" drops a bit that changes the pipeline around the
  shader, not the shader.
- **Batching moves per-item state.** A loop that did "set the offset,
  draw" one fragment at a time now has to flush before the next "set".
