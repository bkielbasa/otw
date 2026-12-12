---
title: "A surface that is only a name: composition surface handles, IDXGIFactoryMedia, and why Firefox's video overlay still won't start"
date: 2026-12-12
issue: [379, 235]
tags: [firefox, graphics, d3d11, testing]
description: "DirectComposition can show a swap chain it never sees: the program makes a kernel handle, binds a swap chain to it through IDXGIFactoryMedia, and gives a visual a surface made from the handle. OTW now supports that, along with surface factories and surfaces made from a window. Firefox's video overlay, which uses all of it, still needs a Direct3D video processor that OTW does not have."
---

After #235, OTW's `dcomp.dll` had surfaces and virtual surfaces. Three
`IDCompositionDevice2` methods still returned `E_NOTIMPL` with a null
object: `CreateSurfaceFactory`, `CreateSurfaceFromHandle` and
`CreateSurfaceFromHwnd` (#379). The second one is how Firefox puts video on
screen through DirectComposition, so it was the one to understand first.

## A handle stands for the surface

Most DirectComposition content is an object that you pass to
`IDCompositionVisual::SetContent`: a swap chain made for composition, or a
surface. The video path adds a step in between. The object is a **kernel
handle**, and the swap chain and the visual each refer to it separately:

```mermaid
sequenceDiagram
    participant F as Firefox GPU process (DCSurfaceVideo)
    participant DC as dcomp.dll
    participant DX as DXGI (IDXGIFactoryMedia)
    participant V as visual
    F->>DC: DCompositionCreateSurfaceHandle(COMPOSITIONOBJECT_ALL_ACCESS, NULL, &h)
    DC-->>F: h (an NT handle)
    F->>DX: adapter->GetParent(IID_IDXGIFactoryMedia)
    F->>DX: CreateSwapChainForCompositionSurfaceHandle(device, h, desc, NULL, &chain)
    F->>DC: CreateSurfaceFromHandle(h, &surface)
    F->>V: SetContent(surface)  (or SetContent(chain))
    loop every frame
        F->>F: VideoProcessorBlt(decoded frame into chain's back buffer)
        F->>DX: chain->Present(0, 0)
        Note over V: the frame shows with no Commit
    end
    F->>F: CloseHandle(h) when the video goes
```

Because a handle can be duplicated, a swap chain made in one process can
be shown by a visual in another. Firefox's media engine path
(`DCSurfaceHandle`) relies on that: the decoder process gives the GPU
process a handle and keeps the swap chain itself.

## What OTW does with it

The handle is a kernel event object, the same kind of handle that
`IDXGIResource1::CreateSharedHandle` already returned. That way
`CloseHandle` works without special cases. OTW also gives each handle an
internal id, and that id is what gets bound:

| object | keeps |
|---|---|
| swap chain made by `CreateSwapChainForCompositionSurfaceHandle` | the handle's id (`SwapChain::surface`) |
| surface from `CreateSurfaceFromHandle` | `Source::Handle(id)` |
| surface from `CreateSurfaceFromHwnd` | `Source::Window(hwnd)` |

Kernel handle numbers get reused. If Firefox closes a video's handle and
the next `DCompositionCreateSurfaceHandle` returns the same number, the
new handle gets a new id, so it can't pick up the old video's swap chain.

When the target is composed, a surface made from a handle shows whichever
live swap chain carries its id. `DCSurfaceVideo` makes a new swap chain on
the same handle whenever the video's size or format changes, so the newest
swap chain made for a handle takes the id over and the older one stops
showing. A `Present` on a handle's swap chain recomposes every target
whose tree contains the swap chain or a surface made from its handle. This
is the same rule #206 introduced for swap chains for composition: Windows'
compositor picks up a presented frame without a `Commit`.

The other two methods were small once surfaces existed:

- `CreateSurfaceFactory(renderingDevice)` returns an
  `IDCompositionSurfaceFactory`. Its `CreateSurface` and
  `CreateVirtualSurface` follow the device's rules, but `BeginDraw` hands
  out textures that belong to the **factory's** Direct3D device. That
  matters for the reason #235 found: ANGLE only accepts a texture from its
  own device.
- `CreateSurfaceFromHwnd(hwnd)` shows another window's picture, opaque,
  as it is at each `Commit`.

`IDXGIFactoryMedia::CreateDecodeSwapChainForCompositionSurfaceHandle` (the
YUV decode swap chain that Chromium uses) returns `DXGI_ERROR_UNSUPPORTED`
with a null object. There are no decoder buffers to present.

## Why Firefox still won't use it

Firefox's `xul.dll` loads `DCompositionCreateSurfaceHandle` by name and
asks for `IDXGIFactoryMedia`. But every frame of `DCSurfaceVideo` goes
through a Direct3D 11 **video processor**. Its log strings say so:
"Failed to create VideoProcessorEnumerator", "Failed on
CallVideoProcessorBlt!". OTW has no `ID3D11VideoDevice`, so Firefox
cannot fill a video swap chain and drops the overlay, and video goes
through WebRender's normal path. Because of that, a Firefox VM run can't
show this code working yet. Real programs would first need a video
processor (filed as a follow-up).

## Tests instead of a video

Each behaviour is pinned by a unit test in
`src/win32/d3d11/api/composition.rs` that calls the methods in the order
Firefox does:

- `a_swap_chain_for_a_surface_handle_shows_through_the_surface_made_from_the_handle`:
  the handle export, `GetParent(IDXGIFactoryMedia)` (whose
  `QueryInterface` answers for the factory), handles that are refused, a
  `Present` that shows the frame without a `Commit`, a second swap chain
  on the same handle taking over, and the visual being the surface's last
  holder.
- `a_surface_factory_makes_surfaces_drawn_with_its_own_device`: a
  `BeginDraw` texture's `GetDevice` is the factory's device, not the
  composition device's.
- `a_surface_from_a_window_shows_the_window_at_each_commit`: the window's
  new picture appears at the next `Commit`, not before.

The vtable test checks `CreateSurfaceFromHandle` at slot 25 and
`CreateSurfaceFromHwnd` at slot 26 of `IDCompositionDesktopDevice`, and
the IDXGIFactoryMedia and surface factory vtables against the SDK
headers.

The lesson is the same as #235's, from the other direction. Before
building a path for a real program, check what the program needs in order
to reach it. Here everything on the DirectComposition side is now in
place, and the missing piece is a different interface.
