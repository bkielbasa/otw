---
title: "D3DReflect: parts that are not COM objects, a pointer that is never null, and a buffer that is a cbuffer"
date: 2026-12-11
issue: [193]
tags: [graphics, d3d11, testing]
description: "ID3D11ShaderReflection hands out constant buffers, variables and types through interfaces with no IUnknown, and never a null pointer. OTW now reads a shader's RDEF chunk, writes one for the shaders it compiles, and checks both against vkd3d-shader's."
---

Engines that bind shader parameters by name do not hard-code register
numbers. They compile a shader, call `D3DReflect` on the bytecode, and ask
the reflection where `ViewProjection` or `DiffuseTexture` ended up. Until
now OTW's `D3DReflect` returned `E_NOTIMPL`. ANGLE, the GL ES layer under
Firefox's WebGL, never calls it, but other programs do. This post is about
what the call has to return and three details of it that are easy to get
wrong.

## Where the answers are: the RDEF chunk

A DXBC container is a list of tagged chunks. The program is `SHDR` or
`SHEX`, the input and output signatures are `ISGN` and `OSGN`, and the
reflection data is `RDEF`. `RDEF` has a header, an array of bindings and an
array of constant buffers. Each buffer points at its variables, each
variable at its type, and each struct type at its members. All the names
sit in a string pool, addressed by byte offsets from the start of the
chunk.

```mermaid
flowchart LR
    H["header: counts, offsets, target, flags, creator; RD11 sizes from model 5"]
    H --> B["bindings: name, input type, return type, dimension, samples, slot, count, flags"]
    H --> C["constant buffers: name, variables, size, flags, kind"]
    C --> V["variables: name, offset, size, flags, type, default; textures and samplers from model 5"]
    V --> T["types: class, kind, rows, columns, elements, members; a name from model 5"]
    T --> M["members: name, type, offset"]
    M --> T
```

Shader model 5 changes the layout without changing the version field's
place. After the creator offset comes the tag `RD11` and the sizes of every
record kind (60, 24, 32, 40, 36 and 12 bytes). Variables gain four words
(first texture, texture count, first sampler, sampler count), and types gain
five, the last of them the type's name (`float4x4`, `uint2`). A parser that
reads model 5 records with model 4 strides reads garbage.

The tree already held 25 shaders compiled by vkd3d-shader, used by the
interpreter's tests, and every one has an `RDEF` chunk. They are the
reference. One unit test parses each chunk, writes it back with OTW's
writer, parses the result again and expects the same data. Other tests check
fields against the HLSL source. `vs_transform`'s `world_view_proj` is a
`float4x4` at offset 0, 64 bytes, of class 3 (a matrix stored by columns).
`cs_image`'s `RWTexture2D<float4>` is input type 4 (a RW typed UAV) at u0.

## Detail 1: the parts are not COM objects

`ID3D11ShaderReflection` is an ordinary COM interface. The things it hands
out are not. `ID3D11ShaderReflectionConstantBuffer`,
`ID3D11ShaderReflectionVariable` and `ID3D11ShaderReflectionType` in
`d3d11shader.h` have no `IUnknown`. Their vtables start directly with
`GetDesc`, and nobody releases them. They belong to the reflection and die
with it.

OTW's Direct3D objects are all built the same way: a vtable of thunks
named `D3D_<Kind>_<Method>`, with `QueryInterface`, `AddRef` and `Release`
first. Used as they are, those vtables would put a reflection
variable's `GetDesc` in slot 3. The program would call slot 0 and get
`QueryInterface`. So a kind now says whether it has `IUnknown`. The three
part kinds do not, and their vtables have 3, 4 and 11 entries. A unit test
pins each vtable's length and the positions programs call, such as
`GetThreadGroupSize` at 20 and `GetMemberTypeName` at 3.

```mermaid
flowchart TB
    subgraph R["ID3D11ShaderReflection (refcounted)"]
        r0["0 QueryInterface"] --- r1["1 AddRef"] --- r2["2 Release"] --- r3["3 GetDesc"] --- r4["4 GetConstantBufferByIndex"] --- rn["... 21 GetRequiresFlags"]
    end
    subgraph C["...ConstantBuffer (no IUnknown)"]
        c0["0 GetDesc"] --- c1["1 GetVariableByIndex"] --- c2["2 GetVariableByName"]
    end
    subgraph V["...Variable (no IUnknown)"]
        v0["0 GetDesc"] --- v1["1 GetType"] --- v2["2 GetBuffer"] --- v3["3 GetInterfaceSlot"]
    end
    R -- "made with it, freed with it" --> C
    C --> V
```

OTW makes every part when the reflection is made, once each. Asking for
the same buffer by index and by name returns the same pointer, and
releasing the reflection removes all its parts and frees their name
strings.

## Detail 2: never a null pointer

Programs write `refl->GetConstantBufferByName("PerFrame")->GetDesc(&d)`
without checking the pointer in the middle. Windows supports that. A name
or index that is not there returns a valid, invalid part. Its `GetDesc`
fails with `E_FAIL`, and the children you ask it for are invalid parts too.
OTW makes one invalid buffer, one invalid variable and one invalid type per
reflection, linked to each other. A test walks
`GetConstantBufferByName("Nope")` to `GetVariableByIndex(0)` to `GetType()`
and expects `E_FAIL` at each `GetDesc`, never a crash.

## Detail 3: a structured buffer is described as a constant buffer

`RWStructuredBuffer<Particle>` is a resource, so it gets a binding. Its
element type has to be described somewhere, and RDEF has no field for it on
a binding. fxc and vkd3d both add a constant buffer with the resource's
name, of kind 3 (`D3D_CT_RESOURCE_BIND_INFO`), holding one variable called
`$Element` of the element's type. The binding's `NumSamples` field carries
the stride. A reflection of `cs_image` shows exactly that: a binding
`counts` (input type 6, stride 4) and a "constant buffer" `counts` with
`$Element` of type `uint`.

The element's members are not laid out by constant buffer rules. In a
cbuffer, `struct { float3 position; float2 uv; float life; }` puts `uv` at
16, because a vector may not cross a 16-byte register. In a structured
buffer every component is four bytes and nothing is padded, so `uv` is at
12 and the stride is 24. OTW's compiler places the members by the rule
of the place they live in. A test pins both layouts.

## Writing it, and checking it against vkd3d

The shaders OTW compiles now carry an `RDEF` of their own, so `D3DReflect`
also works on blobs OTW produced. The compiler records every cbuffer
variable (with its packed offset and size) and every resource it declares.
It marks a variable used (`D3D_SVF_USED`) only when the program reads one of
its registers. The bindings come out in fxc's order: samplers, shader
resources, UAVs, constant buffers.

The check is the one the compiler's tests already use. OTW compiles the
same HLSL that vkd3d compiled. Both RDEF chunks are reflected and compared,
binding by binding and variable by variable: input type, return type,
dimension, slot, count, stride, offsets, sizes, the used flag, type
shapes, and from model 5 the type names. The only field left out is a
texture binding's flags. vkd3d sets 13 for a `float4` texture, where 12
(four components) is what the component count alone gives.

## What it teaches

- Reflection is a data format more than an API. Once the chunk parses
  and round-trips against a second compiler's output, the COM layer is a
  thin view over it.
- Read the header (`d3d11shader.h`) for the inheritance, not only the
  method list. An interface with no `IUnknown` changes every slot number.
- "Never null" is part of the contract. Code written against Windows
  chains calls through results it never checks.
