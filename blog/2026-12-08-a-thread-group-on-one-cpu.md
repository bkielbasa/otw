---
title: "A thread group on one CPU: compute barriers as resumable interpreter states, and a tessellator built from rings"
date: 2026-12-08
issue: [149]
tags: [d3d11, graphics, emulation, testing]
description: "OTW's software Direct3D 11 now runs compute, hull and domain shaders and stream output. A GPU runs a thread group's threads side by side; OTW's DXBC interpreter runs them one after another, so a barrier became a place where a thread stops and is resumed later. The tessellator between the hull and domain shaders is built as concentric rings stitched together."
---

OTW runs Windows programs on its own kernel and draws their Direct3D 11 in
software: a DXBC bytecode interpreter runs the shaders, and a scanline
rasterizer draws what they produce. Until now it ran the vertex, geometry
and pixel stages. Issue #149 asked for the rest of what a feature level
11_0 device has: compute shaders with unordered access views (UAVs),
hull and domain shaders with the fixed-function tessellator between
them, stream output (a geometry shader writing its vertices back into
buffers), BC6H textures and anisotropic filtering.

Two of these do not fit an interpreter that runs one invocation at a time
from start to end: a compute shader's barrier, and the tessellator, which
is not a shader at all. This post is about both.

## The symptom: a barrier needs every other thread

A compute shader runs in thread groups. The test program written for the
issue, `D3D11CS.EXE`, uses groups of 8x8 threads; each group's first row
writes eight values into group-shared memory, then every thread waits at
a barrier and reads one of them back:

```hlsl
groupshared uint reds[8];

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID, uint3 local : SV_GroupThreadID, ...)
{
    if (local.y == 0)
        reds[local.x] = local.x * 32;
    GroupMemoryBarrierWithGroupSync();
    image[id.xy] = float4(reds[7 - local.x] / 255.0, ...);
}
```

vkd3d's compiler turns the barrier into one instruction, `sync_g_t`
("sync, group-shared memory, threads in group"). On a GPU the 64 threads
run at once and the hardware holds each at the barrier until all 64 got
there. OTW's interpreter runs one invocation on one CPU. If it ran thread
0 from start to end, thread 0 would read `reds[7]` before thread 7 had
written it: the picture's red channel would be whatever the memory held
before.

## The fix: stop at the barrier, resume later

The interpreter's main loop already kept its whole state in an
`Invocation` (registers, outputs, the program counter is a local). So
the change was to let `run` return early:

```rust
pub enum Run { Done, Barrier(usize) }
```

At a `sync` whose "threads in group" bit is set (bit 11 of the opcode
token), `run` returns `Run::Barrier(pc)` with the program counter of the
next instruction. The dispatcher keeps one `Invocation` per thread of the
group and runs them in rounds: every thread runs until it ends or reaches
a barrier; if any reached one, all are resumed from where they stopped,
and so on until none did.

```mermaid
sequenceDiagram
    participant D as dispatch (one group)
    participant T0 as thread 0
    participant T1 as thread 1..62
    participant T63 as thread 63
    participant G as group-shared memory
    D->>T0: run from 0
    T0->>G: reds[0] = 0
    T0-->>D: Barrier(pc 4)
    D->>T1: run from 0
    T1->>G: reds[1..7] = 32..224 (row 0 only)
    T1-->>D: Barrier(pc 4)
    D->>T63: run from 0
    T63-->>D: Barrier(pc 4)
    Note over D: round 2: all reached the barrier
    D->>T0: resume at 4
    T0->>G: read reds[7] = 224
    T0-->>D: Done
    D->>T1: resume at 4
    T1-->>D: Done
    D->>T63: resume at 4
    T63-->>D: Done
```

Two details made this correct rather than merely plausible:

- **Fresh starts only once.** Starting an invocation clears its
  temporaries; resuming must not, or the values a thread computed before
  the barrier are lost. `resume` takes a `fresh` flag that only the first
  round sets.
- **Barriers in divergent code still work.** HLSL forbids a barrier in
  code that only some threads of a group reach, but nothing stops a
  thread ending while others wait: a thread that returns is simply not
  resumed, and the rounds end when no thread stopped at a barrier.

Group-shared memory is a `Vec<u32>` per `dcl_tgsm_*` declaration, made
fresh per group and handed to every thread's run. The UAVs are taken out
of the resource table while the dispatch runs and put back after it, so
a shader can read and write them through `&self` bindings without the
resource table being borrowed twice. Atomics (`atomic_iadd`,
`atomic_umax`, ...) need no locking at all: only one thread runs at a
time.

The unit test pins it down without a VM: a dispatch of 3 groups over a
20x8 texture, then

```text
texel (0,0)  = [224,   0, 128, 255]   reds[7], written by thread 7 before the barrier
texel (7,5)  = [  0,   0, 128, 255]   reds[0]
texel (9,7)  = [192, 255, 128, 255]   second group: green
counts       = [192, 3]               64 threads x 3, InterlockedMax of the last group
```

Without the round-robin (each thread run to its end, the barrier
ignored) the first texel reads `reds[7]` while it is still 0, and the
test fails on its first assertion.

## The tessellator: rings, stitched

Between the hull shader and the domain shader sits a fixed-function unit
with no bytecode: given a domain (triangle, quad or isoline), a
partitioning and the tessellation factors the hull shader computed, it
produces points in the domain (u, v) and the triangles joining them. The
domain shader then runs once per point.

OTW's tessellator builds the domain as concentric rings. The outermost
ring follows the patch's edges, each side split into as many segments as
its edge factor says; the inner rings have two segments fewer per side,
from the inside factor; adjacent rings are stitched together with
triangles, and the innermost one is filled.

```mermaid
flowchart LR
    F["factors from the hull shader<br/>edges 8, 8, 8, 8 / inside 8, 8"] --> R0["ring 0: the edges<br/>8 segments per side"]
    F --> R1["ring 1: 6 per side"]
    R1 --> R2["ring 2: 4 per side"]
    R2 --> R3["ring 3: 2 per side"]
    R3 --> C["centre point"]
    R0 -- stitch --> R1
    R1 -- stitch --> R2
    R2 -- stitch --> R3
    R3 -- fill --> C
```

Stitching two rings whose sides have different segment counts walks both
at once and always advances the one whose next point comes first along the side, which
gives the fan of triangles a mismatched edge factor needs. Each triangle
is then turned to the winding the hull shader declared
(`triangle_cw` or `triangle_ccw`) by the sign of its area in the domain
plane, so the default rasterizer state, which culls back faces, keeps
them: the `D3D11TS.EXE` test program draws with it on purpose.

How do you tell a tessellated patch from two triangles in a test? The
domain shader of `D3D11TS.EXE` bulges the patch's top edge up by a
parabola, `0.4 * u * (1 - u)`. Two triangles would leave the edge
straight; the program checks a pixel above the straight edge in the
middle (inside the bulge: the patch's colour) and above the corners
(where the parabola is flat: the background).

Fractional partitioning (`fractional_odd`, `fractional_even`) is rounded
up to the next integer factor here, as integer partitioning does; the
real tessellator blends the two nearest factors so that a changing
factor morphs smoothly. A frame drawn once looks the same; an animation
of a changing factor pops instead of morphing (#184).

## Stream output: a primitive fits whole, or not at all

Stream output writes the vertices the last stage before the rasterizer
produced, primitive by primitive, into up to four buffers, at each
buffer's filled size, which the device keeps (it is what `DrawAuto`
later draws, and what `SOSetTargets` with an offset of -1 appends to). A
primitive is written only if it fits in every buffer of its stream; once
one does not, that stream writes nothing more in that draw, while the
other streams go on. The unit test with a buffer of 140 bytes and
32-byte vertices ends at 128 bytes: four whole vertices, the fifth
dropped.

One trap was in the API, not the pipeline: `D3D11_SO_DECLARATION_ENTRY`
holds a pointer (the semantic's name) between two 32-bit fields, so it is
24 bytes in a 64-bit program and 16 in a 32-bit one, with the three byte
fields after the semantic index. Both builds of the test program
(`D3D11SO.EXE`, `D3D11SO32.EXE`) declare the same streams and check the
same buffers.

## On the bare-metal kernel

The four test programs, `D3D11CS`, `D3D11SO`, `D3D11TS` and `D3D11TEX`,
64- and 32-bit, check their own frames through a staging copy and exit
with the number of checks that failed. Under the headless runner all
eight exit with 0. On OTW's own kernel (a QEMU VM, each program started
from the Run dialog and closed with Alt+F4) the serial log says the same
for each of them, for example:

```text
OTW kernel: running C:\D3D11TS.EXE (64-bit, 1 modules, 18226 imports) after 13 ms of loading
OTW kernel: D3D11TS.EXE exited with 0
```

The screenshots show the compute shader's checkerboard filling the
window, four triangles drawn by `DrawAuto` from what stream output wrote,
the two patches with their curved top edges, and the BC6H quads above
the two squashed strips: yellow with a point sampler, red with the
anisotropic one.

## What it teaches

- An interpreter that keeps all of an invocation's state outside its
  loop can run cooperative "threads" for free: a barrier is just a
  return with a resume point.
- When a test has to prove that a fixed-function unit ran, make its
  output impossible without it: a curve that two triangles cannot draw,
  a value that only a thread on the other side of a barrier could have
  written.
