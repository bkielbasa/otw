---
title: "An immediate has no type: writing D3DDisassemble's listing from raw DXBC tokens"
date: 2026-12-12
issue: [376]
tags: [graphics, d3d11, testing]
description: "OTW's D3DDisassemble returned one line. Writing fxc's full listing showed two things: the interpreter's decoded program throws away exactly what a listing needs, and a DXBC immediate is 32 bits with no type, so whether l(1065353216) is printed as 1.000000 depends on the instruction that reads it."
---

`D3DDisassemble` turns compiled shader bytecode (DXBC) back into text.
Programs call it to log their shaders: ANGLE, the OpenGL ES layer under
Firefox's WebGL, does it for its debug output, and engines with a shader
cache dump listings when something goes wrong. Until #376 OTW answered
with a single line:

```
// Pixel shader, model 4.0
```

That is a valid string and useless to anyone reading a log. Windows'
`d3dcompiler_47.dll` writes the listing fxc writes: the signatures as
comment tables, every declaration and every instruction.

## Why the interpreter's program was not enough

OTW already decodes DXBC: `d3d11::dxbc` turns the token stream into
instructions with resolved operands, and runs them. The first idea was to
print that. It does not work, because the decoder keeps what *running*
needs and drops the rest:

| In the token stream | What the interpreter keeps | What a listing must show |
| --- | --- | --- |
| `dcl_input_ps linear noperspective v0.xyzw, position` | "v0 exists", interpolation mode | the declaration as written |
| a source operand's selection mode (mask, swizzle, select-1) | four swizzle indices | `.x` vs `.xxxx` |
| an index's representation (immediate, relative, both) | an index and an optional register | `cb0[r0.x + 4]` |
| `dcl_sampler s1, mode_comparison`, `dcl_resource_texture2d (float,...)` | slot numbers | mode, dimension, return types |
| `hs_decls`, `hs_fork_phase` markers | phase start indices | the markers themselves |

Declarations are the bulk of a listing, and the decoder consumes most of
them into counters. So the disassembler (`d3dcompiler::disasm`) walks the
raw tokens itself: the opcode token, extended opcode tokens (texel
offsets, a resource's dimension and stride, its return type), then each
operand with its own extended tokens (negate, absolute value, minimum
precision) and its indices.

```mermaid
flowchart LR
    T[SHEX tokens] --> D[d3d11::dxbc decoder] --> I[Instructions for the interpreter]
    T --> L[d3dcompiler::disasm] --> S["listing: dcl_*, hs_* phases,<br/>instructions with _sat, _nz,<br/>_aoffimmi, swizzles, l(...)"]
    C[ISGN / OSGN / PCSG, RDEF chunks] --> L
```

## An immediate has no type

DXBC registers are untyped 32-bit lanes; the instruction decides what the
bits mean. That includes immediates: `l(0x3f800000)` is 1.0 to `add` and
1065353216 to `iadd`. A listing has to pick, and fxc picks by the
instruction: float instructions print `%f` (`l(0.500000)`), integer ones
print decimal (`l(31)`), and a plain zero is `0` either way.

The awkward ones are the instructions that only move bits: `mov`, `movc`,
`swapc`, and the immediate constant buffer. In vkd3d's listing of one of
OTW's test shaders:

```
movc r1.y, r1.y, l(5), l(7)          // integers moved
mov r1.z, l(5.00000000e-01)          // a float moved
movc r0.y, r0.y, l(0xffffffff), r0.z // -1, not NaN
```

OTW decides those by the bits: a float with a normal exponent (neither all
zeros nor all ones) is printed as a float; anything else, small integers,
which are denormals as floats, and -1 and its neighbours, which are NaNs, as
an integer. `5` (`0x00000005`) has exponent 0, so it is an integer;
`0x3f000000` has exponent 126, so it is 0.5; `0xffffffff` has exponent
255, so it is -1.

```mermaid
flowchart TD
    A[an immediate's 32 bits] --> B{what reads it?}
    B -->|add, mul, sample, lt ...| F["float: %f, 0 as 0"]
    B -->|iadd, and, ld, store_structured ...| N["integer: decimal, hex past 0xffff"]
    B -->|mov, movc, swapc, icb| E{"exponent bits"}
    E -->|1..254| F
    E -->|0 or 255| N
```

## Checking it against another disassembler

There is no fxc on the build hosts, but there is vkd3d-shader, whose
`d3d-asm` output follows the same instruction syntax. The test shaders in
`d3d11/dxbc/testdata` are compiled by vkd3d anyway (`scripts/build-test-shaders.sh`),
so with `ASM=1` the script now also writes vkd3d's listing of each next to
them. The unit test `every_testdata_shader_lists_the_instructions_vkd3d_lists`
disassembles all 25 shaders (vertex, pixel, geometry, hull, domain and
compute) and compares line by line, after mapping the few places where
vkd3d's spelling differs from fxc's (`dsx` for `deriv_rtx`, `gather4(1,0,0)`
for `gather4_aoffimmi(1,0,0)`, `primID` for `vPrim`, `vDomainLocation` for
`vDomain`) and comparing immediates as numbers (vkd3d writes `%.8e`, fxc
`%f`).

Hull shaders are the interesting case for operand naming. Their control
point phase reads the patch through the ordinary input file with two
indices, the fork phase through `vicp`, and the point is often chosen by a
system value used as a relative index:

```
hs_control_point_phase
dcl_input v[4][0].xy
dcl_input vOutputControlPointID
mov o0.xy, v[vOutputControlPointID + 0][0].xyxx
hs_fork_phase
dcl_output_siv o0.x, finalQuadUeq0EdgeTessFactor
dcl_input vicp[4][1].xyzw
add r0.xyzw, vicp[0][1].xyzw, vicp[1][1].xyzw
```

The relative index's register is printed by the same operand code, so
`vOutputControlPointID` (a one-component register with no index) comes
out bare, and `r0.x` with its select-1 component.

## What it teaches

- A decoder built for execution is lossy by design. A disassembler needs
  its own pass over the tokens; sharing the decoder would have meant
  teaching it to keep things nothing else uses.
- "What type is this constant?" has no answer in DXBC. Listings guess
  from the instruction, and for pure moves from the bit pattern; the
  exponent test is cheap and gets integers, -1 and ordinary floats right.
- A second, independent disassembler is a good oracle even when its
  syntax differs a little: normalize the known differences, compare the
  rest, and every opcode, operand form and declaration in the test
  shaders is checked.
