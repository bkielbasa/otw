---
title: "Firefox reaches WebGL: an adapter with a driver, a keyed mutex nobody checked for, and a view description four bytes too long"
date: 2026-12-08
issue: [192, 206, 218]
tags: [firefox, graphics, d3d11, debugging, kernel]
description: "Seven separate reasons why Firefox under OTW never drew a WebGL page: one pref file, one invisible graphics adapter, three missing D3D11 interfaces, four bytes too many over ANGLE's stack cookie, and a TLS block the threads on other CPUs never got."
---

OTW has a software Direct3D 11 and now an HLSL compiler, so ANGLE, the
library Firefox uses to put WebGL on top of Direct3D, should have had
everything it needs. But a page with a spinning cube only ever got the
title our test page sets when `getContext("webgl")` returns null:
`webgl: no context`. `d3d11.dll` was never loaded, and there was not a
single Direct3D call in the trace.

The cause was not a single bug. It was a chain of them, and each fix
showed the next one. This post covers each link in the chain, the evidence
that pointed to it, and what it takes before Firefox will even try a GPU.

```mermaid
flowchart TD
    A["no context, no d3d11.dll"] -->|"pref file: layers.acceleration.disabled"| B["HW compositing off: D3D11 never tried"]
    B -->|"prefs undone"| C["GfxInfo: no adapter, no driver version"]
    C -->|"adapter in the device manager"| D["D3D11CreateDevice, then a crash"]
    D -->|"IDXGIKeyedMutex"| E["texture sharing check fails"]
    E -->|"IDXGIResource1 + ID3D11Device1"| F["ANGLE compiles shaders, then __fastfail"]
    F -->|"20-byte view description"| G["pbuffer from the back buffer: EGL_BAD_PARAMETER"]
    G -->|"GetDevice gives the right device"| H["WebRender on ANGLE, but WebGL disabled"]
    H -->|"webgl.allow-in-parent"| I["the cube draws in the headless runner"]
    I -->|"TLS for threads on other CPUs"| J["the cube draws on the VM"]
```

## 1. The pref file that turned it all off

`about:support` gives the reason for every graphics decision, so the first
step was to load it in the headless runner and screenshot it page by page.
It said:

| Feature | Status |
|---|---|
| `HW_COMPOSITING` | user disabled by `layers.acceleration.disabled=true` |
| `D3D11_COMPOSITING` | unavailable: `FEATURE_FAILURE_D3D11_NEED_HWCOMP` |
| `WEBRENDER_DCOMP_PRESENT` | requires the GPU process |
| WebGL | disabled |

The Firefox folder used for testing carries a `defaults/pref/otw.js` from
OTW's early days, before there was any Direct3D. It sets
`layers.acceleration.disabled`, `gfx.webrender.software`, and turns off the
GPU process and Direct2D. With those prefs Firefox never even calls
`D3D11CreateDevice`. Every run in this post after this point puts them back
in the profile's `user.js` (runs since then leave the file out of their copy
of Firefox and change no graphics pref, #2966):

```js
user_pref("layers.acceleration.disabled", false);
user_pref("gfx.webrender.software", false);
```

## 2. An adapter with no driver

With the prefs undone, `about:support` showed GPU #1 with an empty vendor,
device, and driver version. Firefox's `GfxInfo` does not ask DXGI who the
adapter is. It goes through the device manager:

```mermaid
sequenceDiagram
    participant F as Firefox GfxInfo
    participant U as user32
    participant S as setupapi
    participant R as registry
    F->>U: EnumDisplayDevicesW(0)
    U-->>F: DeviceString, DeviceID "PCI\VEN_1414&DEV_008C...", DeviceKey
    F->>S: SetupDiGetClassDevsW({4d36e968-...} display class)
    S-->>F: device set
    F->>S: SetupDiEnumDeviceInfo / GetDeviceRegistryPropertyW(SPDRP_DRIVER)
    S-->>F: "{4d36e968-...}\0000"
    F->>R: HKLM\...\Control\Class\{4d36e968-...}\0000
    R-->>F: DriverVersion 10.0.19041.3636, DriverDate
```

OTW returned no DeviceID, an invalid device set, and no
`SetupDiGetDeviceRegistryPropertyW` at all. Firefox's blocklist treats an
unknown driver version as blocked for Microsoft adapters (`MicrosoftAll`
with a driver below 6.2 is blocked). OTW's adapter is now one identity in a
single module (`src/win32/gpu.rs`): Microsoft Basic Render Driver,
0x1414/0x008C, the same as WARP. Each of the paths above reports it, and the
registry holds its class key with a Windows 10 driver version. After that
fix, `D3D11CreateDevice` showed up in the trace.

## 3. A keyed mutex nobody checked for

The next run crashed straight after the device was created. Firefox's
`D3D11Checks::DoesTextureSharingWork` creates a texture with
`MiscFlags = D3D11_RESOURCE_MISC_SHARED_NTHANDLE | SHARED_KEYEDMUTEX`
(0x900). It then does this:

```cpp
RefPtr<IDXGIKeyedMutex> mutex;
texture->QueryInterface((IDXGIKeyedMutex**)getter_AddRefs(mutex));
mutex->AcquireSync(0, INFINITE);   // no check of the QI's result
```

On Windows that QI cannot fail for such a texture, so nothing checks it.
OTW answered `E_NOINTERFACE`, and Firefox called through a null pointer.
Now a resource answers `IDXGIKeyedMutex` when its MiscFlags carry
`SHARED_KEYEDMUTEX`. Every OTW device draws synchronously on the calling
thread, so the lock is always free and `AcquireSync` succeeds at once.

The first version of this fix still crashed, because it read the flag at
the wrong offset. In `D3D11_TEXTURE2D_DESC`, MiscFlags is at byte 40, not
36 (`Usage` 28, `BindFlags` 32, `CPUAccessFlags` 36, `MiscFlags` 40). The
unit test now creates the texture through the real `CreateTexture2D` with a
description laid out field by field, so the offset is checked against the
same code that stores it.

The same check then wanted `IDXGIResource1::CreateSharedHandle`, which makes
an NT handle (OTW uses a kernel event object, mapped to the texture), and
`ID3D11Device1::OpenSharedResource1` to open it again. WebRender also asks
for `ID3D10Multithread`. All three now exist, along with the rest of
`ID3D11Device1`'s methods. The ones nobody calls return `E_NOTIMPL`.

## 4. Four bytes over the stack cookie

Now `libEGL.dll` and `libGLESv2.dll` loaded, and ANGLE called `D3DCompile`
for WebRender's shaders. Then the process died with:

```
guest execution error: unhandled CPU interrupt 41
```

Interrupt 0x29 is `__fastfail`. In MSVC code it most often means the `/GS`
stack cookie check failed. ANGLE's `GetRTVSubresourceIndex` calls
`ID3D11RenderTargetView::GetDesc` into a `D3D11_RENDER_TARGET_VIEW_DESC`
on its stack. That struct is 20 bytes. OTW wrote 24 bytes for every kind
of view:

```
 rsp+0x20  D3D11_RENDER_TARGET_VIEW_DESC  (20 bytes: Format, ViewDimension, union of 3 x u32)
 rsp+0x34  security cookie                <- OTW's 21st..24th byte landed here
```

Shader resource views and depth-stencil views really are 24 bytes (a
texture-cube array view needs four u32s, and a DSV has its `Flags`). Render
target views and unordered access views are 20. Each view now returns its
own size, and a unit test pins all four sizes by checking for a sentinel
just past each description.

## 5. A back buffer from the wrong device

Firefox's chrome (the tabs and toolbar) was now drawn by hardware WebRender
through ANGLE. The page area, though, stayed blank. The log said why:

```
Failed to create Pbuffer of back buffer error: 0x300c Size : Size(921,604)
RcANGLE(resize buffer failed)
Fallback WR to SW-WR + D3D11
```

0x300C is `EGL_BAD_PARAMETER`. `RenderCompositorANGLE` wraps the swap
chain's back buffer in an EGL pbuffer
(`eglCreatePbufferFromClientBuffer(EGL_D3D_TEXTURE_ANGLE)`). ANGLE checks
that the texture's `GetDevice` is ANGLE's own device. Firefox makes two
devices, a compositor device and a content device. OTW's `GetDevice`
returned the first device in the process for every object, so the check
failed for the second one. Now each object remembers the device whose
method created it (the swap chain's back buffer belongs to the swap chain's
device), and `GetDevice` returns that one.

## 6. WebGL without a GPU process

With WebRender on ANGLE, the page loaded, but the title changed to
`webgl: no context: WebGL disabled, see about:support for why`. That text
comes from `ClientWebGLContext::CreateHostContext`, and the flag behind it
is set in `gfxPlatform::InitWebGLConfig`:

```cpp
if (!gfxConfig::IsEnabled(Feature::GPU_PROCESS) && !IsHeadless() &&
    !StaticPrefs::webgl_allow_in_parent_AtStartup()) {
  featureWebGL.Disable(FeatureStatus::UnavailableNoGpuProcess, ...);
```

Recent Firefox only allows WebGL in a GPU process. With
`webgl.allow-in-parent` set to true (or with the GPU process enabled),
the page draws:

> Screenshot (headless runner, 1024x700): Firefox's toolbar at the top, and
> in the page a 256x256 dark canvas with a cube in it, red, cyan and blue
> faces lit flat. The title, which the page updates each frame, reads
> `webgl: frame 54 centre 0,0,255 err 0`. The centre pixel is read back
> through `readPixels`, and no GL error occurred.

The GPU process route was blocked by one more thing. Every GPU process
crashed with `int 3` right after `xul.dll` loaded, and the stub report
showed one call: `USER32!IsGUIThread` returning 0. Firefox asserts
`IsGUIThread(TRUE)` so that the thread gets a message queue. Every OTW
thread already has one, so `IsGUIThread` now returns TRUE. With that fix
the GPU process stayed up, but its compositor then reported
`RcANGLE(no compositor window)`. The window that the GPU process parents
to the browser window of another process did not exist yet under OTW
(#206), so the runs in this post have WebGL in the parent process. It does
now: with Firefox's own settings the cube draws in the GPU process.

## 7. On real CPUs: a thread-local variable with no block

All of the above ran in OTW's headless runner, where the program's
threads take turns on one emulated CPU. On the VM, OTW's own kernel runs
the same Firefox with its threads in parallel on four CPUs. There, Firefox
died two seconds after it started:

```
[eh] unhandled exception 0xc0000005 at 0x1e2f9003 (libGLESv2.dll+0xc9003)
```

The disassembly at that offset is MSVC's implicit TLS access:

```
mov  ecx, [rip+_tls_index]      ; libGLESv2's TLS slot
mov  rdx, gs:[0x58]             ; TEB.ThreadLocalStoragePointer
mov  rbx, [rdx+rcx*8]           ; this thread's block for libGLESv2: null
mov  [rbx+8], rax               ; fault
```

`libGLESv2.dll` has a TLS directory, and Firefox loads it with
`LoadLibrary` long after its threads exist. Like Windows Vista and later,
OTW then gives every existing thread a longer TLS array that includes a
block for the new module. But the runner keeps its threads in three
places: the threads running now, the ones waiting for their turn and, with
several CPUs, worker tasks of their own. Only the first two got the new
block.

```mermaid
flowchart LR
    L["LoadLibrary(libGLESv2)"] --> A["add_tls: grow every thread's array"]
    A --> R["running threads: grown"]
    A --> W["waiting threads: grown"]
    A -.->|"before the fix: skipped"| K["worker tasks on other CPUs"]
    K --> F["gs:[0x58][index] = null: access violation"]
```

The set of threads is now one function of all three lists, with each TEB
counted once, and it is tested on the host.

The VM run used the same prefs as above plus `webgl.angle.force-warp`. The
cube page in Firefox, on OTW on a QEMU VM:

> Screenshot (VM, 1920x1080): Firefox's window with the 256x256 canvas at
> the top left and the cube turning in it. Over the shots taken 40 seconds
> apart, the red face gives way to cyan and then blue (the centre pixel
> reads 255,0,0, then 0,255,255, then 0,0,255).

Without `force-warp`, ANGLE makes its WebGL device as an ordinary hardware
device. `readPixels` still returns the cube (the page's title reports
`0,0,255 err 0`), but the canvas shows black on screen. Somewhere in the
path that shares frames between the WebGL device and the compositor, the
pixels get lost. That is #218.

## What it teaches

- **Read the decision log before the code.** `about:support` named the
  pref behind the first failure in one line. That was faster than any
  trace.
- **Unchecked QIs are a contract.** Firefox calls methods on interfaces it
  never checks for, because Windows always provides them for a texture
  created with those flags. An emulated API has to supply what the flags
  imply, not only what is asked for.
- **Struct sizes are per type, not per family.** Four extra bytes did not
  corrupt any data that was used. They hit the one word that `/GS` checks,
  and the program ended with an interrupt number rather than an access
  violation. An unexplained `int 0x29` is worth checking against every
  out-parameter write just before it.
- **"The first device" is a guess.** A process with two devices notices
  when a child object reports the wrong parent.
