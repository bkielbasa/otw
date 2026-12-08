---
title: "One texture, two devices: why a shared WebGL frame was black, and a compositor window that lives in another process"
date: 2026-12-08
issue: [218, 206]
tags: [firefox, graphics, d3d11, debugging, user32]
description: "A texture opened through its NT handle on a second Direct3D device must answer to that device, or ANGLE refuses it and the WebGL canvas composites black. And Firefox's GPU process needs DirectComposition and a window it can draw into across a process boundary."
---

Firefox now draws WebGL under OTW
([the previous post](2026-12-08-firefox-reaches-webgl.md)), but only with two
crutches: `webgl.angle.force-warp`, which puts the WebGL device and the
compositor on one Direct3D device, and the GPU process turned off. This post
removes the first crutch and works towards removing the second.

## 1. A black canvas on ANGLE's own device

Without `force-warp`, ANGLE makes WebGL's Direct3D 11 device as an ordinary
hardware device, separate from the device WebRender composites with. The page
itself was fine: `readPixels` read the cube back, and the page's title
reported `centre 0,0,255 err 0`. On screen the canvas was black.

The canvas travels between the two devices as a shared texture:

```mermaid
sequenceDiagram
    participant W as WebGL (ANGLE device A)
    participant D as OTW d3d11
    participant R as WebRender (compositor device B)
    participant E as ANGLE EGL stream (device B)
    W->>D: CreateTexture2D(SHARED_NTHANDLE | SHARED_KEYEDMUTEX)
    W->>D: IDXGIResource1::CreateSharedHandle
    D-->>W: NT handle
    W->>R: handle (via the compositor IPC)
    R->>D: B->OpenSharedResource1(handle)
    Note over D: before: the same object, GetDevice = A<br/>after: a new object over the same pixels, GetDevice = B
    D-->>R: ID3D11Texture2D
    R->>R: texture->GetDevice() == B ?
    R->>E: eglStreamPostD3DTextureANGLE(texture)
    E->>E: validateD3DTexture: texture device == ANGLE's device ?
```

OTW's `OpenSharedResource1` looked the handle up and returned the texture
object that the handle named, the one made on device A. The texture's
`GetDevice` therefore returned A, and two checks on the compositor side
failed:

- Firefox's `RenderDXGITextureHost` compares the texture's device with its
  own and, if they differ, treats the texture as left over from an
  "obsoleted device" and does not use it.
- ANGLE's `StreamProducerD3DTexture::validateD3DTexture` refuses a texture
  that was not "created on ANGLE D3D device" (`EGL_BAD_PARAMETER`).

The frame never reached the stream that WebRender samples from, so the
canvas stayed at its clear colour. With `force-warp`, A and B are the same
device, and that is why the workaround worked.

On Windows, opening a shared resource on another device gives that device
an object of its own: a separate COM object whose `GetDevice` is the opening
device, over the same video memory. OTW now does the same. On the device
that made the texture, the handle still opens the texture itself. On any
other device it opens a new `Resource` object, owned by the opening device,
that points at the same storage id. The storage goes away only when the
last object over it is released.

The unit test makes a texture with `NTHANDLE | KEYEDMUTEX` on one device,
shares it and opens it on a second device. It then checks:

- the opened object is a different object, and its `GetDevice` is the
  second device;
- both objects name the same pixels;
- the opened one has its own keyed mutex;
- opening the handle on the first device gives back the original texture;
- the storage outlives the release of either object alone.

> Screenshot (headless runner, 1024x700, `webgl.angle.force-warp` false):
> Firefox's toolbar, and in the page the 256x256 dark canvas with the cube,
> its blue top, cyan left and red right faces lit flat. The title reads
> `webgl: frame 16 centre 255,0,0 err 0`. The trace shows four
> `OpenSharedResource1` calls on the compositor device, each returning a
> new texture object.

On OTW's own kernel in a QEMU VM (four CPUs), the same page with the same
prefs shows the cube turning in the canvas. Its blue top, cyan and red
sides are lit, and the taskbar button reads `webgl: frame 5 centre...`.
Before the fix, that canvas was black.

## 2. The GPU process has no window to draw in

Firefox on Windows normally composites in a separate GPU process. Under OTW
that process started and stayed up (after the `IsGUIThread` fix of the last
post), but WebRender gave up at once:

```
RcANGLE(no compositor window)
```

Firefox's source explains it:

- The browser process decides how frames reach the screen. With the GPU
  process on, `gfxConfigManager` enables `WEBRENDER_DCOMP_PRESENT`, and the
  GPU process inherits the decision through the `UseWebRenderDCompWin`
  variable. Its `RenderCompositorANGLE` then insists on a compositor window
  (`GetCompositorHwnd()`).
- That window is made in `CompositorBridgeParent` only if
  `DeviceManagerDx::CanUseDComp()` is true. That, in turn, needs
  `DCompositionCreateDevice2` or `3` from `dcomp.dll`, and OTW had no
  `dcomp.dll` exports at all.

So the GPU process was told to present through DirectComposition, but it
could not make the device, and so it never made the window.

### What the GPU process needs

The compositor window belongs to the GPU process but appears inside the
browser process's window. The two processes cooperate like this:

```mermaid
sequenceDiagram
    participant B as browser process
    participant G as GPU process
    participant O as OTW
    G->>O: DCompositionCreateDevice3(dxgi device)
    G->>O: CreateWindowEx(MozillaCompositorWindowClass, WS_CHILD, parent: a hidden popup)
    G-->>B: compositor HWND (IPC)
    B->>O: SetParent(compositor HWND, browser HWND)
    Note over O: the child is another process's window: remember the host
    G->>O: GetClientRect(browser HWND)
    Note over O: another process's window: its published geometry
    G->>O: CreateTargetForHwnd(compositor HWND), CreateVisual, SetContent(swap chain)
    G->>O: CreateSwapChainForComposition, draw, Present
    O->>O: compose the target's visual tree
    O-->>B: frame for the browser window (posted, wakes it)
    B->>O: GetMessage / PeekMessage
    O->>O: copy the frame into the browser window's surface
```

OTW keeps each process's windows inside that process, so two pieces were
needed.

**DirectComposition.** `dcomp.dll` now gives a device over a Direct3D
device. Its objects are:

- targets, one per window;
- visuals, with an offset, a 2D transform, a rectangle or clip object,
  content and ordered children;
- rectangle clips.

DXGI now makes swap chains for composition. Each target's visual tree is
flattened into layers and composed into the window on `Commit`. It is
also composed whenever a swap chain the tree shows presents, because
WebRender presents without committing. Two details took care:

- The vtables. In `dcomp.h` each property has two overloads, such as
  `SetOffsetX(float)` and `SetOffsetX(IDCompositionAnimation*)`. In the
  vtable the animation overload comes first, the reverse of the header's
  order, so every slot after the first pair shifts by one if you follow
  the header. Unit tests pin the slots Firefox uses: `CreateVisual` at 6,
  `CreateTargetForHwnd` at 24, the visual's `SetOffsetX` at 4,
  `SetTransform` at 8, `SetClip` at 14, `SetContent` at 15 and
  `AddVisual` at 16.
- The float arguments. `SetOffsetX(float)` passes its value in XMM1 on
  x64, in S0 on ARM64 and on the stack for a 32-bit program.

**A window shown in another process's window.** Each process now
publishes its windows' sizes and visibility system-wide whenever it looks
for messages. That lets `GetClientRect`, `GetWindowRect` and
`IsWindowVisible` answer for another process's window. When the browser
process calls `SetParent` on the GPU process's window, OTW records the
browser window as its host. A frame composed for the compositor window is
then posted to the browser process, which copies it into its window's
surface the next time it looks for messages. From there the desktop (or a
headless screenshot) shows it like anything else the browser process drew.

### A null pointer with a wait behind it

With DirectComposition in place, the GPU process crashed every time on the
VM:

```
[eh] code [48, 8b, 01, 48, 8b, 80, 80, 00, 00, 00, ...] rcx 0x0
[eh] unhandled exception 0xc0000005 at 0x14db50e0 (xul.dll+0x3e250e0)
```

Both crash sites disassemble to the same few instructions:

```
lea   r14, [rsp+0x198]
mov   qword [r14], 0
mov   rcx, [rsi+0x40]          ; the D3D11 device
mov   rax, [rcx]
mov   rax, [rax]               ; QueryInterface
lea   rdx, [IID]               ; IDXGIDevice2
mov   r8, r14
call  [__guard_dispatch]       ; result not checked
xor   ecx, ecx ...
call  [CreateEventW]           ; (NULL, FALSE, FALSE, NULL)
mov   rbx, rax
mov   rcx, [r14]               ; the IDXGIDevice2: null
mov   rax, [rcx]               ; fault
mov   rax, [rax+0x80]          ; slot 16: EnqueueSetEvent
call  ...
mov   edx, 0xffffffff
call  [WaitForSingleObject]    ; INFINITE
```

Firefox waits for the GPU to finish the frame. It asks the device for
`IDXGIDevice2`, queues `EnqueueSetEvent(event)` and waits on the event
with no timeout. OTW's DXGI device answered only `IDXGIDevice` and
`IDXGIDevice1`, so the query left a null pointer behind, and Firefox does
not check the result. The device now answers `IDXGIDevice2` and `3`.
OTW's Direct3D 11 runs every draw before the call returns, so
`EnqueueSetEvent` sets the event at once.

### The result

> Screenshot (headless runner, 1024x700, `layers.gpu-process.enabled`
> true, WebGL in the content process): Firefox's toolbar, the canvas with
> the cube turning (blue front, red top), and over the page Firefox's
> update panel. All of it was drawn by the GPU process and arrived in the
> browser window through the compositor window. The title reads
> `webgl: frame 60 centre 0,0,255 err 0`. The GPU process's trace shows
> `DCompositionCreateDevice3`, `CreateTargetForHwnd`, three swap chains
> for composition set as visual content, and no `RcANGLE` error.

> Screenshot (VM, 1920x1080, the same prefs): first the canvas with the
> cube's red face (title `webgl: frame 6`). Three minutes later the page
> has drawn more than ten thousand frames (`webgl: frame 10242`), with
> Firefox's feature tour modal and its fox illustration drawn over a
> dimmed page.

The VM run is not clean yet. The first two GPU processes were killed
("Killing GPU process due to IPC reply timeout"), the second while it was
still busy in Direct3D calls. The third kept going until Firefox was
closed. Firefox gives a synchronous request to the GPU process a deadline,
and OTW's software rendering of a whole frame can miss it. That is a
follow-up.

## What it teaches

- **A shared resource is one memory and many objects.** Code on the
  receiving side checks `GetDevice`, so the object a device opens must be
  that device's own, even when the pixels are shared.
- **Read the decision in the program's own source.** The browser process
  decided the GPU process's presentation path, and one missing DLL export
  three calls away turned into "no compositor window". Searching the
  source for the message and walking back to `CanUseDComp` took minutes.
- **An unchecked `QueryInterface` is a contract.** As with the interfaces
  of the previous post, a refused query that the program does not check
  crashes later, at a call through null. Disassembling the crash site
  showed the IID, the vtable slot and the wait behind it.
