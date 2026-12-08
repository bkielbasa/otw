---
title: "Bézier patches in OpenGL 1.0's evaluators: de Casteljau's derivative for free, and vertices that leave no trace"
date: 2026-12-09
issue: [239, 240, 241]
tags: [opengl, graphics, testing]
description: "glEvalMesh2 drew nothing under OTW. Making OpenGL's evaluators work meant a Bézier evaluator whose by-product is the surface normal, and a rule that is easy to miss: an evaluated vertex carries its own colour, normal and texture coordinates but leaves the current ones untouched."
---

OTW runs Windows programs on its own kernel and draws their OpenGL in
software. OpenGL 1.0 has a feature most code written after 2000 never
touches: *evaluators*. A program hands `glMap1f` / `glMap2f` the control
points of a Bézier curve or surface, and then asks OpenGL to evaluate
it: point by point with `glEvalCoord`, or over a whole grid with
`glMapGrid` and `glEvalMesh`. Old CAD viewers and the OpenGL
"red book" samples draw their curved surfaces this way.

## The symptom

Since #229, OTW kept the maps (so that `glGetMap` could read them back),
but every evaluator command was a no-op and `glEvalCoord*` was not even
exported. A teapot made of patches drew nothing at all. Issue #239.

## What evaluation is

A 1D map of order *n* over the domain [u1, u2] is the Bézier curve

    p(u) = Σ B_i^(n-1)(t) P_i,   t = (u - u1) / (u2 - u1)

with the Bernstein polynomials B as weights. A 2D map is the tensor
product: a curve in v for each row of control points, and then a curve
in u through the rows' results. The grid commands are pure sugar
defined in the specification by the loops they stand for:

```mermaid
sequenceDiagram
    participant App as Program
    participant GL as OTW OpenGL
    participant R as Rasterizer
    App->>GL: glMap2f(GL_MAP2_VERTEX_3, ...), glEnable
    App->>GL: glMapGrid2f(4, 0, 1, 2, 0, 1)
    App->>GL: glEvalMesh2(GL_FILL, 0, 4, 0, 2)
    loop each row j of the grid
        GL->>GL: Begin(GL_QUAD_STRIP)
        loop each column i
            GL->>GL: EvalCoord2(u_i, v_j), EvalCoord2(u_i, v_j+1)
        end
        GL->>R: End: the strip's triangles
    end
```

OTW records `glEvalMesh2` itself in a display list, not the vertices it
produces: the maps in force when the list is *called* are the ones
evaluated, as the specification requires.

## de Casteljau gives the normal away

The obvious way to evaluate is to compute the Bernstein weights with
powers. OTW uses de Casteljau's construction instead: repeatedly blend
neighbouring control points by t until one is left. It needs no powers
(OTW's kernel has no libm), it is numerically steady, and one round
before the end it holds two points whose difference, times (n - 1), is
the curve's derivative:

```mermaid
flowchart LR
    P0 --> A0["(1-t)P0 + tP1"]
    P1 --> A0
    P1 --> A1["(1-t)P1 + tP2"]
    P2 --> A1
    A0 --> D["derivative = 2 (A1 - A0)"]
    A1 --> D
    A0 --> X["point = (1-t)A0 + tA1"]
    A1 --> X
```

That derivative is exactly what `GL_AUTO_NORMAL` needs: the normal of a
surface point is ∂p/∂u × ∂p/∂v. Evaluating the row curves gives ∂/∂v at
each row; running the u-curve over the rows' points gives the point and
∂/∂u, and running it over the rows' ∂/∂v gives ∂/∂v at the point. For a
rational (`GL_MAP2_VERTEX_4`) surface the derivatives are those of the
projected point, d·w − d_w·p, as Mesa computes them.

The unit tests pin this against numbers worked out by hand: a quadratic
at t = ¼ (weights 9/16, 6/16, 1/16 give (0.5, 0.75, 0)), a cubic and its
slope at t = ⅓ (weights 8/27, 12/27, 6/27, 1/27), and the saddle
x = u, y = v, z = uv, whose derivatives at (0.5, 0.25) are (1, 0, 0.25)
and (0, 1, 0.5).

## The rule that is easy to miss

An evaluated vertex takes the evaluated colour, normal and texture
coordinates, but it does not change the *current* ones. A program that
sets `glColor3f(0, 1, 0)`, evaluates a red-to-blue colour map and then
draws an ordinary vertex gets a green vertex. Mesa implements this by
copying the current attributes aside before each `glEvalCoord` and
copying them back after; OTW does the same. And with no vertex map
enabled, `glEvalCoord` does nothing at all, even if colour maps are on.

| state before | glEvalCoord1f(0.5) emits | state after |
|---|---|---|
| colour green | vertex coloured (0.5, 0, 0.5) | colour green |
| texcoord (0, 0, 0, 1) | vertex with the map's (s, t) | texcoord (0, 0, 0, 1) |
| no vertex map | nothing | unchanged |

## Two smaller ones from the same issue sweep

**glProvokingVertex (#240).** Under `GL_FLAT` a primitive takes the
flat values of one vertex: by default its last. `GL_FIRST_VERTEX_
CONVENTION` was accepted and ignored. The table in ARB_provoking_vertex
is not just "first or last of three": a triangle fan's first is its
*second* vertex (the fan's centre is shared by all), a quad strip's
first is the quad's first. OTW reports
`GL_QUADS_FOLLOW_PROVOKING_VERTEX_CONVENTION` true, so quads follow the
convention too, and the test draws every primitive type under both.

**GL_TEXTURE_BASE_LEVEL (#241).** The base level was stored but sampling
started at level 0. Now level selection, `GL_TEXTURE_MAX_LEVEL`,
`texelFetch`, `textureSize` and the level of detail (from the base
level's size) all count from it, `glGenerateMipmap` builds the levels
past it, and a base level with no image samples black, as an incomplete
texture does.

## What it teaches

Old OpenGL features are defined as macros over the immediate-mode
commands, and implementing them literally (an `EvalMesh2` that issues
`Begin`, `EvalCoord`s and `End`) gets display lists, selection and
feedback right without extra work. What the macro view does *not* show
is the save-and-restore around each evaluated vertex: that is a rule of
its own, and the one a test should pin first.
