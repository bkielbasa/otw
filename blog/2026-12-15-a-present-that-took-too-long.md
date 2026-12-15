---
title: "A Present that took too long: how Firefox quietly turns its video overlay off, and what an NV12 view sees"
date: 2026-12-15
issue: [391, 380, 419]
tags: [firefox, d3d11, graphics, performance, debugging]
description: "Firefox times every Present of its video swap chain and drops the DirectComposition overlay for good after five presents of 2 ms or more. A compositor that composes inside Present loses the overlay without an error. Along the way: R8 and R8G8 views of an NV12 texture read different planes, and GetDimensions must return the plane's size."
---

If you implement Direct3D 11 and DirectComposition yourself, for example
in a compatibility layer, an emulator or a remote-desktop shim, Firefox
can stop using the path you just built. It logs no error and fails no
HRESULT. Its own heuristics notice that your implementation is slow in
one particular call, and it quietly falls back. This post covers one of
those heuristics. It also covers two NV12 details that make the fallback
path show the wrong colours.

The setting is OTW, which runs Windows programs on its own kernel, with
a software D3D11 device. The test is a page with
`<video src="clip-vp8.webm" style="border-radius: …">`. Firefox decodes
the VP8 frames on the CPU. With the video overlay on, its GPU process
then hands them to the compositor like this:

```mermaid
sequenceDiagram
    participant R as Firefox render thread
    participant D as D3D11 / DXGI
    participant C as DirectComposition
    R->>D: Map staging NV12, write Y and CbCr, Unmap
    R->>D: CopyResource to the NV12 texture
    R->>D: VideoProcessorBlt NV12 → BGRA swap chain buffer
    R->>D: video swap chain Present  (timed!)
    R->>C: visual SetContent(swap chain), rounded clip
    R->>C: Commit  (timed too)
```

## The symptom: 35 frames, then nothing

Once `ID3D11VideoDevice` and the video processor existed, the trace
looked right: `CreateVideoProcessorInputView`, `VideoProcessorBlt` and
`Present` on the swap chain made for a composition surface handle. The
rounded-rectangle clip got all eight `Set*Radius*` calls. Then, after
about 35 frames, the Blts stopped. The overlay visual was removed with
`RemoveVisual`. From then on WebRender drew the video itself, sampling
the NV12 texture in a shader. The page still played, so there was no
failure to see, only a different path.

No HRESULT in the trace was a failure. The clue was in `xul.dll`'s
strings: `Video swapchain present is slow` and the pref
`gfx.webrender.dcomp-video-check-slow-present`. The code is in
`RenderTextureHostUsageInfo::OnVideoPresent`:

```cpp
const auto maxPresentWaitDurationMs = 2;
const auto maxSlowPresentCount = 5;
if (aDurationMs < maxPresentWaitDurationMs) { mSlowPresentCount = 0; return; }
if (++mSlowPresentCount <= maxSlowPresentCount) return;
DisableVideoOverlay();
gfxCriticalNoteOnce << "Video swapchain present is slow";
```

`DCSurfaceVideo::PresentVideo` measures the time around
`mVideoSwapChain->Present()`. On the first present that span also covers
the buffer copy and an `EnqueueSetEvent` wait. Six presents in a row at
2 ms or more, and the overlay is off for the rest of the process. There
is a similar check on `Commit`, with a 20 ms threshold, but it only
writes a note.

## Why our Present was slow

On Windows, `Present` on a composition swap chain queues the buffer, and
DWM composes it later on its own schedule. OTW's first version composed
the whole DirectComposition target, every visual, clip and transform in
software into the window, inside `Present`. That is correct, because the
frame shows without a `Commit`, which some programs rely on. But it took
far longer than 2 ms.

```mermaid
flowchart LR
    subgraph Before
      P1[Present] --> C1[compose whole target<br/>in software] --> R1[return] --> M1[Commit] --> C2[compose again]
    end
    subgraph After
      P2[Present] --> K[mark target pending] --> R2[return]
      M2[Commit / vblank /<br/>call a frame later] --> C3[compose once]
    end
```

Before the change, every video Present paid for a full software
composition, and Firefox counted it as slow every time.

## The fix: compose after Present returns

`Present` now only marks the targets that show the swap chain as
pending, with a time stamp. Three things compose a pending target:

1. the composition device's `Commit` (Firefox commits every frame);
2. `IDXGIOutput::WaitForVBlank`, the vertical blank, where DWM would
   show the frame (Firefox's vsync thread calls it 60 times a second);
3. any D3D call at least 1/60 s after the Present, so a program that
   only presents and never commits still sees its frames, one frame
   late at most.

After the change the overlay stayed on for the whole four-minute run:
826 Blts, the last one near the end of the log. The corners on screen
come from DirectComposition's rounded clip, not from WebRender.

## The fallback path had wrong colours too

Before the fix, the WebRender fallback showed a picture in shades of
green and cyan. That is what you get when the chroma is wrong. WebRender
draws an NV12 texture through two shader resource views of the same
texture:

| view format | plane | size (320x240 frame) |
|---|---|---|
| `DXGI_FORMAT_R8_UNORM` (P010: `R16_UNORM`) | luma | 320 x 240 |
| `DXGI_FORMAT_R8G8_UNORM` (P010: `R16G16_UNORM`) | Cb, Cr | 160 x 120 |

```
NV12 subresource, 320x240, pitch 320
+-------------------------------+  row 0
|  Y  (320 x 240, 1 byte)       |   <- R8 view
+-------------------------------+  row 240
|  CbCr pairs (160 x 120, 2 B)  |   <- R8G8 view
+-------------------------------+  row 360
```

The view's format chooses the plane. Our sampler ignored that and read
the R8G8 view from byte 0, which is luma, so Cb and Cr were luma values:
green. After that was fixed, the chroma landed at half its x position.
The shader divides texel coordinates by `GetDimensions` (DXBC
`resinfo`), and we returned the texture's 320 x 240 rather than the
chroma plane's 160 x 120. Both are now pinned by unit tests: a 4x2 NV12
texture with known bytes, read through each view with `ld`, `sample` and
`resinfo`.

The colours were also wrong because the frames were never filled. Firefox
only writes its NV12 textures when
`ID3D10Multithread::GetMultithreadProtected` says TRUE. It turns
protection on, releases the lock interface, and later asks for it
again. Our lock object was freed at refcount 0 and came back
unprotected. On Windows that state belongs to the device, not to the
interface pointer.

## What to take away

- A program can test your implementation's speed, not only its results.
  Firefox times `Present` and `Commit`. If a fast path quietly disappears,
  search the binary's strings for "slow" before you look for a failed
  call.
- Keep work out of calls that are asynchronous on the real system.
  `Present` on Windows queues; it does not compose. Do the work at the
  next natural sync point (`Commit`, vblank) and keep a time-based
  fallback for programs that never reach one.
- For planar video formats, a view's format chooses the plane, and every
  size query on that view must return the plane's size, not the
  resource's.
