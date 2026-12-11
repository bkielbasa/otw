---
title: "Every float was a call: the soft-float kernel behind a GPU process killed for an IPC reply timeout"
date: 2026-12-11
issue: [289]
tags: [firefox, graphics, d3d11, kernel, performance, profiling, concurrency]
description: "Firefox still killed its GPU process now and then on a 4-CPU VM, because WebRender's frames took longer than the browser's 10 s deadline. The draws were three to ten times slower on bare metal than in the headless runner with the same four threads. Rust's x86_64-unknown-uefi target is soft-float, so every f32 operation of OTW's shader interpreter was a library call. The kernel now has its own target with SSE."
---

With its GPU process on, Firefox under OTW sometimes still killed that
process on a 4-CPU VM:

```
[GFX1-]: Killing GPU process due to IPC reply timeout
```

The earlier round (#255) had explained the mechanism. The browser sends some
messages to the GPU process synchronously and gives each one 10 s. In the
GPU process those messages are answered by the compositor thread, and the
compositor often waits, in a `SynchronousTask`, for WebRender's render
thread to finish what it is doing. OTW draws Direct3D 11 in software, so
the render thread's frames are slow. That round split the pixel stage across
the processors, and the kill went from "every run" to "2 runs in 6". The
question for this issue was where the rest of the time goes.

## The same draws, ten times faster without the kernel

OTW runs Windows programs in two ways. The headless runner (`otw-vm --run`)
runs on Linux or macOS and emulates the program's code. The kernel boots on
bare metal (or in QEMU with KVM) and runs program code natively. The Win32
code, including the Direct3D 11 device and its DXBC shader interpreter, is
the same Rust code in both.

So the first step was to run the same Firefox profile in both and compare
the draws that `OTW_TRACE_LONG_WAITS` reports. In the headless runner on
the Mac, limited to four threads with `OTW_DRAW_CPUS=4`, the slowest
512 × 512 WebRender tile draws took 30-90 ms. On the 4-CPU VM, with
the same Firefox, the same page and the same threshold, they took 300-460 ms.
A 1280 × 946 composite took 750 ms on average, and some 2048 × 2048 draws
took up to 1.7 s.

The Mac's cores are faster than the VM host's Zen 3 cores, but not by a
factor of five to ten. For draws of this size, the parallel bands took the
same number of threads in both. Running under KVM costs a few percent, not
an order of magnitude. Something in how the kernel was built made the same
Rust code much slower.

## Soft-float

The bare-metal kernel is built for Rust's `x86_64-unknown-uefi` target. Its
target specification says:

```
"features": "-mmx,-sse,+soft-float",
"rustc-abi": "softfloat",
```

UEFI firmware does not promise to save SIMD registers around its calls, so
Rust's UEFI target leaves SSE out. Every `f32` addition, multiplication,
comparison or conversion in the kernel is therefore compiled into a call to
compiler-builtins (`__addsf3`, `__mulsf3`, `__lesf2`, ...), and each call is
dozens of integer instructions. The DXBC interpreter does almost nothing
but `f32` arithmetic. So do the rasterizer's interpolation, the blending,
texture filtering, OpenGL and GDI's alpha. OTW's kernel had run all of its
graphics code on emulated floating point.

The ARM64 kernel never had this problem: `aarch64-unknown-uefi` has NEON
and hardware floating point.

Turning SSE on is not just a flag. On Rust 1.100, `-C target-feature=+sse`
on this target is rejected ("enabling the `sse` target feature on the
current target is unsupported"), and so is `#[target_feature(enable =
"sse2")]` on a single function. The precompiled `core` for the target is
also soft-float, and mixing the two ABIs would be unsound anyway.

What does work is a target of the kernel's own. `baremetal/x86_64-otw-uefi.json`
is Rust's UEFI specification with `"features": "-mmx,+sse,+sse2"` and
without the soft-float ABI. `core`, `alloc` and compiler-builtins are built
from source with `-Z build-std` (on the stable toolchain, as the image
script already did for toolchains without the UEFI target).

## What the kernel had to get right first

Using SSE in kernel code is safe only if program state and kernel state
never mix. OTW already had most of that:

- Every interrupt entry saves the vector registers (XSAVE or FXSAVE) before
  it calls Rust code and restores them before `iretq`.
- When a program thread stops for the kernel, its saved vector state is
  copied into the thread's registers, and `otw_enter_user` loads it back
  with `xrstor` before it returns to the program.
- The kernel's task switch, `otw_switch`, is declared `sysv64`. In that ABI
  no XMM register is callee-saved, so the compiler never keeps a vector
  value live across a switch.
- The application processors' start-up code already sets `CR4.OSFXSR` and
  `OSXMMEXCPT`.

Two things were missing. The first image with the new target faulted on
three CPUs within a second of boot:

```
OTW kernel: CPU 2 exception 13 (general protection), error 0x0, at 0xffff800140098439, address 0x0
OTW kernel: CPU 1 exception 13 (general protection), error 0x0, at 0xffff800140058953, address 0x0
OTW kernel: CPU 3 exception 13 (general protection), error 0x0, at 0xffff8001400210b3, address 0x0
```

A #GP with address 0 in fresh kernel tasks points to `movaps` on a stack
that is not 16-byte aligned. `init_task_stack` built a task's first frame
from eight slots under a 16-byte-aligned top. `otw_switch` pops six
registers, `ret` takes the seventh slot, and the entry's `call` then
pushes onto `top - 8`. As a result, the task's first function started at
an address that was a multiple of 16, not 8 past one as the ABI requires. Soft-float
code never noticed, because nothing in it needed aligned stack slots. The
frame now has nine slots.

```mermaid
flowchart LR
  subgraph before["8 slots: callee starts at top - 16 (aligned: wrong)"]
    b1["top - 64: r15 ... rbx (6)"] --> b2["top - 16: return to entry"] --> b3["call pushes at top - 16<br/>callee RSP = top - 16"]
  end
  subgraph after["9 slots: callee starts at top - 24 (8 past 16: right)"]
    a1["top - 72: r15 ... rbx (6)"] --> a2["top - 24: return to entry"] --> a3["top - 16: padding<br/>call pushes at top - 24"]
  end
```

The second gap was MXCSR. A program can unmask floating-point exceptions or
set flush-to-zero, and the FXSAVE in the interrupt entry keeps the program's
value in the register. The interrupt entry now loads the kernel's own
MXCSR (0x1F80, the reset value) after it saves the program's state. The
restore at the end puts the program's value back.

## On the VM

The same profile, page and VM (4 CPUs, 6 GB, KVM on a Ryzen 7 6800H),
draws over 300 ms as `OTW_TRACE_LONG_WAITS=300` logged them, in runs of 4
to 5 minutes:

| | soft-float kernel (2 runs) | kernel with SSE (5 runs) |
|---|---|---|
| 1280 × 946 composite | 654-748 ms average, up to 2042 ms | 357-410 ms average, up to 454 ms |
| 2048 × 2048 draws | 1305-1341 ms average, up to 1881 ms | 535-689 ms average, up to 808 ms |
| 512 × 512 tiles over 300 ms | 9 and 70 | none |
| GPU process killed | 1 of 2 runs (t = 111.8 s) | 0 of 5 runs |

In the soft-float run that lost its GPU process, the kill happened in the
middle of a sequence of frames that each took 4 to 5 s: a 1 s composite, two
2048 × 2048 draws of 0.6-1.9 s and four tiles of about 0.35 s. When the
process was ended, OTW logged what each thread was waiting for. The
compositor had been waiting 10 039 ms for its semaphore. The render thread was
not in the list at all, because it was not waiting: it was still drawing.

```mermaid
sequenceDiagram
  participant B as Browser main thread
  participant C as GPU: Compositor
  participant R as GPU: Renderer
  R->>R: frame n: 1 s composite + 2 × 2048² (0.6-1.9 s) + 4 tiles
  B->>C: sync message (10 s to answer)
  C->>R: SynchronousTask, waits on its semaphore
  R->>R: frame n + 1, still soft-float: 4-5 s more
  B--xB: 10 s: Killing GPU process due to IPC reply timeout
  Note over R: with SSE the same frame takes about 1.5 s
```

## A second, smaller cause: helpers that were busy elsewhere

While measuring, a second, smaller problem showed up. OTW's
`platform::parallel` keeps one set of helper threads for the whole
machine. Until now it ran one job at a time. A caller that found the
helpers busy with another thread's job ran all its parts alone, so one big
draw that arrived while the desktop copied a frame, or while WebGL cleared
its canvas, went on one processor for its whole length. On bare metal there
is one kernel, so every process shares those helpers. The soft-float run logged
it once:

```
[d3d] a pixel stage of 8 bands ran on its own thread alone (430 ms): the helpers had another job
```

Now several jobs can be posted at once. A helper takes parts of the oldest
job that still has parts nobody took, and moves on to the next job when
that one has none left. The caller always works on its own job as well.

## What is left

The SSE kernel removes the kill in these runs, but the frames are still slow.
Each 10-second profile while Firefox draws shows the machine about half
idle:

```
[profile] 39988 samples: idle 48.6%, programs 0.8%, kernel 50.6%
[profile] kernel: d3d11 pixels 38.6%, d3d11.dll!D3D_Context_DrawIndexedInstanced 5.0%, ...
```

The pixel stage keeps about 1.5 of the 4 CPUs busy on average. That is
#382. A 32-bit process's threads all run on a single kernel task on bare
metal, which gives 32-bit Firefox less margin than 64-bit Firefox. That is
#373. In the headless runner, 32-bit and 64-bit Firefox, with the GPU process
forced on, ran for 7 minutes each without a kill and without a draw over
200 ms.

## What it teaches

- **Compare the same code in two places before you profile one of them.**
  The headless runner and the kernel run the same Direct3D code. A factor of
  five to ten between them could not come from the interpreter. It had to
  come from how that code was compiled for each.
- **Read the target specification.** `-sse,+soft-float` is a single line of
  JSON, and it applied to the whole graphics stack of the x86_64 kernel.
- **Alignment bugs wait for the code that needs alignment.** The task stack
  had been misaligned by 8 bytes since the first kernel task. Integer code
  never noticed, and the first `movaps` faulted on it.

## Tests

None of these tests need a VM:

- `platform::kernel_target`: the target specification has `+sse,+sse2`
  and no soft-float ABI, and is otherwise the UEFI application it was. It gets the
  same RustCrypto cfgs as `x86_64-unknown-uefi`. The image script builds
  the kernel for it. The interrupt entry loads the kernel's MXCSR after
  FXSAVE and before it calls the handler. A fresh task's frame has nine
  slots, so its first function starts 8 past a multiple of 16.
- `platform::parallel::a_job_posted_while_the_helpers_are_on_another_still_gets_them`:
  a job posted from a second thread while a long job holds the helpers
  runs on more than one thread. The old code ran it alone.
