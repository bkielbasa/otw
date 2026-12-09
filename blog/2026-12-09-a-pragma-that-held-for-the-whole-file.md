---
title: "Text behind the camera: a #pragma pack_matrix that held for the whole file, and every glyph with w < 0"
date: 2026-12-09
issue: [234, 233]
tags: [firefox, graphics, d3d11, debugging, locking]
description: "With WebRender on Direct3D 11, Firefox drew its toolbars but no text. Every glyph quad was clipped away, because OTW's HLSL compiler read ANGLE's `#pragma pack_matrix(row_major)` as a switch for the whole file. In fact the pragma only holds until the next one, so the projection matrix was read transposed."
---

When Firefox runs WebRender on Direct3D 11 under OTW (no WARP, the GPU
process on or off), it draws the toolbar, the buttons, the WebGL cube and the
panels, but not a single letter. The tab has no title, the address bar is
empty, and the update panel is a white box with an underline and two empty
buttons. The same page with `webgl.angle.force-warp` or with software
WebRender has text. So the fault is somewhere between ANGLE, OTW's Direct3D 11
and OTW's HLSL compiler.

## Where the glyphs went

WebRender draws text in two steps. First it uploads the rasterized glyphs into
an R8 texture cache. Then it draws one quad per glyph with the `ps_text_run`
shader, which samples that cache. The glyph upload was the first suspect,
because ANGLE uploads through a pixel buffer and a geometry shader, and those
paths are new. So the first trace (`OTW_TRACE_D3D_DRAWS`) counted the
non-zero bytes of every one-byte texture a draw reads, and the pixels each
draw changed:

```
[d3d-update] r41/0 f61 512x512x1 box Some([0, 0, 0, 113, 180, 1]) pitch 512
[d3d-draw] Indexed(6, 0, 0, 20, 0) rt Some("r45 f61 2048x2048") changed 258 ... ps Some(3)
[d3d-draw] Indexed(6, 0, 0, 6, 0)  rt Some("r52 f28 512x512") changed 0
           srvs ["r40:f61/61 2048x2048x1 nz409", ...] blend true One/InvSrcAlpha ... ps Some(9)
```

The glyphs reach the cache: format 61 (R8) holds 409 non-zero bytes after
the copy draws. But every draw with the text shader (the pixel shader with
nine inputs) changes **zero** pixels. That could mean the shader writes
transparent black, or that no pixel is shaded at all. A second trace counted
per draw the triangles, the fragments and the first vertex's clip-space
position:

```
DebugStats { primitives: 12, fragments: 0, ...
  first_position: [[0.035, -0.051, -10.5, -21.0],
                   [0.066, -0.051, -14.5, -29.0],
                   [0.035, -0.090, -15.5, -31.0]] }
```

No fragments, because **w is negative**: the glyph is behind the camera, and
clipping throws every triangle away. An orthographic projection gives w = 1.
And w changes from vertex to vertex: -21, -29, -31.

## Reading the shader by hand

The third trace logged every texel the vertex shader loaded. That is enough to
run `ps_text_run` (ANGLE's HLSL, 538 lines) on paper:

| load | what WebRender keeps there | value |
|---|---|---|
| `sPrimitiveHeadersI` (0,0) | z, GPU-cache address, transform id, task | 8, 183, **2**, 0 |
| `sTransformPalette` 16..23 | transform 2 and its inverse | identity, identity |
| `sRenderTasks` (0,0), (1,0) | target rect, device pixel scale | (0, 0, 512, 512), 1.0 |
| `sGpuCache` 184, 543, 544 | glyph offset, UV rect, glyph origin and scale | (8, 21.5), (0, 0, 8, 10), (1, -10, 1) |

With identity transforms the glyph's corner lands at (9, 12) in a 512 × 512
target, with z = 8 and w = 1. The last line of the shader is
`gl_Position = mul(transpose(_uuTransform), p)`, where `uTransform` is
WebRender's orthographic projection. Done right, that gives x = 9 · 2/512 − 1.
What OTW computed is x = 0.035 = 9 · 2/512, with no −1, and w = −(9 + 12) = −21.
The translation column of the projection had ended up in the w row. The
matrix had been read **transposed**.

```mermaid
flowchart LR
  P["p = (9, 12, 8, 1)"] --> M{"uTransform<br/>(column-major in c0..c3)"}
  M -- "read by columns (right)" --> R["x = 9·2/512 − 1<br/>w = 1<br/>glyph drawn"]
  M -- "read by rows (OTW)" --> W["x = 9·2/512<br/>w = −(9 + 12) = −21<br/>clipped: behind the camera"]
```

## The pragma

The brush shaders, which draw correctly, end with the same `mul(transpose(...))`.
So the difference had to be in the declaration of `_uuTransform`. Above the
uniform in the text shader there is this:

```hlsl
#pragma pack_matrix(row_major)
struct rm__sRectWithEndpoint_0 { float2 _up0; float2 _up1; };
#pragma pack_matrix(column_major)
struct std__sRectWithEndpoint_0 { float2 _up0; float2 _up1; };
...
#pragma pack_matrix(column_major)
...
uniform float4x4 _uuTransform : register(c0);
```

ANGLE writes row-major and column-major copies of every struct a shader uses
(for uniform blocks with either layout). It switches the packing on before
each row-major copy and back off after it. The brush shaders have no structs,
so they have no pragmas. The text shader has two structs, so it has twelve
pragmas.

When OTW's compiler was written for ANGLE (#64), `#pragma pack_matrix(row_major)`
was handled as a whole-file switch: if the line appeared anywhere, every
matrix with no `row_major`/`column_major` keyword was packed by rows. In HLSL
the pragma is positional. It applies to the declarations after it, up to the
next pragma. In this file the last pragma before `uTransform` says
`column_major`, so ANGLE uploads the matrix by columns, and OTW read it by
rows.

## The fix

The compiler now collects each `#pragma pack_matrix` line with its value, and
the parser gives every type written without a packing keyword the value of the
last pragma above it. A keyword on the declaration still wins. The
`pack_matrix_holds_until_the_next_pragma` unit test compiles three small
pixel shaders and multiplies a vector by a uniform matrix whose registers hold
0..15:

- ANGLE's layout: `row_major` on, a struct, `column_major`, a struct, then the
  matrix. The matrix must be read by columns.
- The opposite order: the matrix must be read by rows.
- `#pragma pack_matrix(row_major)` followed by a `column_major float4x4`: the
  keyword wins.

With the fix, the same headless capture shows the tab title
"webgl: frame 18 centre 0,255,255" and `file:///C:/page.html` in the address
bar. In the capture before the fix both places are empty.

## The same pragma, ten seconds a draw

On the VM, Firefox with its GPU process had a second problem (#233). The
browser killed its first two GPU processes with "Killing GPU process due to
IPC reply timeout", and only the third one stayed. The browser gives the GPU
process 10 s to answer a synchronous IPC message.
`OTW_TRACE_LONG_WAITS=500` showed what took the time:

```
[d3d] process 0x1088: a draw took 10675 ms, into Some((2048, 2048)), viewport [0, 0, 2048, 2048], scissor None
[lock] ... waited 10.1 s for the process lock, held since ... D3D_Context_DrawIndexedInstanced
```

A single `DrawIndexedInstanced` took ten seconds. Every OTW system call
holds the process's lock, so for those ten seconds every other thread of the
GPU process was stuck behind the draw, the thread that should answer the
browser among them.

OTW now runs draws and dispatches without the lock, the way it already ran
OpenGL frames (#161). The draw takes the device's resources out of the
process's state and puts them back when it is done. Meanwhile, the other
threads' Direct3D method calls wait for the resources, and everything else
goes on. That fixed the lock, but the GPU process was still killed. The
draw itself was the problem: a headless capture shows which one it was.

```
[d3d-draw] Indexed(6, 0, 0, 1, 0) rt "r37 f87 2048x2048" changed 1048576 ms 9570 ... ps Some(13)
```

That is one instance of one quad, shading the whole 2048 × 2048 target. Its
vertex shader is WebRender's brush shader, and that shader has **sixty**
`#pragma pack_matrix` lines. It read `uTransform` transposed, just like the
text shader did. A small brush quad landed with a w near zero instead of 1,
and after the divide by w it covered the whole target. With the pragma fix,
the slowest draw in the same capture takes 919 ms instead of 9570 ms. On the
VM, there are no more 10-second draws, the slowest is 1.3 s, and only the
first GPU process is killed now, not the first two.

```mermaid
sequenceDiagram
  participant B as Browser (main thread)
  participant IO as GPU process IO thread
  participant M as GPU process main thread
  participant R as GPU process render thread
  R->>R: DrawIndexedInstanced: one quad over 2048×2048 (10.7 s)
  B->>IO: synchronous message (10 s to answer)
  IO->>M: post the message
  Note over M: before: waits 10.1 s for the process lock held by the draw
  B--xB: no reply after 10 s: "Killing GPU process due to IPC reply timeout"
```

The kill that is left has a different cause (#255). When the browser ends that GPU
process, OTW now logs what each of its threads is waiting for. The GPU
process's main thread is idle, waiting for messages, and has waited 5.2 s.
So the browser's request reached the IO thread, but the main thread never
ran the task that should answer it. That looks like a lost wake-up between
the IO thread and the main thread's message wait, and it has its own issue, #255.

## What it teaches

- **Count fragments before you blame the pixel shader.** "Changed 0 pixels"
  sounds like a sampling or blending bug. One more counter showed that no
  pixel was ever shaded. The bug was in the vertex stage, before the
  rasterizer.
- **A negative w is a signature.** When a 2D renderer's w is not 1, look at
  how the projection matrix is laid out before you look at the maths that
  produces it. In this case w was exactly −(x + y): the translation, read as a
  row.
- **Logging the inputs is enough to run a 500-line shader by hand.** The
  texel loads of one vertex, with WebRender's data layout next to them,
  turned "the text is missing" into one wrong number in one line.
- **Preprocessor state is positional.** A compiler that checks whether a
  pragma appears anywhere in the file will pass every test with one pragma
  in it. ANGLE writes twelve.
