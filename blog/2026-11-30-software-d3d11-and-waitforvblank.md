---
title: "A software Direct3D 11: a DXBC interpreter, a depth buffer that cleared to zero, and 55,719 WaitForVBlank calls"
date: 2026-11-30
issue: [7]
tags: [graphics, d3d11, opengl, firefox, performance]
description: "Building a software Direct3D 11: a DXBC interpreter, a float argument in XMM3, depth 1.0 overflowing in f32, and a WaitForVBlank that returned at once."
---

OTW draws everything on the CPU into a linear framebuffer. The first step
toward programs that need OpenGL or Direct3D was a software path, like
Microsoft's WARP: a rasterizer shared by `opengl32.dll` (OpenGL 1.1 with
WGL) and a Direct3D 11 device for 64-bit programs. Three findings from that
work are worth sharing: how the shaders run, two bugs that made a correct
pipeline draw nothing, and what happened when Firefox found a DXGI factory.

## Interpreting DXBC

Direct3D 11 programs hand the driver shader bytecode in a DXBC container,
compiled offline from HLSL. OTW's device runs it with an interpreter
(commit 70ca488):

- Shader model 4.0 to 5.0 programs are decoded **once** from the container
  (signatures `ISGN`/`ISG1`, `OSGN`/`OSG5`/`OSG1`, program `SHDR`/`SHEX`)
  into instructions with resolved operands: register file, indices with
  relative addressing, swizzles, neg/abs modifiers, immediates, and linked
  jump targets.
- They then run per vertex or per pixel over an `Invocation` that keeps its
  registers, so a run allocates nothing.
- Executed: float, integer, bit and conversion instructions, `if`/`else`,
  loops, `switch`, subroutines, `discard`, texture sampling (`_l`, `_b`,
  `_d`, `_c`, `_c_lz`), `ld`, `resinfo`, the immediate constant buffer and
  indexable temporaries. Derivatives are 0. Doubles, UAVs, atomics, gather,
  geometry-shader emits, hull/domain phases and interfaces are decoded but
  fail when reached.

The tests run shaders compiled from HLSL with vkd3d's compiler, with known
inputs, plus hand-built containers. The rest of the pipeline (commit
5b3b969) fetches vertices through the input layout, links vertex and pixel
shader signatures by semantic, and does depth, stencil, blending and writes
in each target's format. The rasterizer clips in homogeneous space against
all six planes, uses a 1/256-pixel grid with exact integer edge functions
and the top-left fill rule (shared edges drawn once), and interpolates
perspective-correctly.

The test programs (`GLTRI.EXE`, `GLTRI32.EXE`, `D3D11TRI.EXE`) were built
with clang, lld-link and llvm-dlltool, no Windows SDK; the D3D11 one is
written against the real `d3d11.h` and its shaders compiled to DXBC by
vkd3d. Each checks its own frame and the tests also look for the presented
frame in the window.

## Two reasons nothing was drawn

Running the D3D11 test program against the real API found two bugs that a
pure unit test of the pipeline could not have, as the commit message
records.

**The fourth argument is in XMM3.**
`ID3D11DeviceContext::ClearDepthStencilView(view, flags, depth, stencil)`
is a COM method, so `this` is the first argument. On x64 that makes
`depth`, a `FLOAT`, the **fourth** argument, passed in `XMM3`, not in a
general-purpose register. OTW reads each function's arguments by its
signature (floats and doubles from x64's XMM registers, doubles as two
slots on 32-bit stacks), and getting this place right was one of the fixes.

```mermaid
flowchart LR
    subgraph CALL["ClearDepthStencilView, as a COM call on x64"]
        A1["1: this"] --> R1["RCX"]
        A2["2: view"] --> R2["RDX"]
        A3["3: flags"] --> R3["R8"]
        A4["4: depth, FLOAT"] --> R4["XMM3, not R9"]
        A5["5: stencil"] --> R5["stack"]
    end
    R4:::hot
    classDef hot stroke:#c00,stroke-width:2px
```

**1.0 does not fit in 24 bits, in f32.** The depth buffer was
`D24_UNORM_S8_UINT`. Converting depth 1.0 to a 24-bit UNORM means
`1.0 * 16777215 + 0.5`, truncated. Computed in `f32`, that sum is not
representable: 16777215 is exactly representable (it needs 24 significant
bits, which is all an `f32` has), but 16777215.5 is not, and it rounds up
to 16777216, which is `0x1000000`. The 24 depth bits become zero and the
carry lands in the stencil byte. The depth buffer cleared to 0, and
nothing was drawn. The conversion is
now done in `f64`:

```rust
// In f64: 24 and 32 bits are past an f32's precision (1.0
// would round up past the channel's maximum).
Kind::Unorm => (f64::from(f.clamp(0.0, 1.0)) * f64::from(max) + 0.5) as u32,
```

and `format.rs` has a test that writing depth 1.0 next to stencil `0x5A`
gives the bytes `[0xFF, 0xFF, 0xFF, 0x5A]`.

```mermaid
flowchart TD
    D["ClearDepthStencilView: depth 1.0, D24_UNORM_S8_UINT"] --> F32["in f32:<br/>1.0 * 16777215 + 0.5"]
    D --> F64["in f64 (the fix):<br/>1.0 * 16777215 + 0.5 = 16777215.5"]
    F32 --> R["16777215.5 is not representable:<br/>rounds to 16777216 = 0x1000000"]
    R --> B1["depth bits 0x000000,<br/>carry into the stencil byte"]
    B1 --> X["depth buffer cleared to 0:<br/>nothing drawn"]
    F64 --> T["truncated: 16777215 = 0xFFFFFF"]
    T --> B2["bytes FF FF FF, then the stencil<br/>(0x5A in format.rs's test)"]
```

## Firefox and WaitForVBlank

With the device in place, `CreateDXGIFactory1` succeeded for Firefox for the
first time. Firefox still created no D3D11 device (it renders as it did with
Direct3D off), but it does take its **vsync** from DXGI: its vsync thread
calls `IDXGIOutput::WaitForVBlank` in a loop.

OTW's first `WaitForVBlank` returned at once. Measured on bare metal over a
three-minute session, Firefox called it **55,719 times**, spinning a
processor. After the fix (commit f1c440b), which sleeps until the next
60 Hz blank as `DwmFlush` does, the same session made **747 calls**.

```mermaid
sequenceDiagram
    participant V as Firefox's vsync thread
    participant O as OTW's IDXGIOutput
    alt before f1c440b: 55,719 calls in three minutes
        loop spinning a processor
            V->>O: WaitForVBlank
            O-->>V: returns at once
        end
    else after: 747 calls in the same session
        loop
            V->>O: WaitForVBlank
            Note over O: sleeps until the next 60 Hz blank
            O-->>V: returns at the blank
        end
    end
```

Firefox otherwise behaved as with Direct3D off (`OTW_NO_D3D11=1`): the page
drew and scrolled the same.

WebGL in Firefox is still to come: it needs ANGLE's HLSL compiler
(`D3DCompile` in `d3dcompiler_47.dll`, which Firefox does not ship).

## What it teaches

- **A function that is "allowed to return immediately" may be a clock.**
  `WaitForVBlank` is a pacing primitive; returning at once turned it into a
  busy loop costing a CPU.
- **Float arguments have their own registers.** In the x64 calling
  convention a `float` in position four goes in `XMM3`; any thunk layer
  that reads arguments generically must know the signature.
- **Full-scale UNORM conversions overflow in single precision.** For 24-
  and 32-bit channels, `1.0 * max + 0.5` in `f32` rounds past `max`.
  Packing depth and stencil into one word turns that into a cleared depth
  buffer and a corrupted stencil.
