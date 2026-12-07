---
title: "GLSL on a Direct3D shader interpreter: OpenGL 2.1 and 3.3 core without a second shader engine"
date: 2026-12-07
issue: [65]
tags: [graphics, opengl, d3d11, testing]
description: "OTW's software OpenGL stopped at 1.1. Shaders, buffers, vertex arrays and framebuffer objects came from translating GLSL straight into the instruction form the Direct3D 11 DXBC interpreter already runs, and from keeping track of which way up every picture is stored."
---

OTW draws OpenGL on the CPU. Until now its `opengl32.dll` stopped at
OpenGL 1.1, the version Windows itself exports: immediate mode, vertex
arrays, display lists, fixed-function lighting and texturing. Anything that
called `glCreateShader` got a null pointer back from `wglGetProcAddress` and
had to take its fallback path, if it had one.

Issue #65 asked for the rest: GLSL shaders and programs, vertex buffers,
vertex array objects, framebuffer objects, `wglCreateContextAttribsARB` for
3.x core-profile contexts, mipmaps, and the GL 1.x calls that were still
silent no-ops (`glPolygonOffset`, wide lines, `glCopyTexImage2D`,
`glDrawPixels`, `glBitmap`, `wglUseFontBitmaps`). This post is about the
part that decided the design: where shaders run. It also covers the second
trap, which is which way up every picture is stored.

## Where shaders run: one interpreter for both APIs

OTW already had a shader engine. Its Direct3D 11 device runs DXBC, the
bytecode `fxc` and `D3DCompile` produce. The engine is an interpreter in
`win32::d3d11::dxbc`. It decodes the bytecode into a `Program`, a flat list
of `Instruction`s whose `Operand`s name register files: temporaries `r#`,
inputs `v#`, outputs `o#`, constant buffers `cb#[]`, textures `t#` and
samplers `s#`. Then it executes that list for each vertex or pixel through a
`Bindings` trait, which supplies constants and texture samples.

A second interpreter for GLSL would have meant a second set of maths
built-ins, a second set of flow-control rules, and a second place for every
sampling bug. The GLSL front end compiles straight to the decoded `Program`
instead. There is no text step and no bytecode encoder, and the same
`execute` runs both APIs' shaders:

```mermaid
flowchart LR
    subgraph D3D11["Direct3D 11"]
        B["DXBC bytes<br/>(fxc / D3DCompile)"] --> DEC["decode"]
    end
    subgraph GL["OpenGL 2.1 / 3.3"]
        S["GLSL source<br/>glShaderSource"] --> PP["preprocess<br/>#version #define #if"]
        PP --> PARSE["parse<br/>AST"]
        PARSE --> CG["codegen<br/>(at glLinkProgram)"]
    end
    DEC --> P["dxbc::Program<br/>Instruction / Operand"]
    CG --> P
    P --> LINK["link labels<br/>Shader::assemble"]
    LINK --> EX["execute(shader, invocation, bindings)"]
    EX --> R["raster::triangle / line / point"]
```

The mapping is mostly mechanical once a few decisions are fixed:

| GLSL | DXBC operand |
|---|---|
| a local or temporary | `r#` (TEMP); an indexed temporary array becomes a chain of `ieq` + `if` per element, because OTW indexes TEMP only by constants |
| `attribute` / `in` (vertex) | `v#`, its location chosen at link time (`layout(location)`, `glBindAttribLocation`, else the lowest free) |
| `varying` / `out` → `in` | `o#` of the vertex stage matched by name to `v#` of the fragment stage; `o0` is always `gl_Position` |
| `gl_FragColor`, `out vec4 o` | `o#` (one per draw buffer); `gl_FragColor` broadcasts |
| `gl_FragDepth` | `oDepth` |
| `uniform` | `cb0[n]`, **one layout shared by both stages**, built when the program links |
| `uniform Block { ... }` | std140 byte offsets mapped onto `cb0` registers when the draw starts |
| `sampler2D` | a `t#`/`s#` pair; `glUniform1i` picks the texture unit behind it |
| a user function | a `label`, reached by `call`, with registers allocated statically (no recursion in GLSL), one copy per set of sampler arguments |
| `discard` | `discard` (its non-zero form, on a constant true) |

One layout for both stages is what makes `glUniform*` simple. A uniform
location in OTW is just "registers from `n`, of this type" in one constant
array that the program owns. Setting it writes those registers, and both
shaders read the same array at the next draw. That covers samplers too:
they are locations whose value is a texture unit, not registers.

Compatibility built-ins such as `gl_ModelViewProjectionMatrix`,
`gl_LightSource[i]`, `gl_FrontMaterial` and `gl_TextureMatrix` are uniforms
with reserved names. The draw fills them from the fixed-function state that
`glLoadMatrix`, `glLightfv` and `glMaterialfv` already kept, so `ftransform()`
and `gl_MultiTexCoord0` work in a 2.1 context with no extra plumbing.

A program can have only one of the two stages. With no vertex shader, the
fixed-function transform and lighting feed the fragment shader's
`gl_Color` and `gl_TexCoord`. With no fragment shader, the vertex shader's
outputs feed fixed-function texturing.

The unit tests run shaders through the same `execute` with a fake
`Bindings` and compare the outputs with Rust's own maths. They cover
builtins such as `pow`, `atan(y, x)`, `inverse(mat3)`, `refract` and `mod`
against `f32`, loops with `continue`, `inout` parameters, dynamic indexing,
projective, LOD and shadow texture lookups, std140 offsets, and compile
errors that carry the line number of the source.

## Which way up: four storage orders and a framebuffer object

The second trap is not about shaders. OTW's OpenGL context keeps its colour
buffer **top row first**, because that is what GDI and the window surface
want, and `glReadPixels` turns it over when a program reads it. OpenGL
textures are stored the way OpenGL defines them, **bottom row first**:
`glTexImage2D`'s first row is `t = 0`.

A framebuffer object makes the two meet. When a program attaches a texture
and draws, the drawing has to land in the texture so that a later
`texture(tex, uv)` with `uv.y = 0` reads what was drawn at the bottom. The
context's rasterizer draws only into its own colour and depth arrays,
which are top row first. So binding a framebuffer object *swaps the
context's buffers out*, and unbinding writes them back with the rows
reversed:

```mermaid
stateDiagram-v2
    [*] --> Window
    Window --> FBO: glBindFramebuffer(fb)\nwindow buffers set aside\ncolour = flip(texture.level), depth = flip(depth texture) or renderbuffer
    FBO --> FBO: draws, clears\n(into the context's arrays, top row first)
    FBO --> Window: glBindFramebuffer(0)\ntexture.level = flip(colour)\nwindow buffers restored
    FBO --> FBO2: glBindFramebuffer(fb2)\nfb written back, fb2 loaded
    FBO2 --> Window: glBindFramebuffer(0)
    Window --> Window: SwapBuffers shows the window buffers\n(the set-aside ones while an FBO is bound)
```

Three details followed from this:

- **Resizing waits.** The window's size is checked on every `glClear` and
  `glViewport`, so the window's framebuffer follows the window. While an
  object is bound, the context's size is the attachment's (64×64 in the test
  program), and a resize would throw that drawing away. `resize` does
  nothing while a draw framebuffer is bound.
- **SwapBuffers looks at the set-aside buffer.** A program may present while
  its framebuffer object is still bound. The window gets the window's
  picture, not the render target.
- **Attaching while bound reloads.** `glFramebufferTexture2D` on the bound
  framebuffer writes back what was drawn so far and loads the new
  attachment. `glRenderbufferStorage` does the same for every framebuffer
  that uses that renderbuffer.

Renderbuffers keep the context's top-row-first order, since only the
context and `glBlitFramebuffer` ever read them. Depth textures are flipped
like colour and also get grey texels, so that both shadow samplers and plain
`texture2D` reads see something sensible.

## How it was checked

Two new test programs come from `scripts/guests`, each built for 32 and
64 bits with clang and lld-link and no Windows SDK. Like `GLTRI.EXE` before
them, they check their own frame with `glReadPixels` and exit with the
number of failed checks:

- **GLSL2.EXE / GLSL232.EXE**: a default context (now reporting
  `2.1.0`, GLSL `1.20`) and four programs. A vertex buffer of positions and
  colours goes through generic attributes, tinted by a `vec4` uniform. A 2×2
  texture is sampled through `gl_MultiTexCoord0`, `gl_TexCoord[0]` and
  `ftransform()`. A function and a `for` loop are used with `discard`. A
  quad is shrunk by a `mat4` uniform. After `glUseProgram(0)` the fixed
  function draws again. The program also checks that a shader with an
  undefined name fails to compile and comes with a log.
- **GL33.EXE / GL3332.EXE**: the Windows way to get a core context.
  The program makes a legacy context, gets
  `wglCreateContextAttribsARB` from it, asks for 3.3 core
  (`WGL_CONTEXT_PROFILE_MASK_ARB = 1`), switches to the new context and
  deletes the old one. With `#version 330 core` shaders, vertex array
  objects and an element buffer, it renders into a framebuffer object (a
  64×64 texture plus a depth renderbuffer). Back on the window it samples
  that texture, then draws one `glDrawArraysInstanced` that `gl_InstanceID`
  spreads into two squares.

`tests/opengl_vm.rs` runs all six headless and looks for each program's
colours in the window surface. All of them exit with 0.

The same programs were also run on OTW's own bare-metal kernel in a QEMU
test VM, started from the Run box. The serial log shows `GLSL2.EXE exited
with 0`, `GLSL232.EXE exited with 0`, `GL33.EXE exited with 0` and
`GL3332.EXE exited with 0`. In the screenshots, GLSL2's window has an orange
buffer quad bottom left, the red/green/blue/white texture bottom right,
magenta over red with the left half discarded top left, and the shrunk blue
square top right. GL33's window shows the framebuffer object's texture
(red half, green half) on the left and the two instanced blue squares
below.

The one regression the version bump caused was in OTW's own test program.
`GLTRI.EXE` checked `version[0] != '1'` to make sure it had a context at
all. A real driver also reports the newest compatibility version from
`wglCreateContext`, so the check now accepts any version.

## What it teaches

- **Translate to the IR you already execute, not to text.** The GLSL front
  end shares no source text with HLSL. It produces the same decoded
  instructions, so every fix to sampling or flow control in the Direct3D
  path also fixes OpenGL.
- **Write down the storage order of every buffer.** Window surface, context
  framebuffer, texture, renderbuffer: two of the four are flipped relative to
  the others. A framebuffer object is exactly where they meet, so the flips
  sit in one place: `bind_draw_framebuffer`, `store_framebuffer` and
  `load_framebuffer`.

What is still missing is filed as follow-up issues: fog, texgen, the
stencil and accumulation buffers (#154), fixed-function multitexturing beyond
unit 0, multiple render targets past attachment 0, cube-map, 3D and array
textures, float formats, and choosing a mip level by screen-space
derivatives (#155).
