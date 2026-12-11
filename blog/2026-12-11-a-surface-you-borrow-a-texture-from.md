---
title: "A surface you borrow a texture from: DirectComposition's BeginDraw, a million-pixel virtual surface, and what Firefox 161 actually calls"
date: 2026-12-11
issue: [235, 206]
tags: [firefox, graphics, d3d11, testing]
description: "DirectComposition surfaces have no pixels a program can touch. BeginDraw lends it a Direct3D texture for one rectangle, and EndDraw takes the drawing back. OTW now has surfaces and virtual surfaces, stored in tiles so that a 1M x 1M surface costs only what was drawn, and Firefox's layer compositor draws its window through them."
---

OTW's `dcomp.dll` (#206) knew enough of DirectComposition for Firefox's
default path: a device, a target per window, visuals, rectangle clips, and
swap chains made for composition. Everything else returned `E_NOTIMPL`,
and the largest gap was **composition surfaces**: `CreateSurface`,
`CreateVirtualSurface`, and the `BeginDraw` / `EndDraw` pair that programs
draw into them with (#235).

## What Firefox calls, measured first

Before writing any code, the question was which of the missing calls a
real compositor makes. Firefox 161 ran in the headless runner with its GPU
process on and `OTW_TRACE_API` set to every DirectComposition method name.
Three profiles were tried:

| Firefox prefs | What the GPU process called |
|---|---|
| defaults (`gfx.webrender.layer-compositor` on) | `CreateSwapChainForComposition` per layer, `SetTransform`, `SetClip`, `Commit` |
| `gfx.webrender.compositor` forced, layer compositor off | the same: the older tile compositor did not engage |
| layer compositor with `layer-compositor-force-composition-surface` | `CreateSurface(1024, 672, R8G8B8A8_UNORM, PREMULTIPLIED)`, then `BeginDraw` / `EndDraw` each frame |

So Firefox's default needs nothing new, but its other layer path draws
the whole window through composition surfaces. No transform object,
effect, or animation was created in any run. That decided the order: first
surfaces, then the rest as follow-ups.

## A surface lends you a texture

A composition surface has no pixel pointer and no `GetBuffer`. A program
asks to draw one rectangle of it, and DirectComposition lends it a
Direct3D texture for that rectangle:

```mermaid
sequenceDiagram
    participant F as Firefox (WebRender + ANGLE)
    participant S as IDCompositionSurface (OTW)
    participant D as rendering D3D11 device
    F->>S: BeginDraw(&rect, IID_ID3D11Texture2D, &texture, &offset)
    S->>D: a render-target texture, rect-sized, owned by this device
    S-->>F: texture, offset (0, 0)
    F->>F: eglCreatePbufferFromClientBuffer(EGL_D3D_TEXTURE_ANGLE, texture)
    F->>D: draw the layer
    F->>S: EndDraw()
    S->>S: copy the texture back into the surface's pixels
    F->>S: (device) Commit()
    Note over S: every target's tree is composed again
```

Three details came from how the caller uses the texture:

- **Which device owns it.** ANGLE accepts an `EGL_D3D_TEXTURE_ANGLE`
  buffer only if the texture belongs to ANGLE's own device. Firefox passes
  that device's DXGI side to `DCompositionCreateDevice3`, and OTW used to
  ignore the argument. The device is now remembered, and each `BeginDraw`
  texture is recorded as that device's (`GetDevice` answers with it).
- **What is in it.** Windows promises nothing about the pixels inside the
  update rectangle. OTW fills the texture with what the surface already
  holds there, so a program that redraws only part of the rectangle does
  not leave garbage behind.
- **One draw at a time.** A second `BeginDraw` before `EndDraw` returns
  `DCOMPOSITION_ERROR_SURFACE_BEING_RENDERED` (0x88980801). An `EndDraw`
  with no draw in progress returns `..._NOT_BEING_RENDERED` (0x88980802).

The surface keeps a reference to the lent texture until `EndDraw`. A
surface released in the middle of a draw takes the texture with it.

## A virtual surface a million pixels wide

`IDCompositionVirtualSurface` adds `Resize` and `Trim`. It exists so that
a program can have a very large surface and pay only for the parts it
uses. In Firefox's source, its older tile compositor (the `DCTile` path)
makes one 1,048,576 pixels on each side
and draws its tiles around (512K, 512K), with a visual offset of -512K
that brings them back on screen. As one ARGB array that would be 4 TiB.

OTW keeps a surface's pixels in 256 x 256 tiles in a sorted map, and
creates a tile only when something is written to it:

```
 virtual surface, 1M x 1M          tiles that exist
 +-------------------------+
 |                         |
 |            .            |       (2047, 2047) (2048, 2047)
 |           [##]  <- drawn|       (2047, 2048) (2048, 2048)
 |                         |
 +-------------------------+       4 tiles = 1 MiB, not 4 TiB
```

- `Trim(rects)` keeps only the pixels inside the given rectangles. Tiles
  left empty are dropped.
- `Resize` drops what falls outside the new size. Growing the surface
  again does not bring those pixels back.
- A pixel never drawn reads as transparent.

The surface reaches the compositor tile by tile. A visual's content used
to be a single picture at (0, 0). It is now a list of pictures, each at
its own place in the visual's space, and each tile becomes one layer
moved to that place. The composer already drew whole-pixel translations
row by row, and translating a tile by 524,288 and the visual back by
-524,286 is still exact in `f32` (24 bits of mantissa hold any integer up
to 16M). Tiles therefore stay on that fast path.

## The result

> Screenshot (headless runner on mini2, 1024x700, Firefox 161, GPU
> process, `layer-compositor-force-composition-surface`): the toolbar and
> the tab strip, the blue test page with its red box and "Hello
> DirectComposition" text, and Firefox's "Update available" panel with
> rounded, see-through corners. The trace shows a 1024x672 surface for
> the browser window and a 373x133 one for the panel, each drawn through
> repeated `BeginDraw` / `EndDraw` pairs (fourteen in all). `OTW_TRACE_EMBED`
> lists the window's picture as twelve tiles (4 x 3).

Unit tests now cover each behaviour the run depended on, with no Firefox
and no VM:

| Observed in the run | Unit test |
|---|---|
| `CreateSurface`, `SetContent`, then `Release`: the visual keeps the surface alive, draws show at `Commit` | `a_surface_the_program_let_go_of_lives_on_in_its_visual_and_shows_what_was_drawn` |
| the `BeginDraw` texture is the rendering device's, rect-sized, a render target, offset (0, 0) | `a_virtual_surface_shows_what_was_drawn_between_begin_draw_and_end_draw_on_commit` |
| a 1M x 1M surface drawn near 512K costs a few tiles | `a_virtual_surface_takes_memory_only_where_it_was_drawn` |
| a surface composes at its visual's offset, tile by tile | `a_surface_composes_tile_by_tile_where_its_visual_puts_it` |
| formats, alpha modes, sizes and draw states Windows refuses | `surfaces_are_made_only_as_direct_composition_allows` |
| `Trim`, `Resize`, `Scroll` | `resize_and_trim_discard_pixels_outside_what_stays`, `scroll_moves_pixels_within_the_clip` |
| vtable slots (`CreateSurface` at 8, `BeginDraw` at 3, `Trim` at 9) | `methods_sit_where_programs_call_them` |

## What it teaches

- **Trace before you build.** The issue listed surfaces, transforms,
  effects and animations. The trace showed that a real compositor uses
  only surfaces, and only on one of its paths.
- **"Lend a texture" APIs are about ownership.** What `BeginDraw` returns
  matters less than whose it is (the device ANGLE will check), how long it
  lives (until `EndDraw`, held by the surface), and what it holds at the
  start.
- **A virtual size is a promise about the address space, not about
  memory.** Tiles created on first write make "a million pixels wide"
  cost as much as what was actually drawn.
