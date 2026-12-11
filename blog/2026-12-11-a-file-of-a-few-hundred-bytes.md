---
title: "A file of a few hundred bytes that asks for gigabytes: image headers, deflate bombs and a tile of no width"
date: 2026-12-11
issue: [350, 351, 352]
tags: [memory, kernel, graphics, gdi, d3d11, opengl, testing]
description: "An audit of every place OTW made a block whose size came from a program or a file found image headers, TIFF tiles, deflate streams, compound files, shader declarations and texture descriptions that could each ask for gigabytes from a few hundred bytes. On a bare-metal kernel with no swap and panic=abort, one of them stopped the OS. Each is now checked against what the input can hold before anything is made."
---

OTW is an operating system that runs Windows programs on its own kernel.
That kernel is `no_std`, has no swap, and is built with `panic=abort`. If
the allocator cannot give a block, the whole machine stops. Issue #348
changed the main kernel paths so a block a program asks for can fail
without stopping the OS. That work left a list of places where a *file*
or a *description* decides how much is made. The list became #350 (GDI,
USER, common controls, DirectWrite, console), #351 (Direct3D 11 and
OpenGL) and #352 (GDI+ and the file formats under it).

Almost every site on that list fails in the same way. A header field says
how much there is, and the code believes it before it looks at how many
bytes are actually there.

## The shape of the bug

```mermaid
sequenceDiagram
    participant P as Program
    participant G as GDI+ (OTW)
    participant K as Kernel heap
    P->>G: GdipCreateBitmapFromStream(272-byte TIFF)
    G->>G: read IFD: width 8192, height 8192,<br/>8 samples of 16 bits
    G->>K: vec![0; 8192*8192*16] (1 GiB)
    K--xG: no block
    Note over K: panic=abort: the whole OS stops
```

The file is 272 bytes long. Its tags describe 1 GiB of samples. Windows
answers with `OutOfMemory` or `InvalidParameter`. OTW used to reach the
allocator first.

## What the audit found

The pattern shows up in many forms. Each row below has a unit test now.

| Where | The number | What it made |
| --- | --- | --- |
| TIFF tiles | TileWidth 0 | a **division by zero** (`width.div_ceil(0)`) |
| TIFF tiles | TileWidth 0xFFFFFFF0 | a tile row of gigabytes |
| TIFF / PNG / CAB deflate | a zlib stream of 8 KiB | 8 MiB and more, unpacked in full and then cut down |
| GIF | 32 frames of a 1024 x 1024 screen | one decoded 4 MiB bitmap per frame, all kept |
| Compound File (MSI) | a FAT sector count above the file's sectors | a FAT read for sectors that do not exist |
| NTFS | a compression unit of 2^31 clusters | a buffer of that many clusters |
| DXBC shader | `dcl_temps 0xFFFFFFFF` | four billion registers |
| D3D11 texture | 16384 x 16384 x 2048 slices | terabytes, made at once |
| OpenGL | `glCompressedTexImage3D` each side 8192 | 512 Gi texels to decode |
| HLSL / GLSL | `float a[65536][65536]` | the register count overflowing |
| Console | `SetConsoleScreenBufferSize(32766, 32766)` | 4 GiB of cells |
| `CreateAlphaTexture` | the program's bounds rectangle | a block of the bounds' size before writing |
| `ResizePalette` | 4 Gi entries | 16 GiB of palette |

The TIFF tile is the odd one out. It was never an allocation problem. The
TIFF spec says TileWidth must be a multiple of 16, but a file can still
store 0. `width.div_ceil(tw)` with `tw == 0` panics. On a desktop OS that
kills one process. On OTW it was the kernel, because the GDI+ decoder runs
inside it. The file was only ever validated by the code that used it.

## Deflate bombs

A deflate stream does not say how long it is unpacked. The old code
inflated everything and then trimmed the result to the size of the rows:

```mermaid
flowchart LR
    A["zlib strip<br/>8 KiB"] -->|inflate| B["8 MiB of output"]
    B -->|"truncate to want"| C["16 bytes used"]
    A2["zlib strip<br/>8 KiB"] -->|"inflate_at_most(want)"| C2["16 bytes,<br/>then stop"]
```

`archive::inflate::inflate_at_most(data, limit)` stops when it has
`limit` bytes. PNG passes `(stride + 1) * height`. A TIFF strip or tile
passes its own size. A CAB MSZIP block passes what the folder says is
left. The test is a real bomb: 8 MiB of one byte, deflated, inside a
4 x 4 TIFF. The page that comes out has 16 pixels, and inflate stops
once it has them.

## The rule each fix follows

Before making anything, compare the claimed size with something the
input cannot lie about:

- **The bytes that are there.** A BMP or ICO body must cover its pixels.
  A FAT32 file's cluster chain must cover its size. An EMF text record must
  hold `nChars` characters before they are collected.
- **The limits Windows advertises.** D3D11 has 4096 temps, 32 I/O
  registers, 32 KiB of group-shared memory and 1024 threads in a group,
  and a texture side of 16384. OpenGL has `GL_MAX_TEXTURE_SIZE` and 32
  levels. HLSL arrays hold at most 65536 elements (error X3059). Windows
  sizes are at most 32767. A palette has a WORD of entries.
- **A budget, when there is no other limit.** For example 64 Mi pixels for a
  surface (`gfx::SURFACE_LARGEST`), 16 Mi pixels for an image list, or
  512 MiB for a texture's levels. A request over budget gets the API's own
  out-of-memory answer: `E_OUTOFMEMORY`, `GL_OUT_OF_MEMORY`,
  `OutOfMemory`, or `NULL` with `ERROR_NOT_ENOUGH_MEMORY`.

Where the program owns the memory, nothing needs to be made at all.
`CreateAlphaTexture` now zeroes the program's buffer in place, then
writes only the rows that were rendered. `MapViewOfFile` of a pagefile
section zeroes the view in place. The section keeps only the bytes that
were written, not the size given to `CreateFileMapping`.

## What it teaches

Validating a format means checking more than its magic number. Every
length, count and dimension is a request that the reader has to
reconcile with the bytes it actually has. A kernel cannot leave that
check to the allocator, because "no" from the allocator is not an answer
it can recover from. On a desktop OS a malformed image costs one
process. In a kernel that hosts the decoders it costs the machine, so
the check moves to the point where the number is read.
