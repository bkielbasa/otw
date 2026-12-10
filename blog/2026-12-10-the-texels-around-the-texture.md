---
title: "The texels around the texture: OpenGL 2.1's texture borders, and why GL_CLAMP_TO_EDGE had to be invented"
date: 2026-12-10
issue: [279]
tags: [opengl, graphics, testing]
description: "A texture uploaded with a border of 1 was sampled as one (w+2) x (h+2) picture, its border ring shifted into the image. In OpenGL 2.1 the border is outside the coordinate space: texture coordinates address only the inner w x h, and the border texels are read only where GL_CLAMP or GL_CLAMP_TO_BORDER filtering reaches past the edge."
---

OTW runs Windows programs on its own kernel, and its `opengl32.dll` draws
OpenGL in software. While making `glGetTexLevelParameter` report
`GL_TEXTURE_BORDER` (#275) we noticed that OTW accepted a border on
`glTexImage2D` and then forgot what it meant (#279).

## The symptom

`glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, 4, 4, 1, ...)` is a 2 x 2 texture
with a one-texel border: the width and height the program passes are
w + 2b. OTW stored the 16 texels as an ordinary 4 x 4 image and sampled
that. So texture coordinate s = 0.1 landed in the border column, a
2 x 2 checkerboard was drawn shrunk inside a frame of border colour,
and `GL_CLAMP` / `GL_CLAMP_TO_BORDER` still used `GL_TEXTURE_BORDER_COLOR`
instead of the border texels the program had uploaded.

## What a border is

OpenGL 2.1 (sections 3.8.1 and 3.8.8) numbers the texels of a bordered
image from -b to w + b - 1. The image proper, the part texture
coordinates address, is texels 0..w-1. `u = s * w` uses the inner w, not
the stored width:

```
 stored (w + 2b = 4)       what s addresses (w = 2)
 i:  -1   0    1    2
   +----+----+----+----+
   | B  | I0 | I1 | B  |      s = 0 ........ s = 1
   +----+----+----+----+           |----|----|
     ^                ^            I0   I1
     border texels: read only when a filter reaches past the edge
```

A filter reaches past the edge in exactly two places:

* `GL_LINEAR` takes texels `floor(u - 1/2)` and the one after it. At
  s = 0 that is texels -1 and 0. With `GL_CLAMP`, which clamps s to
  [0, 1] and nothing more, the -1 is not wrapped: it is the border texel
  (or, with no border, the border colour).
* `GL_CLAMP_TO_BORDER` clamps s to [-1/2w, 1 + 1/2w], so even
  `GL_NEAREST` lands on texel -1 or w there.

`GL_REPEAT` takes both texel indices modulo w and never sees the border;
`GL_CLAMP_TO_EDGE` clamps s to [1/2w, 1 - 1/2w], so its linear pair never
leaves the image either.

```mermaid
flowchart TD
    S[texture coordinate s] --> W{wrap mode}
    W -->|GL_REPEAT| R[fract s] --> RU[u = s·w, i mod w] --> IN[inner texels only]
    W -->|GL_CLAMP_TO_EDGE| E["clamp to [1/2w, 1-1/2w]"] --> IN
    W -->|GL_CLAMP| C["clamp to [0, 1]"] --> CF{filter}
    CF -->|NEAREST| IN
    CF -->|LINEAR at the edge| BT[texel -1 or w]
    W -->|GL_CLAMP_TO_BORDER| CB["clamp to [-1/2w, 1+1/2w]"] --> BT
    BT --> HB{level has a border?}
    HB -->|b = 1| TX[the border texel]
    HB -->|b = 0| BC[GL_TEXTURE_BORDER_COLOR]
```

## Why GL_CLAMP_TO_EDGE exists

That `GL_CLAMP` + `GL_LINEAR` branch is the reason OpenGL 1.2 added
`GL_CLAMP_TO_EDGE`. Without a border, a linear sample at s = 0 of a
`GL_CLAMP` texture is half the edge texel and half the border colour, so
a sky box made of `GL_CLAMP` faces shows dark seams. Programs wanted
"stretch the edge texel", and drivers of the time (NVIDIA's most visibly)
quietly treated `GL_CLAMP` as clamp-to-edge. OTW does the same for
border-less images, which is what Windows programs were tested
against. With a border of 1 there is no conflict: the spec's behaviour is
what the program uploaded the border for, so OTW follows it exactly.

## The fix

A bordered level now keeps two things. Its inner w x h image is stored
where every level keeps its texels, so everything that reads a texture as
a picture (drawing into it through a framebuffer object, video, GLSL's
`textureSize`, the fast integer rectangle path) needs no change. Beside
it, the level keeps the whole image as it was given, border in, and only
its border texels are ever read from there. Sampling a bordered level
goes through a path that follows section 3.8.8 axis by axis: clamp or
wrap the coordinate, pick the nearest texel or the two (four, eight for
3D) linear ones, and read each from the image, the border, or the border
colour past both.

The rest follows the same numbering from -b:

* 1D images are bordered in s only, 3D ones in r too, each cube map face
  on its own.
* Each mip level has its own border; levels made by `glGenerateMipmap`
  keep the base level's width, their border texels box-filtered along
  the edge.
* `glTexSubImage*` and `glCopyTexSubImage*` offsets start at -b, so a
  sub-image can rewrite the border; past -b or w + b is
  `GL_INVALID_VALUE`.
* `glCopyTexImage1D/2D` with a border read the framebuffer rectangle as
  the whole image, border in (and `glCopyTexImage1D` now does anything
  at all).
* `glGetTexImage`, which OTW did not have, returns the whole image,
  border in.

## What it teaches

A border is easy to model wrongly because the size the program passes
includes it, so storing "what was given" looks right. The coordinate
space is the inner image; the border is a halo that only the clamping
filters can see. The unit tests pin every wrap mode and both filters at
coordinates where the halo matters (s = 0, s = 1, s = -1, corners),
against weights worked out by hand: inner texels red, border texels green,
the border colour blue, so a sample's red, green and blue are the weights
each got.
