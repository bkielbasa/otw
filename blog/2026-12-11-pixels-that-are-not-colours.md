---
title: "Pixels that are not colours: depth rectangles that make fragments, depth-and-stencil ones that do not, and compressed blocks given back as they came"
date: 2026-12-11
issue: [327, 328]
tags: [opengl, graphics, testing]
description: "glDrawPixels of depth drew grey colours, and a shadow map's glCopyTexSubImage2D copied the colour buffer. The fix found that OpenGL treats depth alone and depth with stencil in opposite ways, and glGetCompressedTexImage needed a way to tell whether a level still holds the blocks it was given."
---

OTW runs Windows programs on its own kernel, and its `opengl32.dll` draws
OpenGL in software. The two previous posts in this series covered the
*pack* path (`glReadPixels`) and the *unpack* path (`glTexImage`,
`glDrawPixels`). Both treated a pixel as a colour, or as a colour index.
This post is about two kinds of pixel data that are not colours: depth and
stencil values, and blocks of a compressed texture.

## The symptoms

- **#327.** `glDrawPixels(w, h, GL_DEPTH_COMPONENT, ...)` drew grey
  pixels into the colour buffer. The unpack path turned each depth `d` into
  the colour (d, d, d, 1), because that is what sampling a depth texture
  gives, and the same function fed `glDrawPixels`. The depth buffer did not
  change. `GL_DEPTH_STENCIL` data went the same way.
  `glCopyPixels(..., GL_DEPTH)` copied the depth values directly, with no
  depth test, no scissor, no glPixelZoom and no `GL_DEPTH_SCALE`.
- **#328.** `glGetCompressedTexImage` did not exist. A program that caches
  its compressed textures reads back `GL_TEXTURE_COMPRESSED_IMAGE_SIZE`
  bytes per level and writes them to disk. It got nothing.

While fixing #327, a third problem turned up that matters more than both:
`glCopyTexImage2D` and `glCopyTexSubImage2D` into a `GL_DEPTH_COMPONENT`
texture copied the *colour* buffer. That is how shadow maps were made
before framebuffer objects: draw the scene from the light, then copy the
depth buffer into a depth texture. `GL_ARB_depth_texture` was already
advertised, so a program could use this path, and its shadow test then
compared against colours.

## Depth alone and depth with stencil are opposites

The first guess was that `glDrawPixels` of depth simply writes depth
values into the depth buffer. The specification says something else, and
it says different things for the two depth formats.

OpenGL 2.1 section 3.6.4 treats `GL_DEPTH_COMPONENT` like colour data: it
makes **fragments**. Each fragment has the colour of the current raster
position, the raster position's texture coordinates, and the depth from
the data instead of the raster position's z. The fragments then go through
every per-fragment operation: the scissor, the alpha test, the stencil
test, the depth test, blending, and the colour write. The depth buffer
changes only the way any draw changes it: when the depth test is on and
`glDepthMask` is `GL_TRUE`. With the depth test off, the default,
`glDrawPixels` of depth writes *colour* (the raster colour) and leaves the
depth buffer alone. That is why programs that restore a saved depth buffer
first call `glEnable(GL_DEPTH_TEST)` and `glDepthFunc(GL_ALWAYS)`.

OpenGL 3.0 section 4.3.1, which took `GL_DEPTH_STENCIL` from
EXT_packed_depth_stencil, treats depth with stencil like stencil
indices: it makes **no fragments**:

> ... window (x, y) coordinates, each with the corresponding stencil
> index, or depth value and stencil index, are produced in lieu of
> fragments. ... Each pair is then treated as a fragment for purposes of
> the pixel ownership and scissor tests; all other per-fragment operations
> are bypassed. ... If a depth component is present, and the setting of
> DepthMask is not FALSE, it is also written to the framebuffer; the
> setting of DepthTest is ignored.

So the same depth value, drawn in the two formats, follows two paths:

```mermaid
flowchart TD
    DP["glDrawPixels / glCopyPixels"] --> F{format}
    F -->|GL_DEPTH_COMPONENT<br/>glCopyPixels GL_DEPTH| FR["fragment:<br/>raster colour, raster texcoords,<br/>z = the value x DEPTH_SCALE + DEPTH_BIAS"]
    FR --> OPS["scissor, texturing, alpha test,<br/>stencil test, depth test,<br/>blending, colour write"]
    OPS --> ZW{"depth test on<br/>and DepthMask?"}
    ZW -->|yes, and it passed| Z1[("depth buffer")]
    OPS --> C1[("colour buffer")]
    F -->|GL_DEPTH_STENCIL<br/>GL_STENCIL_INDEX| W["no fragment:<br/>scissor and ownership only"]
    W -->|"stencil: shift, offset, S_TO_S,<br/>then the stencil write mask"| S2[("stencil buffer")]
    W -->|"depth: if DepthMask<br/>(depth test ignored)"| Z2[("depth buffer")]
```

The unit tests pin both sides with hand-written values on a 4 x 4
context. With `GL_LESS` and a stored depth of 0.25 at (1, 0),
`glDrawPixels` of two depths of 0.5 at (0, 0) gives:

| pixel | test | colour | depth |
|---|---|---|---|
| (0, 0) | 0.5 < 1.0 passes | raster red, 0xFFFF0000 | 0.5 |
| (1, 0) | 0.5 < 0.25 fails | unchanged, 0 | 0.25 |

The same values as `GL_DEPTH_STENCIL`, with the stencil test set to
`GL_NEVER` and the depth test off, are written anyway, and the colour
buffer is not touched.

### Building fragments outside a draw

OTW's rasterizer runs the per-fragment operations in one place, a
`Target` that a draw takes the framebuffer into (colour, depth, stencil,
the extra draw buffers, the samples of a multisample buffer). A pixel
rectangle of depth now builds one fragment per window pixel, under
glPixelZoom, and hands it to the same `Target`. Its values are the
raster colour and unit 0's raster texture coordinates, its coverage is
all samples, and its depth slope is zero, so every sample of a
multisample pixel gets the same depth. Nothing about the tests had to be
written twice.

`GL_DEPTH_SCALE` and `GL_DEPTH_BIAS` were accepted by
`glPixelTransfer` and thrown away. They now apply to depth on all three
paths: drawn, copied and read back with `glReadPixels`. The result is
clamped to [0, 1] (section 3.6.5's final conversion). Scale 0.5 and bias
0.25 turn the depths 0.5, 1, -1 and 4 into 0.5, 0.75, 0 (from -0.25) and
1 (from 2.25).

### glCopyPixels

Section 4.3.3 defines `glCopyPixels` as `glReadPixels` followed by
`glDrawPixels` of the matching format, so it follows the same split.
`GL_DEPTH` copies make fragments of the copied depths. `GL_STENCIL` and
GL 3.0's `GL_DEPTH_STENCIL` copies are written through the stencil write
mask, the scissor and glPixelZoom. In a multisample framebuffer each
sample copies its own stencil, as before. A type outside the four is
`GL_INVALID_ENUM`, a negative size `GL_INVALID_VALUE`, and stencil
without a stencil buffer `GL_INVALID_OPERATION`.

### The shadow map

`glCopyTexImage2D` into a depth internal format now reads the depth
buffer, and for `GL_DEPTH24_STENCIL8` the stencil buffer too, into the
level's depth floats and stencil plane that #320 added. A test draws two
packed words, 0x40000002 and 0xC0000009, as `GL_DEPTH_STENCIL`, copies
them into a texture and reads the texture back. As 16-bit depth this
gives 0x4000 and 0xBFFF: 0x400000 / (2^24 - 1) x 65535 = 16384.0, and
0xC00000 / (2^24 - 1) x 65535 = 49151.25. As `GL_UNSIGNED_INT_24_8` it
gives the same two words back.

With all of this in place, OTW now lists `GL_EXT_packed_depth_stencil`.
Everything the extension adds is there: the format and its two types on
every pixel path, `GL_DEPTH24_STENCIL8` textures and renderbuffers,
`GL_TEXTURE_STENCIL_SIZE`, and copies of depth and stencil.

## Giving compressed blocks back

OTW decodes S3TC, RGTC and BPTC blocks to texels when they are uploaded,
because the software sampler reads texels. The blocks themselves were
dropped. For `glGetCompressedTexImage` there are two options: keep the
blocks, or compress the texels again. Neither is enough alone.

- Kept blocks are exact, and a program that caches what it uploaded
  expects the same bytes back. But a level can change after its upload:
  `glTexSubImage2D` with uncompressed data, `glCopyTexSubImage2D`, drawing
  into it through a framebuffer object, `GL_GENERATE_MIPMAP`. A level can
  also be compressed without blocks ever being given:
  `glTexImage2D(..., GL_COMPRESSED_RGB_S3TC_DXT1_EXT, ..., GL_RGBA,
  GL_UNSIGNED_BYTE, data)` asks the driver to compress.
- Encoding again works for every level, but compression is lossy and not
  unique. Encoding the decoded texels of a block gives back a different
  block that decodes to nearly the same texels, not the same bytes.

OTW does both, and decides per layer of a level at read time. With the
blocks it keeps a 64-bit FNV-1a hash of the layer's texels (and its
size) as they were right after the upload. When a program asks for the
blocks, the layer's current texels are hashed again. If the hash and the
internal format match, the kept blocks are still what the level holds
and come back byte for byte. Otherwise the texels are encoded.

```mermaid
sequenceDiagram
    participant App
    participant GL as OTW opengl32
    participant T as texture level
    App->>GL: glCompressedTexImage2D(DXT1, 8x8, 32 bytes)
    GL->>T: decoded texels
    GL->>T: keep 32 bytes, hash(texels) = H
    App->>GL: glGetCompressedTexImage
    GL->>T: hash(texels) == H?
    T-->>GL: yes
    GL-->>App: the same 32 bytes
    App->>GL: glTexSubImage2D(RGBA bytes, blue)
    GL->>T: texels changed
    App->>GL: glGetCompressedTexImage
    GL->>T: hash(texels) == H?
    T-->>GL: no
    GL-->>App: texels encoded again
```

Checking the hash means no path that changes a texture has to remember to
drop the kept blocks: the framebuffer object paths, mipmap generation and
the copy paths are all covered without changing them. The cost is one
pass over the layer's texels per read, which is small next to the copy
the read makes anyway. `glCompressedTexSubImage2D` keeps exactness for
the part it replaces: it takes the layer's blocks before the upload
(kept or encoded), replaces the blocks the sub-image covers, and keeps
the result against the new hash.

The tests use blocks no encoder would produce, bytes `11, 48, 85, ...`
(i x 37 + 11), which decode to some colours like any eight bytes do. They
must come back exactly, at level 0, at a 5 x 5 mip level of DXT5, from
each of the six faces of a cube map, and with one block replaced by
`glCompressedTexSubImage2D` at (4, 0), which is the second block of the
first row.

### The encoder

The encoder is small, and each format's choices are visible in its
output:

- **BC1/BC2/BC3 colour**: the two ends are the texels at the extremes of
  the block's principal axis (power iteration on the 3 x 3 covariance),
  quantized to 5:6:5, with c0 > c1 so the block uses four colours. One
  colour gives c0 = c1 and index 0 everywhere: red 4 x 4 is
  `00 F8 00 F8 00 00 00 00`. White on the left half and black on the right
  is `FF FF 00 00 50 50 50 50`: each row's indices are 0, 0, 1, 1, two
  bits each from the low end, 0b01010000.
- **BC1 with alpha** (`GL_COMPRESSED_RGBA_S3TC_DXT1`): a texel under half
  alpha switches the block to three colours (c0 <= c1), where index 3 is
  transparent black.
- **BC4/BC5, and BC3's alpha**: the ends are the largest and smallest
  value, in the eight-value mode. A row of 255, 255, 0, 0 has 3-bit
  indices 0, 0, 1, 1, which is 0x240 per 12-bit row.
- **BC7**: mode 6 only. It has one subset, RGBA ends of seven bits plus a
  P-bit each, and 4-bit indices. Texel 0's index has only three bits (its
  top bit is implied zero), so when texel 0 lands in the upper half the
  ends are swapped and the indices become 15 - i. Mode 6's weights are
  symmetric (w(15 - i) = 64 - w(i)), so the swap leaves every colour as it
  was.
- **sRGB forms**: the stored texels are linear (the decoder converts), so
  they are converted back to sRGB before encoding.

The writes then follow ARB_pixel_buffer_object. With a buffer bound to
`GL_PIXEL_PACK_BUFFER`, the pointer is an offset, any byte offset is
allowed, and `offset + GL_TEXTURE_COMPRESSED_IMAGE_SIZE` past the end of
the buffer is `GL_INVALID_OPERATION`, with the buffer left unchanged.

## What it teaches

- In OpenGL, "a pixel rectangle of depth" is two different operations
  depending on whether stencil comes with it. Fragments obey the depth
  test, and a disabled test means no depth write. Depth-stencil pairs
  ignore the depth test and obey only `glDepthMask` and the scissor. An
  implementation that handles depth by writing the depth buffer directly
  gets the first case wrong. One that sends both through the depth test
  gets the second wrong.
- A function written for one consumer is a trap when a second one calls
  it. The depth-as-grey conversion was correct for depth *textures* and
  wrong for `glDrawPixels`, and the copy-to-texture path that treated
  every texture as colour broke an extension that was already advertised.
- When derived data (the blocks) must stay in step with primary data (the
  texels) that many paths change, checking at read time whether they still
  agree is simpler and more robust than invalidating on every write.
