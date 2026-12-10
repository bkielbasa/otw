---
title: "Four pixels in lockstep: a software pixel shader that runs 2 × 2 quads, and the neighbours that were never where the rasterizer put them"
date: 2026-12-10
issue: [293, 292]
tags: [graphics, d3d11, firefox, performance, testing]
description: "OTW's Direct3D 11 interpreter now runs a pixel shader for the four pixels of a 2 × 2 quad at once, with execution masks for divergent flow, as a GPU does. WebRender's shaders got 3 to 5 times faster without a bit of their output changing. Along the way it turned out that the old per-pixel derivatives compared a pixel with a neighbour from a slightly different triangle."
---

OTW runs Direct3D 11 in software: shaders arrive as DXBC bytecode and an
interpreter runs them per vertex and per pixel. The
[last post](2026-12-10-three-runs-for-one-pixel.md) left the pixel stage
running every WebRender shader **three times per pixel**: twice for the
pixel's neighbours, only to learn what they would feed into `ddx`, `ddy`
and `Sample`, and once for the pixel itself. A liveness pass had already
cut the neighbours' runs down to the instructions their derivatives need.
That cut didn't work for WebRender's gradient shader, where ANGLE fills
arrays in loops (#292): its neighbour runs kept 343 of its 464
instructions.

This post is about removing the extra runs altogether, by doing what
GPUs do.

## How a GPU gets a derivative for free

A GPU never shades a pixel alone. The rasterizer hands the shader cores
**quads**, 2 × 2 blocks of pixels aligned to even coordinates, and the
four pixels of a quad run the same instruction at the same time in four
SIMD lanes. `ddx(v)` is then just a subtraction between lanes: the right
pixel's `v` minus the left one's. A quad pixel that lies outside the
triangle still runs, as a *helper lane*, so that its neighbours have a
value to subtract; its results are thrown away.

```mermaid
flowchart LR
  subgraph quad["one quad, one instruction at a time"]
    direction TB
    L0["lane 0<br/>(x0, y0)"] --- L1["lane 1<br/>(x0+1, y0)"]
    L2["lane 2<br/>(x0, y0+1)"] --- L3["lane 3<br/>(x0+1, y0+1)<br/>helper: outside"]
    L0 --- L2
    L1 --- L3
  end
  quad --> D["ddx fine: row's lanes 1-0 or 3-2<br/>ddy fine: column's lanes 2-0 or 3-1<br/>coarse: one value for all four"]
```

The interpreter now does the same (`dxbc::quad`). A register is
`[[u32; 4]; 4]`, four lanes of four components. Each instruction is
decoded and dispatched once and then done for the four lanes. The
componentwise arithmetic is the same code the scalar interpreter uses,
moved out into small functions, so it can't drift. `deriv_rtx` reads the
neighbouring lanes:

- `deriv_rtx_fine` / `deriv_rty_fine`: one difference per row (column) of
  the quad, the same for both pixels in it;
- `deriv_rtx_coarse` / `deriv_rty_coarse`: one difference for the whole
  quad, the top row's (left column's);
- the unqualified shader-model-4 `deriv_rtx` and an implicit level of
  detail may be either; OTW keeps them fine, as they were.

Differences are taken the way the old code took them: (neighbour − own)
times +1 or −1 depending on the pixel's parity. That isn't just tidiness.
`a − b` and `-(b − a)` are the same number except when `a == b`, where
one is +0 and the other −0, and the hashes below would notice.

## Divergence: an execution mask and a stack

Lockstep is easy until the lanes disagree about an `if`. GPUs handle that
with an **execution mask**: both sides of the branch run, each with only
its own lanes switched on. The interpreter keeps a 4-bit mask and a stack
of open flow constructs:

| instruction | what happens to the mask |
|---|---|
| `if` | push (lanes at the `if`, lanes waiting for the `else`); keep the lanes whose condition holds |
| `else` | switch to the waiting lanes |
| `endif` | pop; the lanes at the `if` are back (less any that left) |
| `loop` / `endloop` | lanes that `continue`d rejoin at `endloop`; the loop repeats while any lane is on, then the lanes that `break` out go on |
| `switch` / `case` / `default` | each lane joins at the first label its value picks; fall-through keeps the lanes already on |
| `ret` | the lanes leave every construct |
| `discard` | the pixel is marked discarded, and **keeps running** as a helper |

When the mask runs empty, the interpreter doesn't step through dead code.
It jumps to where the waiting lanes pick up again: the `else`, the
`endif`, the `endloop`, or the next `case`.

```mermaid
stateDiagram-v2
  [*] --> Then: if (mask = lanes where cond)
  Then --> Else: else (mask = waiting lanes)
  Then --> Else: mask empty, jump to else
  Else --> Joined: endif (mask = lanes at the if)
  Then --> Joined: no else, endif
  Joined --> [*]
```

The `discard` row matters. D3D10's definition of `discard` says it "flags
the current pixel as terminated, while continuing execution, so that
other pixels executing in parallel may obtain derivatives if necessary".
The old pixel-at-a-time code stopped a neighbour's run at the `discard`,
so every later derivative of the pixel next to it came out as 0. In a
quad the discarded lane goes on computing, and the derivative is right.
Once every *pixel* lane of a quad has discarded, nothing needs the quad
any more and it stops.

Programs with subroutines, interface calls, UAVs, doubles or a few rare
opcodes still run a pixel at a time (`Shader::runs_quads`). So does
OpenGL's fragment stage (#323).

## Feeding quads from a rasterizer that emits pixels

OTW's rasterizer calls back once per covered pixel, row by row. The pixel
stage now collects a primitive's fragments **a pair of rows at a time**,
by quad column. When a fragment from the next pair of rows arrives (or
the primitive ends), every gathered quad runs:

```mermaid
sequenceDiagram
  participant R as rasterizer
  participant G as quads (rows y, y+1)
  participant Q as dxbc::execute_quad
  participant OM as depth test + blend
  R->>G: fragment (x, y): early depth test, lane (x&1, y&1)
  R->>G: fragment (x, y+1) ...
  R->>G: fragment (x', y+2): another pair of rows
  G->>Q: each quad: pixels = covered lanes, helpers from the plane
  Q-->>OM: outputs of each pixel lane not discarded
  G->>G: clear, start rows y+2, y+3
```

A lane with no fragment is a helper when the program takes derivatives.
Its inputs come from the triangle's plane at that pixel's centre, as the
neighbour runs' inputs did before. Without derivatives only the covered
lanes run. Bands of rows on different processors need nothing special: a
quad split by a band boundary runs in both bands, each time with the
other band's lanes as helpers.

## The neighbours were never where the rasterizer put them

Hash tests pin the old pixel-at-a-time output bit for bit, so I expected
derivatives to change in their last bits. In the old scheme, a pixel's
own value came from the rasterizer, and its neighbour's from that
`Plane`. In a quad, two covered neighbours both come from the rasterizer.
To see the difference, a new test draws a triangle with uneven corners
and texture coordinates into a float target, and compares the two
pixels of each quad row. D3D's fine `ddx` says they must be equal.

Pixel at a time, **all 189 pairs differed**, and not in their last bits:

```
ddx(u) at one pixel  0.029776812
ddx(u) at the next   0.029813051     (0.12 % apart)
```

The rasterizer snaps triangle corners to a grid of 1/256 pixel, as
Direct3D does, and interpolates from the snapped corners. The `Plane`
that produced the neighbours' values was built from the **unsnapped**
corners. So every derivative subtracted a value from one triangle and a
value from another triangle, up to 1/256 pixel away. On a value that
changes by 0.03 a pixel, that's an error of about 10⁻⁴: invisible in
most colours, but 0.1 % of the derivative itself, and different for the
two pixels of a row. The fix is one change in `Plane::new`: put the
corners where the rasterizer puts them. After it, the pixel-at-a-time
pairs agree to within 10⁻⁶ (102 of 189 still differ in their last bits:
f32 barycentrics against f64 plane equations). In quads, all 189 pairs
are equal, bit for bit.

```mermaid
flowchart LR
  subgraph before["before: two triangles"]
    P1["pixel: rasterizer,<br/>snapped corners"] -- "minus" --- N1["neighbour: plane,<br/>exact corners"]
  end
  subgraph after["quads: one triangle"]
    P2["pixel lane: rasterizer"] -- "minus" --- N2["neighbour lane: rasterizer<br/>(helper: plane on the snapped corners)"]
  end
```

Why didn't the WebRender tests ever notice? Their quad covers the whole
target, with corners exactly on pixel boundaries and w = 1. Every
interpolated value there is exact in both computations. Firefox's real
tiles are drawn the same way, so the error only appears on triangles
with off-grid corners.

## Bit for bit, again

The tests that pin "nothing changed" (all unit tests of OTW's code, no
VM):

- **The WebRender pipeline hashes.** brush_image and box shadow are still
  the hashes taken before #260, both pixel at a time and in quads, on
  one processor and in four bands. The gradient shader is now a case too.
  It has a GPU buffer for its stops, four stops and antialiased edges, and
  its hash is the same both ways.
- **Lanes against single runs.** Every pixel shader in the test data, the
  three WebRender shaders, and an HLSL shader written to diverge
  everywhere (a loop with a per-lane trip count, `break`, `continue`, a
  nested loop, a `switch`, an early `return`, a `discard`) run with
  *independent* random inputs in each lane, and with random sets of
  pixel lanes. Each lane must give what a scalar run of its own gives.
  One shader's `for (i = 0; i < count; i++)` turned up a fine point: one
  lane's runaway loop now fails the whole quad. That's the same as before
  at draw level, where the first runaway pixel fails the draw.
- **Quads against the old derivatives.** The same shaders on smooth
  random inputs (each component flat across the quad or a plane): every
  lane's outputs must equal those of the old three runs, two neighbours
  recorded and then the pixel. A run that takes a derivative with a lane
  off or discarded is counted rather than compared, since D3D leaves that
  value undefined and the old runs went their own ways there. With
  WebRender's flat flags none of the 300 quads per shader diverged.
- Hand-assembled programs pin coarse vs fine, a discarded lane that goes
  on as a helper, and helpers that run only when derivatives need them.

## Numbers

`webrender_bench`, 512 × 512, profiling build on the Mac (M5), one
processor. "Pixels" is the #260 code (one whole run plus two sliced
helper runs per pixel), and "quads" is this one. The hashes are equal at
this size too.

| shader | pixels | quads | |
|---|---|---|---|
| brush_image | 424 ms, 1.62 µs/pixel | 112 ms, 0.43 µs/pixel | 3.8 × |
| box shadow | 918 ms, 3.50 µs/pixel | 296 ms, 1.13 µs/pixel | 3.1 × |
| gradient | 1715 ms, 6.54 µs/pixel | 322 ms, 1.23 µs/pixel | 5.3 × |

```mermaid
xychart-beta
  title "µs per pixel, one M5 core"
  x-axis ["brush_image", "box shadow", "gradient"]
  y-axis "µs" 0 --> 7
  bar [1.62, 3.50, 6.54]
  bar [0.43, 1.13, 1.23]
```

Counting runs only predicts about half of that. brush_image ran 78 + 2 ×
41 instructions per pixel, so dropping the helper runs should give 2.0 ×;
the gradient ran 464 + 2 × 343, which predicts 2.5 ×. The rest comes from
running four pixels per dispatch. The instruction `match`, operand
decoding, swizzle and write-mask handling, and the constant-buffer
lookups (one per quad when the index has no register in it) are now paid
once per four pixels. The gradient gains most because its neighbour runs
were the fattest (#292). With quads, that question no longer matters for
Direct3D: no pixel runs anything for its neighbours.

VLC's shaders don't move. VLC draws video through OpenGL, and its NV12
and I420 programs take no derivatives. They run through the
integer-rectangle path: 2.2 ms (NV12) and 2.6 ms (I420) for a 1080p
frame on the Mac, against 0.92 s and 1.06 s through the interpreter
(`a_1080p_frame_of_vlcs_shaders`). Neither path changed here.

## What it teaches

- **Copy the hardware's execution model, not only its results.** Running
  a pixel's neighbours separately reproduced what GPUs compute, but at
  three times the cost. Lockstep with a mask is barely more code, and the
  derivatives fall out of it.
- **"Bit-identical" tests can pass for a lucky reason.** The pinned
  hashes held through both rewrites because the test geometry sits on
  pixel boundaries. A test with deliberately uneven corners showed that
  every derivative had been comparing two slightly different triangles.
- **Specs settle what "correct" means for the corners.** Which values a
  helper lane has, what `discard` does to the lanes around it, and
  whether coarse means one value per quad are all stated in D3D's
  definitions. The old code had quietly made different choices.
- **One decode for four pixels is a real gain on its own.** The speed-up
  was larger than the runs removed: in an interpreter, the cost per
  instruction is a large share of the total, and SIMD lanes share it.
