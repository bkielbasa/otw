---
title: "Three runs for one pixel: slicing a pixel shader down to its derivatives"
date: 2026-12-10
issue: [260, 251]
tags: [graphics, d3d11, firefox, performance, profiling, testing]
description: "OTW's Direct3D 11 interpreter ran every WebRender pixel shader three times per pixel, twice only to learn what its quad neighbours would feed into ddx, ddy and Sample. A liveness pass now cuts each shader down to the instructions those derivatives need. The box-shadow shader's neighbour runs went from 269 instructions to 63, and the pixels did not change by a single bit."
---

OTW runs Direct3D 11 in software. Shaders arrive as DXBC bytecode, are
decoded once into a compact instruction list, and are interpreted per
vertex and per pixel. With Firefox's GPU process on, WebRender draws each
frame into 512 × 512 picture-cache tiles. In the last round (#255) those
draws took 0.7 to 1.2 s each on a 4-CPU VM, even with the pixel stage
split across all processors. That works out to about 3 µs per pixel, and
the page updated about once every few seconds.

## A benchmark that doesn't need Firefox

A Firefox run on the VM takes about ten minutes and the numbers are noisy.
So the first step was a benchmark that runs the same work in a unit test.
OTW's `OTW_DUMP_HLSL` had already captured the HLSL that Firefox's ANGLE
hands to `D3DCompile`. Two of WebRender's pixel shaders went into the test
data:

- `brush_image`: an antialiased edge (`ddx`/`ddy` of the local position)
  and a texture `Sample`, 78 DXBC instructions as OTW's HLSL compiler
  emits them;
- a box-shadow clip: a `Sample`, `ddx`/`ddy` of the shadow position, then
  four rounded-corner distance tests, 269 instructions.

The test compiles each shader with OTW's own HLSL compiler. It adds a
small vertex shader that feeds every `TEXCOORDn` a flat value plus a slope
times the local position, sets WebRender's blend (One, InvSrcAlpha), and
draws one quad over a 512 × 512 target on one processor:

```
[bench] brush_image: 512x512 one processor 597.6 ms (2.280 us a pixel)
[bench] box_shadow:  512x512 one processor 1869.6 ms (7.132 us a pixel)
```

That's on the Mac's (M5) profiling build. The VM is slower by about the
ratio its draws showed, so these are the same 3 µs-a-pixel draws, now
reproducible in a few seconds.

## Where the runs go

Both shaders take derivatives: `ddx`, `ddy`, and `Sample`, whose mip level
comes from the derivatives of its coordinate. A GPU gets derivatives for
free, because it shades pixels in 2 × 2 quads in lockstep and subtracts
neighbouring lanes. OTW's interpreter shades one pixel at a time. To get
`ddx(v)` for pixel P, it first runs the shader for P's horizontal
neighbour and then for its vertical one. These runs are in *record* mode:
at every derivative point they store the value, and they throw their
outputs away. Then P's own run subtracts the recorded values:

```mermaid
sequenceDiagram
  participant R as rasterizer
  participant I as interpreter
  R->>I: neighbour (x^1, y): whole shader, record derivative points
  I-->>R: [ddx arg, ddy arg, Sample coord]
  R->>I: neighbour (x, y^1): whole shader, record derivative points
  I-->>R: [ddx arg, ddy arg, Sample coord]
  R->>I: pixel (x, y): whole shader, differences with the records
  I-->>R: colour
```

So every pixel ran the whole program three times, and two of those runs
were only there for three or four values. In the box-shadow shader those
values are computed in the first dozen instructions. The rest (the corner
tests, the `rsqrt`, the colour) is computed twice per pixel and then
thrown away. Every record run also allocated a fresh `Vec` for its values.

## The helper program

The fix is a classic compiler pass: dead-code elimination, with the
derivative points as the only outputs that count. When a pixel shader is
parsed, OTW now builds a second, *helper* program for the record runs:

1. **Roots.** Keep every derivative point (`deriv_rt*`, `sample`,
   `sample_b`, `sample_c`) and everything that ends a run early (`ret`,
   `retc`, `discard`). An early end changes which derivative points a run
   reaches.
2. **Liveness.** Run backwards over the program's control-flow graph,
   built from the jump targets the decoder already linked. A register
   component is live if a kept instruction may read it later on some path.
   Masked writes kill only the components they write. Writes through a
   relative index and the indexable temporaries `x#` never kill anything.
3. **Keep the writers.** An instruction that writes a component that is
   live after it is kept, and its sources become live. Repeat until
   nothing changes.
4. **Keep the flow around kept code.** An `if`/`else`/`endif`, a loop
   with its `break`s and `continue`s, or a switch with its cases is kept
   only when something inside it is kept. Its condition is then a root.
   This step went back into the fixed point after the first version: with
   every `if` kept, the box shadow's corner tests stayed in the helper
   (225 of 269 instructions). With this step it keeps 63.
5. **Samples nobody reads.** A kept `sample` whose result is dead only has
   to record its coordinate. In the helper it becomes `deriv_rtx null,
   coord`, which records the same value and touches no texture.

The kept instructions are copied in order, and the decoder's own `link`
pass recomputes all the jump targets, so the helper is an ordinary
program.

```mermaid
flowchart LR
  subgraph whole["box shadow: 269 instructions"]
    A["load varyings"] --> D["ddx/ddy(local pos),<br/>Sample coord"]
    D --> S["Sample"]
    S --> C["four corner tests<br/>(if × 4, dot, rsqrt)"]
    C --> O["colour, flags"]
  end
  subgraph helper["helper: 63 instructions"]
    A2["load varyings"] --> D2["ddx/ddy(local pos)"]
    D2 --> R2["deriv_rtx null, coord<br/>(the Sample, recorded only)"]
  end
```

### Why the records can't change

Every value a kept instruction reads comes from the same kept writer as
in the whole program. A dropped instruction never writes something a kept
one reads later, or it would have been kept. That covers everything
except leftovers. OTW keeps an invocation's registers between runs, so a
program that reads a register before writing it sees whatever the
previous run left there. Liveness finds those registers too: they are the
temporaries live at the program's first instruction.

The first version of the pass gave such programs no helper. A survey of
the 13 pixel shaders one Firefox session compiled showed what that cost:
WebRender's gradient shader (464 instructions) was one of them. ANGLE
fills its `float4[2]` arrays in loops, `x6[r0.x] = ...`, and a write
through a relative index may hit any element, so the analysis can't see
that the whole array is written before it is read.

The fix is to treat the leftovers as live where a run ends (at `ret`,
`retc` and `discard`). The helper then also keeps every instruction that
writes them, and a helper run leaves them exactly as a whole run would.
The next run, whole or helper, reads the same leftovers as before. The
gradient's helper keeps 343 of its 464 instructions. As a last check, the
helper may read no leftovers the whole program doesn't. Programs with
subroutines, interfaces, UAVs or opcodes the pass doesn't know get no
helper, and run whole as before.

```mermaid
flowchart LR
  subgraph before["leftovers: no helper"]
    E1["entry: x6 live<br/>(read before written?)"] --> N1["run the whole<br/>program three times"]
  end
  subgraph after["leftovers live at the exits"]
    E2["entry: x6 live"] --> K["keep every write to x6<br/>and what it reads"]
    K --> X["ret / discard:<br/>x6 live"]
  end
```

## Pinning "bit-identical"

The goal was that the output does not change by a single bit, so the
tests check exactly that:

- The pipeline test draws both WebRender shaders into a 72 × 72 target,
  on one processor and in bands on four. It compares an FNV hash of the
  target with the hash **the old code drew** (taken before the change).
  The 512 × 512 benchmark hashes match too.
- An interpreter test runs every pixel shader in the test data plus three
  WebRender ones (image, box shadow, gradient) on 300 pseudo-random inputs (floats, and the 0/1/2 that
  WebRender's flags take). Each input goes through both the whole program
  and the helper. The test compares the recorded values bit for bit, then
  the outputs of the pixel's own run that uses them.
- A hand-assembled shader reads `r1` before writing it, and writes it
  only for that read, not for the derivative. Its helper must keep the
  write, and 300 rounds of helper and whole runs on one invocation must
  give what whole runs alone give.

## The other costs

Three smaller per-pixel costs went away in the same pass:

- The lists of recorded values are recycled inside the invocation, so a
  pixel's three runs allocate nothing.
- `Binds::constant` looked up the constant buffer's resource in the
  device's resource map on **every** `cb#[]` read, and `sample`/`ld` did
  the same for the view. A draw now resolves both once.
- The output merger compared each output's semantic name with
  `"SV_Target"` for every pixel. It now finds the colour outputs once per
  band.

A separate problem from #251 was also fixed:
`CopySubresourceRegion` cloned the whole source resource, every mip and
array slice, to copy a box out of it. `CopyResource` called that once per
subresource, so a texture with n subresources was cloned n times. The copy
now collects only the box's rows. It still reads them before writing,
because a copy may stay within one resource and overlap itself.

## Numbers

512 × 512, one processor, profiling build on the Mac:

| shader | before | after | helper |
|---|---|---|---|
| brush_image | 598 ms, 2.28 µs/pixel | 408 ms, 1.56 µs/pixel | 41 of 78 instructions |
| box shadow | 1870 ms, 7.13 µs/pixel | 932 ms, 3.56 µs/pixel | 63 of 269 instructions |

The box shadow is twice as fast: its two record runs now cost a quarter
of a whole run each. For `brush_image` the gain is smaller, because its
derivative points need about half the program.

The VM numbers are rougher. The setup was 4 CPUs and Firefox 161 on a
page with a WebGL cube, for five minutes, with every draw over a
threshold logged. The build host was shared with other jobs (load
average 13 to 17), and the WebGL frame count after four minutes of the
same build ranged from 36 to 133 across runs. The #255 baseline run
logged only draws over 500 ms, so it can't show how many tiles were
faster than that.

| 512 × 512 tile draws | #255 | after, run 2 | after, run 3 |
|---|---|---|---|
| logging threshold | 500 ms | 100 ms | 100 ms |
| draws logged | 63 | 193 | 211 |
| fastest | 560 ms | 110 ms | 102 ms |
| under 500 ms | (not logged) | 121 (63%) | 114 (54%) |
| median of those over 500 ms | 723 ms | 738 ms | 944 ms |

Run 2 is the first two commits; run 3 adds the gradient's helper.

```mermaid
xychart-beta
  title "512x512 tile draws in run 2 (count per 100 ms bucket)"
  x-axis ["100", "200", "300", "400", "500", "600", "700", "800+"]
  y-axis "draws" 0 --> 70
  bar [36, 20, 60, 5, 4, 12, 49, 7]
```

The tiles now split into two groups. One group falls to 100–350 ms; that
matches the image and box shadow shaders' gains, though the log doesn't
name the shader. The other stays at the old ~735 ms. The gradient shader
is in that slow group: its helper still keeps 74% of the program (#292).
And every shader still runs three times per pixel. Running a 2 × 2 quad at
once, as hardware does, would remove the extra runs entirely (#293).

## What it teaches

- **Look at how many times the code runs before you look at how fast it
  runs.** The interpreter's per-instruction cost was never the main
  problem. Two thirds of its runs computed values nobody read.
- **A derivative is a dependency, not a pixel.** A neighbour's run only
  has to produce the arguments of `ddx` and `Sample`. A backwards
  liveness pass finds exactly those instructions, the same way a compiler
  finds dead code.
- **State that survives between runs is part of the program's input.**
  Liveness at the entry point names the registers a run reads from the
  last one. Making those live at every exit turns them into one more
  root of the slice, instead of a reason to give up.
- **Pin "unchanged" with the old program's output.** Hashes taken from
  the code *before* the change, and a differential test of the whole
  program against the slice on random inputs, are what make "faster and
  bit-identical" a claim you can check.
