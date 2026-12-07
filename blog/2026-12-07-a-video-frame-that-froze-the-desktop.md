---
title: "A 1080p video froze the whole desktop: a 2.9-second draw under the process lock, and shaders without SSE"
date: 2026-12-07
issue: [161, 159, 164, 168]
tags: [opengl, graphics, locking, performance, profiling, kernel, msvcrt]
description: "VLC playing a 1080p MP4 froze OTW's whole bare-metal desktop. Each video frame was one OpenGL draw of 2 million pixels through a fragment-shader interpreter, 2.9 s long on a kernel built without SSE, and it ran with VLC's process lock held, which the compositor needs every step. The draw now runs without the lock, and a frame that is one textured rectangle is shaded in integers: 100 ms a frame."
---

On OTW's bare-metal kernel a user double-clicked a 1080p MP4 in Explorer.
VLC 3.0.24 opened, showed the first frame with `00:00:00.000` burnt in,
and then everything stopped: the mouse pointer froze, other windows no
longer repainted, VLC's title bar said *(Not responding)*, and VLC's
own privacy dialog ignored clicks. One program had stopped the whole OS.

## Reproducing it without the user's file

The test makes its own clip with ffmpeg, like the user's: H.264 High,
1920x1080, yuv420p, 30 frames a second, 4 Mbit/s, AAC stereo, 6 seconds of
`testsrc2`. It is generated when the test runs and never committed.

Two runs show the same thing. The headless runner (`otw-vm --run`, guest
code under Unicorn) and a QEMU VM on the build host running the bare-metal
kernel (8 CPUs, 1920x1080 screen), with the clip opened from Explorer as
the user did.

## Where a frame's time goes

OTW had no way to say where a GL program's time went, so the first change
was a trace: `OTW_TRACE_GL_FRAMES=1` times every GL call by kind and prints
a line at each `SwapBuffers`:

```
[gl frames] SwapBuffers 1: upload 217412 us, draw 2867336 us, clear 3348 us, swap 2229 us, other 63587 us; 0 us since the last
```

That line is from bare metal. Per frame, in microseconds:

| stage | headless | bare metal |
|---|---:|---:|
| upload (`glTexSubImage2D`, three planes) | 34,500 | 217,000 |
| draw (`glDrawElements`, one quad) | 1,000,000 | 2,880,000 |
| clear | 1,200 | 1,500 |
| swap (copy to the window) | 9,100 | 8,000 |
| a frame, all in | 1.05 s | 3.12 s |

The sampling profiler (`OTW_PROFILE=1`) agreed. On bare metal the kernel
spent 11.5% of all samples in `glDrawElements` and 1.0% in
`glTexSubImage2D`, while `libavcodec` got 0.0%: the decoder was not even
running. Decoding was not the problem. Drawing was.

VLC's video output is OpenGL: `glwin32`, a quad with the frame's Y, U and V
planes as three luminance textures, and a fragment shader that turns YUV
into RGB:

```glsl
vec4 color0 = texture2D(Texture0, TexCoord0);
vec4 color1 = texture2D(Texture1, TexCoord1);
vec4 color2 = texture2D(Texture2, TexCoord2);
vec4 result = (color0 * Coefficients[0]) + Coefficients[3];
result = (color1 * Coefficients[1]) + result;
result = (color2 * Coefficients[2]) + result;
result = _main_0_0(result);
gl_FragColor = result * FillColor;
```

OTW compiles GLSL to DXBC and runs it in its Direct3D 11 shader
interpreter, once per pixel. A 1080p frame has 2,073,600 pixels, and each
one costs three bilinear samples, about twenty interpreted instructions and
a function call (`_main_0_0`). That adds up to a second on the build host.
The bare-metal kernel is built for `x86_64-unknown-uefi`, a soft-float
target with no SSE, so every `f32` multiply there is a library call. That
is why it took 2.9 s.

## Why one slow program stopped everything

A slow video player should only be slow. But on OTW every Win32 call runs
under its process's big lock, and the draw ran inside the call. The
desktop compositor, every step, takes each program's lock with an urgent
hold. It does this to read the program's windows, to ask which pointer
shape it wants, and to hand it input. The profile's lock section showed
it:

```
[profile] lock of vlc.exe: ... waited 227 us on average
[profile] process locks: ... waited ... 2907071 us at most
[latency] desktop step gap ... max 2908706 us
```

A desktop step normally comes every 1 to 5 ms. Here the gap was 2.9 s,
the length of one draw. VLC's other threads queued on the same lock: the
decoder for every `malloc` (msvcrt goes through OTW), and the Qt interface
for its messages. VLC's audio clock ran on, every decoded frame was
already late, and the interface looked hung.

```mermaid
sequenceDiagram
    participant V as VLC vout thread
    participant L as vlc.exe lock
    participant D as desktop compositor
    participant Q as VLC Qt / decoder threads
    Note over V,Q: before
    V->>L: glDrawElements (takes the lock)
    activate L
    D->>L: urgent hold (pointer, windows, input)
    Q->>L: malloc, GetMessage...
    Note over V: shade 2,073,600 pixels: 2.9 s
    V->>L: return
    deactivate L
    L-->>D: granted after 2.9 s
    L-->>Q: granted after 2.9 s
    Note over V,Q: after
    V->>L: glDrawElements: take the draw out of the context
    V->>L: release
    par shading without the lock
        V->>V: shade the rectangle in integers (0.1 s)
    and
        D->>L: urgent hold, granted at once
        Q->>L: malloc, GetMessage, granted
    end
    V->>L: take it again, put the framebuffer back
```

## Fix 1: shade without the lock

The draw now runs in three parts. `begin_pass` runs under the lock: it
transforms the vertices, sets up the triangles, and takes the framebuffer
and the textures out of the context into a `Pass`. `Pass::run` shades,
touching nothing of the process. `finish` takes the lock again and puts the
framebuffer and the textures back. If the window was resized meanwhile, the
drawing is dropped, as a resize would drop it anyway.

`slow::rendering` gives the lock up around `run`, but only when the
process's state is not borrowed at that moment. The bare-metal runner
checks that through the lock. The hosted runner has never told its lock
how to check, so there "release for slow work" does nothing. Binding it
the same way was tried, and it made VLC's input thread wait for ever on
its decoder. That attempt was reverted and is tracked separately (#168).
So headless, VLC still holds its lock through each (now short) draw.

A unit test pins this down. It enters a call holding a process lock, draws
VLC's quad through `glDrawElements`, and asserts the lock was given up
during the shading. It runs with no VM and no VLC.

With only this change, bare metal still took 2.4 s a frame, but the
desktop step gap fell from 2.9 s to 25 ms at most. The mouse moved, and
the dialog's *Continue* button worked.

## Fix 2: a frame is one rectangle, and its shader is linear

The video still played at 0.4 frames a second. Two observations made it
fast.

First, the shader is affine in its texels. Every output channel is a
constant plus weights times texture components, and the coordinates it
samples at are affine in the interpolated inputs. A small symbolic
executor (`dxbc::affine`) runs the DXBC once with variables instead of
numbers. It follows `CALL`/`RET` into `_main_0_0`, and it gives up on
anything else: a texel times a texel, discard, relative addressing,
writing depth. Programs it accepts compile to a short list of
multiply-adds. That brought the build host's frame from 1.05 s to
324 ms.

Second, VLC draws a frame as two triangles that tile an upright rectangle
with no perspective. Nothing is tested and nothing blended, and back faces
are culled while the quad faces the viewer. `Pass::rect` checks exactly
that. Then every interpolated value is a plane `a + b·x + c·y` across the
rectangle. Each texture coordinate becomes a 32.32 fixed-point step per
pixel, and each bilinear sample is four texel reads with 8-bit weights. A
channel is `(C + Σ W·t + 2^19) >> 20`, all in integers. The hot loop has
no float operation left, which is what matters on a kernel without SSE.

| 1920x1080 frame, VLC's shader | build host (release) |
|---|---:|
| interpreted | 1,050 ms |
| affine, floats | 324 ms |
| integer rectangle | 79 ms |

Unit tests compare the integer path with the interpreter, within 2 levels a
channel. They cover VLC's NV12 frame, a rectangle whose edges fall between
pixels with nearest filtering, and back-face culling. Other tests check
that a blended, rotated or one-triangle draw still goes the old way.

The upload got a byte path as well. `GL_UNSIGNED_BYTE` luminance, RGB and
BGRA texels now go straight into ARGB, with no vector of floats per texel.
On bare metal that took the upload from 217 ms to 8 ms.

## Fix 3: stderr one byte a line (#159)

The profile had one more surprise. Before the first frame, VLC's lock was
held 2.7 s inside `msvcrt!fputc`, over 49,728 calls. msvcrt's stderr is
unbuffered, so VLC's (many) error messages came one `fputc` at a time.
With no console, the bare-metal kernel wrote each write to the serial log
as its own line:

```
c
h
a
i
n
```

Program stdout and stderr now collect whole lines (`platform::lines`)
before they go to the log. In the next run, 91,744 `fputc` calls held the
lock for 120 ms in all.

## After

Bare metal, the same clip, opened from Explorer:

| | before | after (median) |
|---|---:|---:|
| draw a frame | 2,880 ms | 96 ms |
| upload a frame | 217 ms | 8 ms |
| time between frames | 3.1 s | 154 ms |
| desktop step gap, max | 2,908 ms | 49 ms |
| wait for a process lock, max | 2,907 ms | 44 ms |

The pointer follows the mouse and Explorer repaints. VLC's privacy dialog
takes its click while the video plays, and VLC's close button closes it.
VLC shows about 6.5 frames a second of a 30-frame-a-second clip and drops
the rest itself.

Its way of dropping is visible. With `verbose=2` in `vlcrc`, the
bare-metal log says:

```
avcodec decoder warning: More than 11 late frames, dropping frame
main video output warning: picture is too late to be displayed (missing 1902 ms)
```

Once VLC is more than 11 frames behind, it throws away compressed frames
before decoding them. Its source comment calls this "break picture until a
new I". The test clip has one keyframe (x264's default interval of 250
frames is longer than the clip), so after the first few frames the picture
is grey with the moving parts smeared over it. That is VLC's design for a
machine that is too slow, not a fault in OTW. The next step is to make the
machine fast enough: shade the rectangle on several CPUs (#164).

## What it teaches

- A per-process lock is only as fine as the longest thing done under it.
  The compositor's urgent hold was correct. What was wrong was a two-second
  computation that had no reason to hold the lock.
- On a kernel built without SSE, float code is not "a bit slower". It is a
  call per operation. Hot paths there want integers.
- Measure by stage before optimising. The decoder looked like the obvious
  suspect for a 1080p H.264 stream, and it was at 0.0%.
