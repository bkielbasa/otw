---
title: "D3DCompile without d3dcompiler_47: an HLSL compiler that inlines everything, checked against vkd3d"
date: 2026-12-08
issue: [64]
tags: [graphics, d3d11, firefox, testing]
description: "WebGL in Firefox goes through ANGLE, which turns GLSL into HLSL and hands it to d3dcompiler_47.dll's D3DCompile, a DLL Firefox does not ship. OTW now compiles HLSL to DXBC itself: every function is inlined, every bool is a mask, each shader is run next to vkd3d's compilation of it, and Firefox's own ANGLE draws through it."
---

OTW runs Windows programs on its own kernel and draws their Direct3D 11
with a software interpreter for DXBC, the shader bytecode that `fxc` and
`D3DCompile` produce. That covers programs that ship their shaders
precompiled. Firefox does not. Its WebGL goes through ANGLE
(`libEGL.dll`, `libGLESv2.dll`), which translates each GLSL ES shader to
HLSL text at run time and compiles that with `D3DCompile`, from
`d3dcompiler_47.dll`. That DLL is part of Windows, so Firefox does not
bring it. A `grep` over `libGLESv2.dll`'s imports shows that ANGLE uses
exactly two of the DLL's functions: `D3DCompile` and `D3DDisassemble`.
It does not use `D3DReflect`. ANGLE gets its uniform layout from its own
translator, not from the compiled blob.

So OTW needed an HLSL compiler.

## Where the compiler sits

```mermaid
sequenceDiagram
    participant Page as WebGL page (JS)
    participant ANGLE as libGLESv2.dll (ANGLE)
    participant C as OTW d3dcompiler_47
    participant D as OTW D3D11 device
    participant I as DXBC interpreter
    Page->>ANGLE: gl.shaderSource / compileShader (GLSL ES)
    ANGLE->>ANGLE: translate GLSL ES to HLSL text
    ANGLE->>C: D3DCompile(hlsl, "main", "vs_5_0" / "ps_5_0")
    C->>C: preprocess, parse, inline, emit SM5 tokens
    C-->>ANGLE: ID3DBlob holding a DXBC container (ISGN, OSGN, SHEX, checksum)
    ANGLE->>D: CreateVertexShader / CreatePixelShader(blob)
    Page->>ANGLE: gl.drawArrays
    ANGLE->>D: Draw
    D->>I: run the shaders per vertex and pixel
```

The compiler's output only has to satisfy OTW's own interpreter. Still, it
writes containers that a real Direct3D runtime would accept as well. That
includes the checksum, which is MD5 with Direct3D's own twist on the
padding. The last block carries the bit count at the start instead of the
end, and `(bits >> 2) | 1` in the final word. A unit test pins it against
the checksums of the vkd3d-compiled test shaders already in the tree.

## Design: what fxc does, made simpler

HLSL for shader model 4 and 5 has no call stack. `fxc` inlines every
function, and OTW's compiler does the same. A function call becomes the
callee's body, with its parameters bound to the argument values. This has
three useful effects:

- An `out` or `inout` parameter is just the caller's variable, and a
  read-only argument is not copied at all.
- An index into a sampler array is a constant by the time it is used, as
  long as the caller passed a constant. ANGLE relies on this: its texture
  functions take `uint samplerIndex` and index `textures2D[samplerIndex]`.
- `return` in the middle of a function cannot jump anywhere. A function
  with an early return is wrapped in a one-pass `loop`. `return` stores
  the value, sets a "returned" flag and `break`s. Any loop the `return`
  sat inside checks the flag after it ends (`breakc_nz`).

```mermaid
flowchart TD
    A["call f(x)"] --> B{"f returns early?"}
    B -- no --> C["inline body, result = value of last return"]
    B -- yes --> D["loop"]
    D --> E["body; return v: ret = v, returned = true, break"]
    E --> F["inner loops: after each, breakc_nz returned"]
    F --> G["break (end of the one-pass loop)"]
    G --> H["endloop: result = ret"]
```

Values are kept symbolic for as long as possible. A value can be a
register with a swizzle, an immediate, or a gather of components from
several places. It can also be a column-major matrix in constant-buffer
registers, a constant-buffer range read lazily, or a choice between
registers made by a run-time index. Nothing is copied until an
instruction needs it. For example, `mul(transpose(M), v)` on a cbuffer
matrix becomes four `dp4`s straight on the cbuffer registers. Booleans are
`0` and `0xFFFFFFFF`, as the comparison instructions produce them, so
`&&`, `||` and `?:` are `and`, `or` and `movc`.

Uniforms outside any `cbuffer` go into `$Globals`, at the first constant
buffer slot nobody claimed with `register(bN)`. Packing follows HLSL's
rules: a vector does not cross a 16-byte register, arrays start each
element on a new register, and matrices are column-major unless
`row_major` or `#pragma pack_matrix(row_major)` says otherwise.
`packoffset(c3.z)` is honoured, which ANGLE uses for its
`DriverConstants`.

The preprocessor is the one OTW already had for GLSL. Its tokenizer stops
at a `"`, though, and HLSL from ANGLE starts with `#pragma warning(...)`
and may carry `#line N "file"`. Those lines are blanked before
preprocessing. Neither one changes the program.

## How it is tested: same HLSL, two compilers, one interpreter

The tree already held a set of HLSL shaders with their DXBC, compiled by
vkd3d-shader, which the interpreter's tests run. That gives an
independent reference without shipping any Microsoft binary.

```mermaid
flowchart LR
    H["testdata/*.hlsl"] --> O["OTW D3DCompile"]
    H -. "compiled once, offline" .-> V["vkd3d-shader DXBC (in tree)"]
    O --> I1["interpreter"]
    V --> I2["interpreter"]
    R["random inputs, constants, texels (seeded LCG)"] --> I1
    R --> I2
    I1 --> X{"outputs equal, matched by semantic"}
    I2 --> X
```

Each shader runs on both compilations with the same seeded random inputs,
constant buffers and fake textures, twelve seeds each. Integer outputs
must match bit for bit. Float outputs may differ by 0.2% relative, since
the two compilers can order the same arithmetic differently. The outputs are
compared by semantic name, not by register, because the two compilers
are free to number registers differently. The pipeline links stages by
semantic too.

The differential test found something in the test harness first. On
`tri_ps`, the two compilations differed only in `SV_Target.w`. The fake
sampler built its texel from `coord.z`, but the shader passes a `float2`.
Those components are undefined. Each compiler's register held whatever it
last held, and that differed. Neither compiler is wrong. The
fix was to make the fake depend only on components the texture type
defines. The lesson is that a differential test compares *defined*
behaviour, so its fakes must not read undefined state.

It also found a real bug: `?:` on a negated value. A value can carry a
`-` source modifier instead of a `mov`. `movc` moves bits and has no
float semantics, so the modifier was silently dropped:
`cond ? -x : y` gave `x`. Values with a modifier are now materialized
before a `movc`.

Unit tests then pin the shapes ANGLE writes: statics for attributes and
varyings, `vec4_ctor` helpers, a `$Globals` matrix used as
`mul(transpose(_uMatrix), ...)`, `DriverConstants` with `packoffset`,
input and output structs filled by functions, and `[flatten]` `if` on a
float. They also cover inlining with `out` parameters and early returns,
matrix shapes, intrinsics against their definitions, signed and
unsigned integer division and shifts, run-time array indexing, structs,
`switch` and ternaries.

## The real thing: ANGLE's own HLSL

Firefox itself, run headless for 15 minutes, never got as far as WebGL.
To capture what ANGLE really writes, a small test program,
`ANGLE.EXE`, loads Firefox's `libEGL.dll` and `libGLESv2.dll` from its
own folder. It draws two GL ES 2 programs into a 64x64 pbuffer and checks
pixels with `glReadPixels`: a triangle coloured per vertex and moved by
a `mat4`, and a quad sampled from a 2x2 texture. `OTW_DUMP_HLSL` writes
every source `D3DCompile` receives to a file.

The first real pixel shader that sampled a texture failed with
`(34): error X3000: expected ';' near '{'`. Line 34 was this:

```hlsl
cbuffer DriverConstants : register(b1)
{
    uint dx_Misc : packoffset(c2.w);
    struct SamplerMetadata
    {
        int baseLevel;
        int wrapModes;
        int2 padding;
        int4 intBorderColor;
    };
    SamplerMetadata samplerMetadata[1] : packoffset(c4);
};
```

HLSL lets a struct be *declared* among a cbuffer's members, and ANGLE
does that for its per-sampler metadata. Hand-written test shaders never
do. Once the parser took that, all four shaders compiled. The
triangle's corners came back red, green and blue. The quad's four texels
came back with their green halved by the tint and multiplied by the sum
of the shader's loop, as they should. The four captured sources are
now unit tests that compile them and run their pixel shaders.

Getting there also needed three things outside the compiler. Each one
stopped ANGLE before it ever called `D3DCompile`:

| Symptom | Cause | Fix |
|---|---|---|
| `Could not query offscreen texture resource, HRESULT: 0x80004002` | ANGLE's pbuffer asks its texture for `IDXGIResource` to get a share handle | textures and buffers get a DXGI side with `GetSharedHandle`, and `OpenSharedResource` takes the handle back |
| `missing KERNEL32.dll!GetModuleHandleExA` | ANGLE finds its own module with the A form | `GetModuleHandleExA` |
| the first `glGetShaderiv` never returns | `std::thread::hardware_concurrency()` was 0, so ANGLE's worker pool never started a thread | `GetLogicalProcessorInformationEx` (a post of its own) |

Temporaries are handed out per statement and freed after it. Only
declared variables keep their registers, so a long shader needs as many
`r#` registers as its busiest statement, plus its live variables.

## What it does not do

Firefox itself does not reach WebGL yet. In a 15-minute headless run it
created a DXGI factory and enumerated the adapter, but never created a
Direct3D 11 device or loaded `libGLESv2.dll`. That is the next step,
and it is outside the compiler.

Geometry, hull, domain and compute shaders are rejected with an error
blob. WebGL needs only vertex and pixel shaders. `D3DReflect` returns
`E_NOTIMPL`, because ANGLE does not call it. `D3DDisassemble` returns a
one-line summary, not a listing.
