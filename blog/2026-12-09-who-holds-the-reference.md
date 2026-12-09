---
title: "Who holds the reference: what a Direct3D 11 context keeps alive, and a depth bias in steps of the buffer"
date: 2026-12-09
issue: [242, 223]
tags: [d3d11, graphics, memory, testing]
description: "OTW's Direct3D 11 context remembered what a program bound without holding a reference, so a shader released right after VSSetShader came back from VSGetShader as a freed object, and a buffer released after IASetVertexBuffers drew nothing. Fixing it showed that views never let go of their textures either. And the rasterizer's DepthBias, which OTW ignored, turns out to count steps of the depth buffer: a fixed size for UNORM depth, the float's own step for float depth."
---

OTW runs Windows programs on its own kernel, and draws their Direct3D 11
on a software device. Two gaps in that device were found while working on
other things: the immediate context's bindings held no references (#242),
and the rasterizer state's depth bias was read from the program and then
never used (#223).

## A pointer the context only remembered

Every Direct3D object is a COM object with a reference count. The program
gets one reference from `Create*`, and when the count reaches zero the
object is gone. The part that is easy to miss is that **the device context
is a holder too**: Direct3D 11 AddRefs every object a `*Set*` call binds,
and releases it when the slot is bound to something else, when
`ClearState` runs, or when the device goes away. So this is a perfectly
legal (and common) program:

```c
ID3D11Device_CreateVertexShader(device, code, size, NULL, &vs);
ID3D11DeviceContext_VSSetShader(context, vs, NULL, 0);
ID3D11VertexShader_Release(vs);          /* the context still holds it */
...
ID3D11DeviceContext_Draw(context, 3, 0); /* draws with vs */
ID3D11DeviceContext_VSGetShader(context, &again, NULL, NULL); /* again == vs, AddRef'd */
```

OTW's context kept a map from `(slot, index)` to the object's address, and
nothing else: `remember` stored the pointer, the `Get*` methods handed it
back with an AddRef. When the program released its last reference the
object left OTW's object table (and a buffer's or texture's data left the
resource table), but the context's map still had the address:

```mermaid
sequenceDiagram
    participant P as Program
    participant C as Context (OTW, before)
    participant T as Object table
    P->>T: CreateBuffer (refs 1)
    P->>C: IASetVertexBuffers(vb)
    Note over C: remembers vb, no AddRef
    P->>T: Release(vb): refs 0, buffer and its bytes freed
    P->>C: Draw
    Note over C: the vertex buffer's resource id finds nothing: nothing drawn
    P->>C: IAGetVertexBuffers
    C-->>P: vb (a freed object)
```

How this goes wrong depends on the slot. For state objects (blend,
rasterizer) the pipeline had already copied what it needed, so draws
worked and only a later `Get` returned a dead pointer. For buffers and
textures the pipeline keeps the resource's id, and the resource had been
freed with its object, so the draw silently had no vertices, no constants
or no render target. #217 had added a stopgap for class instances
(`*GetShader` wrote NULL for an instance released since).

The fix is one function. `remember`, which every `*Set*` method already
called, now AddRefs the new object and releases the one the slot held
before, new before old, so binding an object again into its own slot
never drops it to zero. The class instances a `*SetShader` call binds get
the same treatment. `ClearState` releases everything the context holds,
and so does the device going away (once both the device and its immediate
context are at zero).

```mermaid
stateDiagram-v2
    [*] --> Created: Create* (refs 1, the program's)
    Created --> Bound: *Set* (refs 2)
    Bound --> HeldByContext: program Release (refs 1)
    HeldByContext --> HeldByContext: *Get* then Release (refs 2, then 1)
    HeldByContext --> Freed: slot rebound, ClearState, or device and context released (refs 0)
    Bound --> Created: slot rebound (refs 1)
    Created --> Freed: program Release (refs 0)
```

### The leak that was hiding behind it

With the context releasing what it held, the unit test that binds four
views of one texture, releases everything and calls `ClearState` expected
the texture to be gone. It was not. `CreateRenderTargetView` and its
siblings AddRef the resource (as Direct3D does: a view keeps its resource
alive), but `release` of a view went to the generic branch that only
removed the view itself. The texture's count never came back down, so
**every buffer or texture that ever had a view was never freed**: every
render target, every shader resource, every depth buffer, for the life of
the process. A view at zero now releases its resource, as the DXGI side of
a resource and its keyed mutex already did.

This mattered more once the context held references: before, objects
died early (wrong, but it bounded memory); now they live exactly as long
as Direct3D says, and the views' missing release would have been the only
thing standing between a long-running WebGL page and its textures being
freed.

## DepthBias counts steps of the depth buffer

`D3D11_RASTERIZER_DESC` has three depth bias fields that OTW read and
dropped: `DepthBias` (an integer), `SlopeScaledDepthBias` and
`DepthBiasClamp`. Shadow maps use them to push the occluder's depth back
so a lit surface does not shadow itself ("shadow acne"), and decals use a
negative bias to draw over a coplanar surface.

OTW's rasterizer already had OpenGL's polygon offset from #211: a constant
added to a triangle's window depth and a factor times the triangle's depth
slope, max(|dz/dx|, |dz/dy|). Direct3D's formula, from its functional spec,
is the same shape with two twists:

| Depth buffer | Bias |
|---|---|
| UNORM (D16, D24) | `DepthBias * r + SlopeScaledDepthBias * MaxDepthSlope`, r = 1/(2^n - 1), the smallest step above 0 |
| float (D32_FLOAT) | `DepthBias * 2^(exponent(max z of the primitive) - 23) + SlopeScaledDepthBias * MaxDepthSlope` |
| then | `DepthBiasClamp > 0`: at most it; `< 0`: at least it; `0`: no clamp |

The float case is the surprising one: an integer `DepthBias` means "this
many steps of the float at the primitive's largest depth". A triangle
reaching z = 0.8 (exponent -1) moves 1000 steps of 2^-24; one that stays
under 0.5 moves 1000 steps of 2^-25, half as far. That keeps the bias the
same number of representable depth values whatever the depth, which is
what a float buffer needs to separate two surfaces.

The rasterizer's `Setup` gained `float_bias` (the constant counts float
steps) and `bias_clamp`, and the bias moved into one function,
`depth_offset`, used for triangles (with their slope) and by the Direct3D
pipeline for lines and points (constant only: they have no slope). The
step of the float is computed from its bits, no `powi`, since the same
code runs on the bare-metal kernel:

```rust
pub fn float_step(z: f32) -> f32 {
    // 2^(e - 23): a biased exponent field 23 lower, or a denormal.
    let power = ((z.to_bits() >> 23) & 0xFF).max(1) as i32 - 23;
    if power >= 1 { f32::from_bits((power as u32) << 23) } else { f32::from_bits(1 << (power + 22)) }
}
```

One more rule came along: after the bias, Direct3D clamps the depth to the
viewport's `[MinDepth, MaxDepth]`, not to [0, 1] as OTW did. With a
viewport of 0..0.5 a biased fragment at 0.56 is written as 0.5.

## How it is checked

Unit tests pin each behaviour on OTW's code alone: a shader released after
`VSSetShader` comes back from `VSGetShader`; every slot kind (constant
buffers, samplers, vertex and index buffers, input layout, stream-output
targets, blend, depth-stencil and rasterizer states) keeps its object
alive until unbound; views keep their texture and `ClearState` frees the
lot; a tilted quad's depth moves by exactly its slope, clamps either way,
and moves `100/65535` in D16, `100/16777215` in D24 and `1000 * 2^-24` in
D32_FLOAT.

D3D11TRI, the test program built against the real `d3d11.h`, now releases
everything it bound before it draws and checks that `VSGetShader` gives
its shader back, and draws its far green quad again 0.5 nearer: clamped to
0.3 it stays behind the magenta quad at 0.2, and unclamped, in a scissor
rectangle, it comes in front.

## What it teaches

A reference count is a statement about who may still use an object, and
in Direct3D the context is one of the users. Code that hands out pointers
it does not hold works until a program does the legal thing of letting go
early. And a leak can hide behind a use-after-free: as long as objects
died too soon, nobody noticed that some never died at all.
