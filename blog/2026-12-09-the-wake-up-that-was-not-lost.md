---
title: "The wake-up that was not lost: Firefox's GPU process, an idle main thread, and a compositor waiting on its render thread"
date: 2026-12-09
issue: [255, 233]
tags: [firefox, graphics, d3d11, debugging, concurrency, performance]
description: "Firefox killed its first GPU process for an IPC reply timeout while the process's main thread sat idle in its message wait. That looked like a lost wake-up. Naming the threads and tracing semaphores showed it was the compositor thread waiting on a render thread that needed more than 10 s for one frame. The fix splits Direct3D 11's pixel stage across the processors."
---

With its GPU process on, Firefox under OTW killed the first GPU process
about ten seconds after it started:

```
[GFX1-]: Killing GPU process due to IPC reply timeout
```

The browser sends some messages to the GPU process synchronously and waits
for the answer, up to 10 s (`layers.gpu-process.ipc_reply_timeout_ms`). The
previous round of work (#233, #234) took the worst draws from ten seconds to
about one, and the kill still happened. OTW's `OTW_TRACE_LONG_WAITS` logs
what each thread of a process is waiting for when another process ends it,
and for the killed process it said:

```
[wait] process 0x1088 thread 4236 has waited 5241 ms for messages when it is ended
[wait] process 0x1088 thread 4280 has waited 32 ms for event 0x2d6 (manual) when it is ended
```

Thread 4236 is the process's main thread. Thread 4280 had read the browser's
request from the pipe within milliseconds. So the request reached the
process and the main thread did nothing with it. That pattern usually means
a lost wake-up: the IO thread posts a message to the main thread's message
window, and the main thread's `MsgWaitForMultipleObjectsEx` does not see it.
OTW had recently changed how a thread waiting for messages parks (#228), so
that was the first suspect, and it was filed as #255.

## Not a lost wake-up

Before looking for a race, I checked whether one was even possible. OTW's
message wait parks for at most 10 ms (`MESSAGE_PARK_LIMIT_MS`) and then looks
at the queue again, whether a wake-up came or not. A lost wake-up costs
10 ms there, not 5 s. For the main thread to stay idle for 5 s, there had to
be nothing for it in its queue. And there was no reason why there should have
been: the main thread does not answer this message at all.

The text of the kill points to the real owner.
`CompositorManagerChild::ShouldContinueFromReplyTimeout` prints it, so the
timed-out request is on the `PCompositorManager` channel. In the GPU process,
that channel and the `PCompositorBridge` actors under it run on the
**compositor thread**, not on the main thread.

A list of thread numbers can't tell you which one is the compositor. Firefox
names its threads with `SetThreadDescription`, and OTW used to drop the
names. Now it keeps them, and the same log reads:

```
[wait] process 0x1088 thread 4288 "Compositor" has waited 10023 ms for semaphore 0x2e0 when it is ended
[wait] process 0x1088 thread 4236 "MainThread" has waited 5508 ms for messages when it is ended
[wait] process 0x1088 thread 4280 "IPC I/O Child" has waited 50 ms for event 0x2d6 (manual) when it is ended
```

The compositor had been blocked for exactly the browser's 10 s on a
semaphore. The idle main thread was a red herring.

## Who was supposed to release it

To find out what the semaphore was, I added `OTW_TRACE_SEMAPHORES`. It logs
each `CreateSemaphore`, `ReleaseSemaphore` and wait, together with the return
addresses into loaded modules on the caller's stack. Mozilla publishes
Breakpad symbols for release builds (`symbols.mozilla.org`, keyed by the
PDB's GUID and age, which are in `xul.dll`'s debug directory), so a short
script turned `xul.dll+0x...` into function names:

```
[sem] thread 4284 "Compositor" waits for 0x2dc: nss3.dll+0x209e0e ... mozilla::layers::SynchronousTask::Wait+0x2e ... mozilla::wr::WebRenderAPI::DestroyRenderer+0xa0
[sem] thread 4288 "Renderer" releases 0x2dc by 1: nss3.dll+0x2001e5 mozilla::wr::RenderThread::RunEvent+0xd5 mozilla::wr::RenderThread::HandleFrameOneDocInner+0x425 ...
```

The code in `nss3.dll` is NSPR. On Windows, NSPR builds its condition
variables from a semaphore per thread: `PR_WaitCondVar` waits on the
thread's semaphore, and a notify releases it. So the semaphore is the
compositor thread's own semaphore, and the thread that releases it is
WebRender's **render thread**. Each time, the compositor sits in a
`SynchronousTask`. It has posted work to the render thread (create a
renderer, destroy one, flush a frame) and waits until the render thread
gets to it.

The render thread runs events one at a time. During the ten seconds it was
busy with this:

```
[d3d] process 0x1084 thread 4288: D3D_Context_DrawIndexedInstanced took 1338 ms
[d3d] process 0x1084 thread 4288: D3D_Context_DrawIndexedInstanced took 1043 ms
[d3d] process 0x1084 thread 4288: D3D_Context_DrawIndexedInstanced took 671 ms
[d3d] process 0x1084 thread 4288: D3D_Context_DrawIndexedInstanced took 559 ms
[d3d] process 0x1084 thread 4288: D3D_Context_DrawIndexedInstanced took 1169 ms
[d3d] process 0x1084 thread 4288: D3D_Context_DrawIndexedInstanced took 1177 ms
[d3d] process 0x1084 thread 4288: D3D_Context_DrawIndexedInstanced took 1346 ms
```

(This is a later run, where the GPU process is 0x1084 and its render thread
happens to be 4288.) Each line is one draw into a 512 × 512 picture-cache
tile. These alone add
up to 7.3 s, and the draws under the 500 ms logging threshold come on top.
The first frame took longer than the browser's deadline. The compositor's
synchronous task waited behind that frame, and the browser's synchronous
message waited behind the compositor.

```mermaid
sequenceDiagram
  participant B as Browser main thread
  participant IO as GPU: IPC I/O Child
  participant C as GPU: Compositor
  participant R as GPU: Renderer
  participant M as GPU: MainThread
  R->>R: frame 1: 512×512 draws, ~1 s each
  B->>IO: sync PCompositorBridge message (10 s to answer)
  IO->>C: dispatch to the compositor's event queue
  C->>R: post a task to the render thread
  C->>C: SynchronousTask::Wait (NSPR condvar = semaphore)
  Note over M: idle in MsgWaitForMultipleObjectsEx (not involved)
  R->>R: still drawing frame 1 ...
  B--xB: 10 s: "Killing GPU process due to IPC reply timeout"
```

## The fix: the pixel stage on all processors

OTW's Direct3D 11 runs shaders with a DXBC interpreter, and it ran a whole
draw on the calling thread. The machine has four processors, and the GPU
process left three of them idle while the render thread shaded pixels.
OTW's OpenGL and GDI already split big fills into bands of rows
(`platform::parallel`, #164). Direct3D 11 draws now do the same:

1. The vertex, hull, domain and geometry stages run first, on the calling
   thread, for every instance. They produce the list of primitives the
   rasterizer takes.
2. If the draw covers at least 16K pixels, has a pixel shader and writes no
   UAVs from it, the clip rectangle is cut into bands of whole rows, two per
   processor and at least 16 rows each. Each render target and the depth
   buffer are split the same way, with `split_at_mut`, into disjoint row
   slices.
3. Each band rasterizes **all** the primitives, in order, clipped to its
   rows, and runs the depth and stencil tests, the pixel shader and the
   blend on its own slices.

This ordering argument is what makes the split safe. Direct3D requires that
the writes to a pixel happen in primitive order. A pixel belongs to exactly
one band, and its band processes the primitives in order, so every pixel
sees the same sequence of tests and blends as on one processor. Derivatives
are not a problem either: a pixel's quad neighbours are computed from the
triangle's plane, not read from the target. A pixel shader that writes UAVs
is different, because it can write anywhere, so it stays on one processor.

```mermaid
flowchart LR
  V["vertex / hull / domain / geometry<br/>(calling thread)"] --> P["primitives, in order"]
  P --> B0["band 0: rows 0–63<br/>raster + depth + PS + blend"]
  P --> B1["band 1: rows 64–127"]
  P --> B2["..."]
  P --> B7["band 7: rows 448–511"]
  B0 & B1 & B2 & B7 --> T["render target / depth:<br/>disjoint row slices"]
```

For the split, the shaders had to be shareable between threads. Shaders,
input layouts and stream-output declarations moved from `Rc` to `Arc`.
Everything else a band needs (the resources, the pipeline state) is read
only, and each band builds its own interpreter state and its own cache of
decoded compressed textures.

A unit test draws twelve overlapping, half-transparent, depth-tested
triangles into a 200 × 200 target on 1, 3 and 8 "processors" and requires
the colour and depth bytes to be identical. Two more tests pin the band
layout and the row slicing.

## On the VM

| | before | after |
|---|---|---|
| 512 × 512 WebRender draw | 1.0–1.38 s | 0.75–0.79 s |
| first GPU process | killed after ~10 s (3 runs of 3) | runs for the whole 4 minutes (2 runs of 2) |
| GPU processes started | 2 | 1 |

The gain is less than 4×. The vertex stages still run on one thread, and on
bare metal the helpers share the four processors with the other threads of
Firefox, all of them busy during start-up. But it is enough: the first
frame now finishes inside the deadline, and the page draws its WebGL cube
through the first GPU process. Shading itself is still slow, about 3 µs per
pixel for WebRender's brush shaders, and the interpreter is the next thing
to make faster (#260).

## What it teaches

- **Check whether a lost wake-up can even cost that much.** A wait that
  looks at its condition again every 10 ms cannot lose 5 s to a missed
  notify. The time has to be going somewhere else.
- **Find the thread that owns the message before you suspect the one that
  is idle.** In Chromium-style IPC, an actor is bound to one thread. The
  error text (`CompositorManagerChild::...`) said which protocol timed out,
  and the protocol said which thread answers it.
- **Thread names are cheap evidence.** `SetThreadDescription` costs a
  string per thread. Keeping it turned "thread 4288 waits for a semaphore"
  into "the Compositor waits, the Renderer releases".
- **Release builds have public symbols.** With Mozilla's symbol server and
  the PDB GUID from the DLL, stack addresses from an emulator's own log
  become function names, without a debugger.
- **Order per pixel is all the output merger needs.** Splitting by rows
  and keeping the primitive order within each band parallelizes the pixel
  stage without changing a single byte of the output.
