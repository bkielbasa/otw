---
title: "A flat quad in two colours: the provoking vertex one triangle left out, and getters that wrote nothing"
date: 2026-12-09
issue: [229, 230]
tags: [opengl, graphics, testing, debugging]
description: "glShadeModel(GL_FLAT) did nothing for a vertex shader's colours. The test written for that fix showed the fixed function was wrong too: every flat GL_QUADS quad came out in two colours, because its first triangle did not contain the vertex whose colour it was meant to take."
---

OTW runs Windows programs on its own kernel, and draws their OpenGL in
software: a rasterizer that splits every polygon into triangles and
interpolates each vertex's values (colour, texture coordinates...)
across them. Two small issues found while adding `gl_BackColor` (#222)
led here: `glShadeModel(GL_FLAT)` was ignored as soon as a GLSL vertex
shader was in use (#230), and a whole family of OpenGL 1.1 getters
(`glGetLightfv`, `glGetTexEnviv`, `glGetTexGenfv`,
`glGetTexParameteriv`, `glGetMapfv`, `glGetPolygonStipple`) were in the
export table but wrote nothing at all (#229). The second is a plain
gap. The first hid an older bug.

## Flat shading and a vertex shader

OpenGL 2.1's compatibility profile says (section 2.14.7) that
flatshading applies to the colours *after* the vertex shader: with
`GL_FLAT`, a primitive takes `gl_FrontColor`, `gl_BackColor` and the
two secondary colours from its *provoking vertex*: the last vertex of
an independent triangle or quad, the first of a `GL_POLYGON`. User
varyings are the shader's own business: `flat` or smooth by their
qualifier.

OTW's rasterizer has a per-value `flat` mask. The fixed function set
the first four (its colour) under `GL_FLAT`. With a program, the
vertex stage rebuilt the mask from the outputs' qualifiers only, and
with no fragment shader it cleared it. So the fix is small: an output
named `gl_FrontColor`, `gl_BackColor`, `gl_FrontSecondaryColor` or
`gl_BackSecondaryColor` is flat when `glShadeModel` says so, and when
either stage is the fixed function's (a vertex shader alone, or a
fragment shader alone), the fixed function's colour slots are.

## The test that failed for the fixed function

The unit test draws one quad over an 8x8 context, one colour a corner
(red, green, blue, white), in four set-ups: the fixed function, a vertex
and a fragment shader, a vertex shader alone and a fragment shader
alone. Flat, all four corner pixels should be white, the fourth
vertex's colour. The very first case, the one that had worked for years,
failed:

```
assertion `left == right` failed: fixed
  left: [[0, 0, 255], [0, 0, 255], [0, 0, 255], [255, 255, 255]]
 right: [[255, 255, 255], [255, 255, 255], [255, 255, 255], [255, 255, 255]]
```

Three corners blue, one white: the quad came out in two colours, split
along its diagonal.

## Root cause

The quad becomes two triangles, each recorded with its provoking
vertex:

```rust
GL_QUADS => {
    triangles.push((b, b + 1, b + 2, b + 3));
    triangles.push((b, b + 2, b + 3, b + 3));
}
```

The provoking vertex, `b + 3`, is right for both. But the rasterizer is
given three corners and *the index among them* of the one flat values
come from:

```rust
let index = [a, b, c].iter().position(|&i| i == provoking).unwrap_or(2);
```

The first triangle `(b, b+1, b+2)` does not contain `b + 3` at all.
`position` returned `None`, and the fallback quietly picked corner 2,
the quad's third vertex: blue.

```mermaid
flowchart LR
    subgraph quad["GL_QUADS, flat: provoking vertex v3 (white)"]
        direction LR
        T1["triangle (v0, v1, v2)<br/>v3 not a corner<br/>fallback: corner 2 = v2"] -->|drawn| B["blue"]
        T2["triangle (v0, v2, v3)<br/>v3 is corner 2"] -->|drawn| W["white"]
    end
```

The line has been there since the first OpenGL commit. No test caught
it: a quad given one colour at all four vertices looks the same either
way, and the polygons that are drawn whole (clip planes,
`glPolygonMode`, two-sided lighting) go through another path that
copies the provoking vertex's values into every corner first.

## The fix

When the provoking vertex is not one of the triangle's corners, the
third corner is drawn as a stand-in: its own position, the provoking
vertex's flat values.

```mermaid
sequenceDiagram
    participant D as draw (GL_QUADS)
    participant P as begin_pass
    participant R as raster::triangle
    D->>P: v0..v3, flat mask [colour]
    P->>P: triangle (v0, v1, v2), provoking v3
    Note over P: v3 not a corner:<br/>stand-in = v2's position + v3's flat values
    P->>R: corners (v0, v1, stand-in), index 2
    P->>R: corners (v0, v2, v3), index 2
    R-->>D: one colour across the quad
```

No copy is made for any other primitive: triangles, strips, fans and
quad strips always include their provoking vertex.

## The getters

#229 was simpler: the functions were only in the table that gives
each export its argument layout. A program calling `glGetLightfv` got
its own uninitialised buffer back. Each now reads the context:

| getter | state | notes |
|---|---|---|
| `glGetLightfv/iv` | colours, position, spot direction, exponent, cutoff, attenuations | position and spot direction in eye coordinates, as set under the modelview of the time |
| `glGetTexEnvfv/iv` | mode, colour, combiner, LOD bias | the active unit's |
| `glGetTexGendv/fv/iv` | mode, object and eye planes | eye plane in eye coordinates |
| `glGetTexParameterfv/iv`, `I{i,ui}v` | filters, wraps, border, LODs, levels, priority, residency | of the texture bound to the target |
| `glGetMapdv/fv/iv` | order, domain, control points | `glMap1`/`glMap2` now keep their maps (packed, u by u) |
| `glGetPolygonStipple` | 128 bytes | as `glPolygonStipple` took them |

The integer forms map colours over the whole range (`1.0` to
`0x7FFFFFFF`, `0.5` to `0x40000000`) and round everything else. A bad
target or name is `GL_INVALID_ENUM` with nothing written. Reading the
spot values back made it plain they had been thrown away when set, so
spotlights now light: a vertex outside the cone gets nothing from the
light, one inside gets the cosine to the spot direction raised to the
exponent.

## What it teaches

A fallback like `unwrap_or(2)` turns "this cannot happen" into "this
happens quietly". Here the case did happen, for the most common
polygon in old OpenGL programs, and the only symptom was a colour that
looked plausible. The test that caught it was not aimed at it: it drew
the same quad through every combination of stages and expected the
same pixels, and the baseline was the one that was wrong.
