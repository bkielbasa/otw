---
title: "A buffer is a place, not a register: compute and geometry shaders in OTW's HLSL compiler"
date: 2026-12-11
issue: [193]
tags: [graphics, d3d11, testing]
description: "OTW's D3DCompile now compiles compute and geometry shaders. UAVs, structured buffers and group-shared memory became lazy places that turn into load, store and atomic instructions. Checking against vkd3d found a recursion that had been in the compiler from the start, and a test fake that read components the program never defined."
---

OTW runs Windows programs on its own kernel. Their Direct3D 11 is drawn by
a software interpreter of DXBC, the shader bytecode. Some programs ship
their shaders precompiled. Others compile HLSL at run time with
`D3DCompile`, and OTW has its own compiler for that
([an earlier post](2026-12-08-an-hlsl-compiler-for-angle.md)). Until now it
compiled only vertex and pixel shaders, which is all WebGL through ANGLE
needs. Any other target, such as `cs_5_0` or `gs_4_0`, got an error blob.

The interpreter could already run every stage. Compute and geometry
shaders compiled by vkd3d-shader are part of its tests. So the work was
all in the compiler: new types, a new kind of value, new declarations, and
a way to test them against vkd3d's output.

## Registers are values; buffers are places

The compiler keeps values symbolic for as long as it can. A value can be
a register with a swizzle, an immediate, a gather of components, a lazily
read constant-buffer array, or a choice between values made by a run-time
index. A compute shader adds a different kind of storage. A
`RWStructuredBuffer<S>`, a `RWTexture2D<float4>`, a `ByteAddressBuffer` and
`groupshared` memory have no registers at all. Reading one is an
instruction (`ld_structured`, `ld_uav_typed`, `ld_raw`), and so is writing
one (`store_structured`, `store_uav_typed`, `store_raw`).

So an element of a buffer became a new kind of value: a place. It records
which file and slot it is in (`u#`, `t#` or `g#`), plus an address. That
address is integer coordinates for a typed UAV, (structure, byte) for a
structured buffer or group-shared memory, and a byte offset for a raw
buffer. The value turns into an instruction only when it is used:

```mermaid
flowchart LR
    E["o[k].f.y"] --> A["o: u2, structured"]
    A -->|"[k]"| B["place: u2, structure k, byte 0"]
    B -->|".f"| C["place: u2, structure k, byte 4"]
    C -->|".y"| D["place: u2, structure k, byte 8"]
    D -->|"read"| L["ld_structured r0.x, k, l(8), u2.xxxx"]
    D -->|"written"| S["store_structured u2.x, k, l(8), value"]
    D -->|"InterlockedAdd"| T["atomic_iadd u2.x, (k, 8), value"]
```

A field adds its offset. Structured buffers pack every component in four
bytes with no padding, which is not how constant buffers pack them. A
swizzle of components in order from one (`.yz`) moves the byte offset on.
Any other swizzle reads the vector first. Indexing a `groupshared` array
picks the structure, and indexing an array inside a structure adds
`index * size` to the byte. Because a place is just another kind of value,
everything already written for values works on it. That covers struct
copies field by field, `+=`, `++` and out parameters. The `Interlocked*`
intrinsics need the place itself and not its value, so they take it as an
address operand: a gathered `(structure, byte)` pair for a structured
buffer.

Geometry shaders needed less. The primitive (`triangle V t[3]`) is an
array of the input structure, with registers allocated once and read as
`v[vertex][register]`. Each output stream is a fixed set of output
registers, starting from 0 for each stream. `Append` stores the vertex
there and emits it (`emit_stream m1` when there is more than one stream).
`RestartStrip` is `cut`. With several streams under `gs_5_0`, the output
signature is written as OSG5, which carries each element's stream.

## Testing against vkd3d, again

As for the vertex and pixel shaders, each HLSL test shader runs twice: once
compiled by OTW and once by vkd3d-shader (whose DXBC is in the tree). Both
run on the interpreter with the same inputs. For compute shaders, the test
compares memory, not outputs. A dispatch runs every thread group the way
the device does: one thread after another up to a barrier, then the next.
Afterwards, every typed UAV element and every buffer dword one compilation
wrote must be the same in the other. For geometry shaders, the test
compares the list of emitted vertices and cuts, output by output, by
semantic, on each stream.

The first run failed on `cs_image`. The image had the same number of
texels and the same values, but at different keys:

```
ours:   (u0, [11, 7, 7, 7]) -> [0.498, 1.0, 0.5, 1.0]
vkd3d:  (u0, [11, 7, 11, 11]) -> ...
```

A 2D UAV's address is a `uint2`. The `store_uav_typed` operand still has
four components, and the two compilers fill the last two with different
things: OTW repeats its last component (`.xyyy`), and vkd3d repeats its
first (`.xyxx`). Neither is wrong, because the hardware ignores those
components. The test's fake memory used all four as its key. This is the
same lesson as the
[`tri_ps` sampler fake](2026-12-08-an-hlsl-compiler-for-angle.md): a
differential test compares *defined* behaviour, so its fakes must not
read undefined components. The fake now keys a 2D UAV by x and y.

## A recursion that had always been there

One new test reads a matrix row picked at run time, with `k` from a
constant buffer:

```hlsl
float4x4 a = float4x4(1,2,3,4, 5,6,7,8, 9,10,11,12, 13,14,15,16);
o[0] = a[k];
```

A row picked at run time is a *select*: the four rows, plus the index
that picks one. When it is written, each choice gets its own `if`. When it
was read, though, the compiler called `materialize`, and `materialize`
made a temporary and stored the select into it. `store` begins by
materializing its value, and that value was the same select:

```mermaid
sequenceDiagram
    participant M as materialize(select)
    participant S as store(temp, select)
    M->>S: t = temp; store(t, select)
    S->>M: value = materialize(select)
    M->>S: t2 = temp; store(t2, select)
    Note over M,S: ...until the stack runs out
```

No shader had read a whole run-time-indexed row or vector before. ANGLE
indexes arrays in constant buffers and indexable temporaries, and those
are read through relative addressing, not selects. Compute shaders hit the
case at once, because writing to a buffer needs the value in a register.
A select is now read the same way it is written: a temporary, and for
each choice `if (index == k) temp = choice`.

## What it covers, and what it does not

Compute shaders (`cs_5_0`) cover `[numthreads]`, `SV_DispatchThreadID`,
`SV_GroupID`, `SV_GroupThreadID` and `SV_GroupIndex`. They also cover
typed UAVs (`RWTexture1D/2D/3D`, their arrays, `RWBuffer`),
`(RW)StructuredBuffer` of any structure, `(RW)ByteAddressBuffer` with
`Load2..4` and `Store2..4`, append and consume buffers and their counters,
`groupshared` scalars, arrays and structures, all eleven `Interlocked*`
forms, the six barriers, `GetDimensions`, and `texture[coord]`.

Geometry shaders (`gs_4_0`, `gs_5_0`) cover point, line, triangle and
adjacency inputs, point, line and triangle streams, several streams,
`SV_PrimitiveID` and `[instance(n)]` with `SV_GSInstanceID`. The texture
`Gather*` methods came along because the `cs_gather` test shader uses
them.

Hull and domain shaders are still refused. They need patch constant
functions, `InputPatch`/`OutputPatch` and the phase structure of a hull
shader's bytecode, and that is a separate piece of work. `cs_4_x`, a more
restricted model, is refused as well.
