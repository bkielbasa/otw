---
title: "A hull shader is two programs: compiling HLSL's tessellation stages into phases, with attributes in a lexer that has no strings"
date: 2026-12-12
issue: [375]
tags: [graphics, d3d11, testing]
description: "OTW's D3DCompile refused hs_5_0 and ds_5_0. A hull shader's HLSL is one entry point plus a patch constant function named in a string attribute; its bytecode is a sequence of phases, each with its own declarations, linked to the domain shader by register. How OTW compiles both, checked against vkd3d-shader's compilation on OTW's interpreter and rasterizer."
---

Direct3D 11's tessellation sits between the vertex and the geometry
stage: a **hull shader** takes a patch of control points and says how
finely to split it, the fixed-function **tessellator** makes the points,
and a **domain shader** places each of them. OTW's interpreter and
pipeline already ran both stages from compiled bytecode (the D3D11TS test
program draws a bulging quad patch through them). Its HLSL compiler,
which ANGLE and other programs reach through `D3DCompile`, refused them:
`error X3501: 'hs_5_0': hull and domain shaders are not compiled yet`.

## The HLSL and the bytecode do not have the same shape

In HLSL a hull shader is a function, decorated with attributes:

```hlsl
Constants constants(InputPatch<CP, 4> patch)      // once per patch
{
    Constants c;
    for (int i = 0; i < 4; i++) c.edges[i] = 8;   // SV_TessFactor[4]
    c.inside[0] = 8; c.inside[1] = 8;             // SV_InsideTessFactor[2]
    c.colour = (patch[0].colour + patch[1].colour + patch[2].colour + patch[3].colour) * 0.25;
    return c;
}

[domain("quad")] [partitioning("integer")] [outputtopology("triangle_cw")]
[outputcontrolpoints(4)] [patchconstantfunc("constants")]
HSOut main(InputPatch<CP, 4> patch, uint i : SV_OutputControlPointID)
{                                                 // once per output point
    HSOut o; o.pos = patch[i].pos; return o;
}
```

The bytecode is not one program but a sequence of **phases**, each with
its own declarations (inputs, outputs, temporaries) and ending in `ret`:

```mermaid
flowchart TD
    D["hs_decls<br/>control point counts, domain,<br/>partitioning, output topology,<br/>constant buffers, samplers"] --> C
    C["hs_control_point_phase  (main)<br/>dcl_input v[4][r], vOutputControlPointID<br/>dcl_output o# = one output control point<br/>runs once per output point"] --> F
    F["hs_fork_phase  (the patch constant function)<br/>dcl_input vicp[4][r], vocp[4][r], vPrim<br/>dcl_output_siv o0.x, finalQuadUeq0EdgeTessFactor ...<br/>runs once per patch (or per instance)"] --> J["hs_join_phase (optional)<br/>reads what the fork phases wrote"]
```

So the compiler generates two functions into one instruction stream: the
entry point as the control point phase, then the function the
`patchconstantfunc` attribute names as a fork phase, with the outputs
switched over from control point outputs (the OSGN signature) to patch
constants (the PCSG signature). fxc splits a patch constant function into
several fork phases with instance counts so a GPU can run them in
parallel, and adds join phases; one fork phase that computes everything
is legal bytecode and what the interpreter needs. Each phase declares its
own temporaries, so the control point phase of the test shader needs 3
registers while the fork phase needs 22.

The same input patch is read through two register files: the control
point phase reads `v[point][register]`, the fork phase
`vicp[point][register]`. Both use one input signature, so the compiler
looks an input up by semantic before giving it a new register.

## Strings, in a lexer that has none

OTW's HLSL front end shares its tokenizer with OpenGL's GLSL compiler.
GLSL has no string literals, so neither does the tokenizer, and the
attributes that hull and domain shaders cannot do without are all
strings: `[domain("quad")]`, `[partitioning("fractional_odd")]`,
`[patchconstantfunc("constants")]`. Before lexing, the compiler now turns
a quoted word into a bare one (`"quad"` becomes `quad`); a string that is
not a word stays as it was, and `#pragma` and `#line` lines are blanked
as before. The attribute parser keeps each attribute's first word (or
non-integer number, for `[maxtessfactor(15.5)]`) next to its integers.

## `patch[i]`: an index on the control point, not a test of each

`patch[i]` with `i` the output control point's ID is the first thing
every hull shader does. The compiler's general answer to an array indexed
at run time is a chain of `ieq`/`if` blocks, one per element; that
worked, but DXBC can do better, because the control point index of a 2D
input register can itself be relative:

```
dcl_input vOutputControlPointID
mov r0.x, vOutputControlPointID
mov r2.xy, v[r0.x + 0][0].xyxx
```

A value made from a patch remembers, per register, which control point
it is (`with_vertex`). When an array of such values is indexed at run
time, and every element is the first element moved to another point, the
compiler now puts the index register on the point dimension (`Reg::vrel`)
instead. Geometry shaders' `triangle V t[3]` inputs benefit too.

## Linked by register

The hull shader's patch constants reach the domain shader by register,
not by name: OTW's pipeline (like hardware) copies output `o6` of the fork
phase into `vpc6` of the domain shader. The domain shader's patch
constants are its entry parameters that are neither the
`OutputPatch` nor `SV_DomainLocation`; both compilers give every element
its own register in declaration order, each tessellation factor array
element separately (they must be scalars in separate registers), so a
struct shared by both shaders lands on the same registers on both sides.

```mermaid
sequenceDiagram
    participant HS as hull shader (fork phase)
    participant TS as tessellator
    participant DS as domain shader
    HS->>TS: o0.x..o3.x SV_TessFactor (QUADEDGE), o4.x o5.x SV_InsideTessFactor (QUADINT)
    TS->>DS: points (u, v) as vDomain
    HS->>DS: o6 COLOR -> vpc6, by register
    Note over HS,DS: control points: OSGN of the hull shader -> vicp[n][r] of the domain shader
```

One detail worth knowing: for an isoline, `SV_TessFactor[0]` is the line
*density* and `[1]` the line *detail* (Microsoft's documentation), while
the declaration names come in the other order (`finalLineDetailTessFactor`
is 21, `finalLineDensityTessFactor` 22). The compiler maps each element
by index, not by position in the enumeration.

## How it was checked

There is no fxc on the build hosts; vkd3d-shader compiled the test
shaders in `d3d11/dxbc/testdata`, which OTW's interpreter already runs.
The new tests compile the same HLSL with OTW's compiler and run both
compilations side by side:

- `the_hull_testdata_shaders_leave_what_vkd3ds_compilation_leaves`:
  `hs_quad`, `hs_odd` (fractional odd, points) and `hs_even`: the
  declarations agree, the patch constant signatures agree, and for seeded
  control points every output control point and every patch constant is
  the same, run phase by phase as the pipeline runs them.
- `the_domain_testdata_shader_places_points_where_vkd3ds_compilation_does`:
  `ds_quad` at the corners and inside of the domain.
- `hull_and_domain_shaders_compiled_by_otw_draw_what_vkd3ds_draw`: the
  D3D11TS patch through OTW's whole pipeline (vertex shader, both
  compilations' hull and domain shaders, tessellator, rasterizer) gives
  the same 32 × 32 target, byte for byte.
- `a_patch_constant_function_reads_the_output_control_points_and_the_primitive`:
  a triangle domain with `OutputPatch` (`vocp`), `SV_PrimitiveID` and
  `[maxtessfactor(15.5)]`, which the test shaders do not use.

The D3DDisassemble listing written for #376 made the shape of the output
easy to check: the test above asserts the control point phase reads the
patch through a relative index and has no `ieq` in it.

## What it teaches

- When the source language and the bytecode disagree on structure, the
  compiler's job is the mapping: one HLSL "shader" is two (or more)
  bytecode programs with separate declarations sharing one stream.
- A front end shared with another language inherits its gaps; a
  pre-pass that rewrites the few constructs used (quoted words in
  attributes) is cheaper than teaching the shared tokenizer strings.
- Register-based linking makes "the same rule on both sides" the
  contract, not names; testing both stages against an independent
  compiler, and then the whole pipeline's pixels, is what pins it.

What is left: fxc's split of the patch constant function into several
fork phases and join phases (only a single fork phase is generated), and
packing several patch constants into one register.
