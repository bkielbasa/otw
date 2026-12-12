---
title: "Four assumptions of an x86 host: building Unicorn with MSVC for Windows on ARM64"
date: 2026-12-12
issue: [297]
tags: [unicorn, qemu, arm64, emulation, seh, debugging, testing]
description: "Unicorn's MSVC build had only ever met x86 hosts. On a Windows ARM64 CI runner it ran an x64 assembler, registered x64 machine code as an exception handler, marked TCG ops present that the ARM64 backend never defined, and cut every helper address to 32 bits because unsigned long is 32 bits on Windows."
---

OTW's development runner (the `otw-vm` crate) emulates Windows programs
with Unicorn, a library built from QEMU's translator (TCG). OTW's CI runs
the test suite on six hosts. Five of them built Unicorn. The sixth, a
GitHub `windows-11-arm` runner, stopped in Unicorn's CMake build:

```
ml ... qemu/util/setjmp-wrapper-win32.asm
CreateProcess failed: The system cannot find the file specified
```

`ml` is the 32-bit x86 Microsoft assembler. It does not exist in an ARM64
MSVC toolchain, and Unicorn had no reason to look for anything else:
upstream Unicorn has never supported MSVC on an ARM64 host. Its MSVC
branch in `CMakeLists.txt` passes `-D__x86_64__` (or `-D__i386__`, chosen
by pointer size), puts `qemu/tcg/i386` on the include path, and adds an x64
MASM file. Getting past that line turned up four layers of the same
assumption, each hidden by the one before it.

```mermaid
flowchart TD
    A["CMake: MSVC means x86<br/>(ml, -D__x86_64__, tcg/i386)"] -->|"host from the compiler,<br/>aarch64 backend, armasm64 setjmp"| B
    B["Link: otw_setjmp_arm64 unresolved<br/>(the bundle takes TARGET_OBJECTS only)"] -->|"list ready-made objects<br/>in the bundle"| C
    C["Every Unicorn test: 0xC0000005<br/>in process_op_defs"] -->|"MSVC op table hack<br/>only for the x86 backend"| D
    D["0xC0000005 at pc=0x53a189b0<br/>(generated code called nowhere)"] -->|"0xffffUL becomes 0xffffULL"| E
    E["Windows ARM64: 3333 lib tests pass<br/>(2 failures are other issues)"]
```

## Choosing the host, and a longjmp that does not unwind

The first fix is the obvious one. The MSVC branch now takes the host
architecture from the compiler. `CMAKE_C_COMPILER_ARCHITECTURE_ID` is
`ARM64` for an ARM64 `cl.exe`. Only if that is empty does it fall back to
`CMAKE_SYSTEM_PROCESSOR`, because an x64 CMake running under emulation
reports `AMD64` there. For an ARM64 host the build defines `__aarch64__`,
uses `qemu/tcg/aarch64`, and sets `HOST_AARCH64` instead of `HOST_I386` in
the hand-written `msvc/config-host.h`.

The MASM file was there for a reason. QEMU leaves translated code with
`siglongjmp`: a helper that generated code called (a TLB miss that faults,
an exception, a stop request) calls `cpu_loop_exit`, which jumps back to the
`sigsetjmp` in `cpu_exec`. MSVC's `longjmp` is not a plain register restore.
It unwinds the stack with `RtlUnwindEx`, frame by frame, so that SEH
handlers and C++ destructors run. Frames of generated code have no unwind
data, so that unwind fails. On x64 the CRT skips the unwind when the
`jmp_buf`'s `Frame` field is zero. The MASM wrapper calls `_setjmp` with a
zero second argument, so the field stays zero. On ARM64 there is no such
variant. QEMU's own Windows ARM64 port links mingw's `__mingw_setjmp`
instead.

MSVC has no inline assembly for ARM64, so the replacement is an armasm64
file. It has two leaf functions that save and restore only what the ARM64
calling convention says a call preserves:

| offset | contents |
|---|---|
| 0–95 | x19–x28, x29 (frame pointer), x30 (link register) |
| 96 | sp |
| 104 | FPCR |
| 112–175 | d8–d15 |

The CRT's ARM64 `jmp_buf` is 24 × 8 bytes. `oslib-win32.c` holds a
compile-time check that 176 bytes fit. `os-win32.h` maps `setjmp`,
`longjmp`, and with them `sigsetjmp`/`siglongjmp`, to the pair.

CMake can assemble armasm64 sources itself (`ASM_MARMASM`), but it would
pass the directory's C options to the assembler: `-Dinline=__inline`,
`/I...`. armasm64 accepts none of them. So a custom command runs the
`armasm64.exe` that sits next to `cl.exe`.

## Layer two: an object the bundle never saw

With that, every C file compiled. Linking the Rust tests then failed:

```
libunicorn_engine_sys.rlib(cpu-exec.c.obj) : error LNK2001: unresolved external symbol otw_setjmp_arm64
```

`dumpbin /symbols` on the new object showed both functions, external, in
`.text`. They were not in `unicorn.lib`. Unicorn makes that library in
`cmake/bundle_static.cmake` from `$<TARGET_OBJECTS:...>` of every
per-architecture library. That generator expression lists only the objects
a target compiles. An object the target takes ready-made
(`EXTERNAL_OBJECT`) is left out. Upstream's x64 MASM file is compiled by
CMake as an `ASM_MASM` source, so it counts. Ours is a custom command's
output, so it did not. The bundle now also takes the objects listed in a
global property, and the ARM64 setjmp object adds itself there.

## Layer three: ops that are present because MSVC cannot say otherwise

Now the binaries linked, and every one that touched Unicorn died at once
with `STATUS_ACCESS_VIOLATION`. 3333 unit tests reported nothing. The
runner has the Windows debuggers, so a temporary CI step built a
40-line C program against the CMake-built `unicorn.lib` (open an ARM64
engine, map a page, run 1000 `add x0, x0, #1`, load from an unmapped
address, then do the same with x86-64) and ran it under `cdb` with a
script: log each first-chance access violation and pass it on
(`sxe -c "...; gn" av`), and on the second-chance one print the registers
and the stack.

```
smoke!process_op_defs+0x160:
00007ff7`718d9bf0 f9400108 ldr x8,[x8]          x8=0000000000000008
smoke!tcg_context_init_aarch64
smoke!tcg_exec_init_aarch64
smoke!uc_init_engine
```

A load from address 8 is `tdefs->args_ct_str[i]` with `tdefs == NULL`.
`process_op_defs` asks the backend for the register constraints of every
TCG op that is not marked `TCG_OPF_NOT_PRESENT`, and the aarch64 backend
had none for one of them. The present flags come from `tcg-opc.h`:

```c
#ifndef _MSC_VER
#define IMPL(X) (__builtin_constant_p(X) && (X) <= 0 ? TCG_OPF_NOT_PRESENT : 0)
#else
#define IMPL(X) ((X) <= 0 ? TCG_OPF_NOT_PRESENT : 0)
#endif
...
#ifdef _MSC_VER
DEF(ctpop_i32, 1, 1, 0, 0)
#else
DEF(ctpop_i32, 1, 1, 0, IMPL(TCG_TARGET_HAS_ctpop_i32))
#endif
```

On the i386 backend, `TCG_TARGET_HAS_ctpop_i32` is `have_popcnt`, a
variable set from CPUID at run time. GCC's `__builtin_constant_p` makes
such an op "present" in the static table. MSVC cannot use a variable in a
static initializer, so Unicorn wrote these five ops (`andc`, `ctpop` for
both sizes, and the variable vector shifts) as always present. That holds
on x86, where the backend handles them all. On aarch64,
`TCG_TARGET_HAS_ctpop_i32` is the constant 0: the backend has no `ctpop`.
The hack now applies only when MSVC builds for an x86 host. Every other
host gets the same table as GCC.

This first `cdb` log also showed something that went right. There was a
first-chance access violation in `tcg_out32`, under
`tcg_target_qemu_prologue`, and execution carried on. Unicorn on Windows
reserves its 1 GiB code buffer without committing it. A vectored exception
handler commits 4 MiB whenever the translator writes to a page that is not
committed yet. The handler needs the engine, so Unicorn writes a small
trampoline (machine code) that loads the engine pointer and calls the real
handler, and registers that as the handler. The trampoline was x64 bytes.
On ARM64 it is now four instructions:

```
ldr x1, #16     ; the engine (second argument; x0 already holds the exception pointers)
ldr x16, #24    ; the handler
br  x16         ; a tail call: the handler returns to the dispatcher
nop
.quad engine
.quad handler
```

## Layer four: `unsigned long` has 32 bits

The next run got through initialization, mapped and wrote memory, and
died on the first `uc_emu_start`:

```
pc=0000000053a189b0   lr=0000017eac00056c   (lr: inside the code buffer)
```

The link register pointed into generated code, so generated code had
called `0x53a189b0`, where nothing is mapped. The executable was loaded at
`0x7ff6'53a10000`. The helper it meant to call was at
`0x7ff6'53a189b0`, and `0x53a189b0` is that address's low 32 bits.

```mermaid
sequenceDiagram
    participant TB as Generated code
    participant H as Helper at 0x7ff6'53a189b0
    Note over TB: tcg_out_movi(x30, 0x7ff6'53a189b0)<br/>t1 = t0 AND NOT(0xffffUL shifted left 16)
    Note over TB: the shifted mask is 0xffff0000 (32 bits)<br/>NOT gives 0x0000ffff, zero-extended<br/>the upper half of t1 is gone
    TB->>TB: movz x30, #0x89b0<br/>movk x30, #0x53a1, lsl 16
    TB-xH: blr x30 goes to 0x53a189b0
    Note over TB: access violation, second chance
```

`tcg_out_movi` loads a 64-bit constant with as few instructions as
possible. It removes the 16-bit chunks it has already placed and checks
whether anything is left:

```c
t1 = t0 & ~(0xffffUL << s0);
t2 = t1 & ~(0xffffUL << s1);
if (t2 == 0) { /* MOVZ + MOVK are enough */ }
```

On Linux and macOS `unsigned long` is 64 bits. On Windows (LLP64) it is
32. `0xffffUL << 16` is `0xffff0000`. Complemented, that is `0x0000ffff`,
and zero-extended to 64 bits it is a mask that clears the whole upper
half of `t0`. Every host pointer then looked like it fit in two
instructions, and the upper 32 bits were never loaded. The fix is `0xffffULL`.

After that the smoke program printed `x0 = 1000`, `Invalid memory read
(UC_ERR_READ_UNMAPPED)` for the unmapped load, and ran the adds again.
That third step showed the armasm64 `longjmp` had brought `cpu_exec` back
intact. On the runner, OTW's lib tests then reported 3333 passed and 2
failed. The two failures are unrelated issues that also fail on Windows
x86-64 (#397, #398). Every integration-test binary passed, including
`arm64_guests`.

## What it teaches

- **A port can be held back by one layer at a time.** Each failure here
  hid the next: no assembler, then no symbol, then no constraints, then
  no upper half. Running the library's own build with `ninja -k 0` in CI
  showed every compile error in one run instead of the first. A
  standalone C smoke program under `cdb` turned "every test crashed" into
  a function name and a register dump.
- **"MSVC" and "x86" were one condition in this code base.** Unicorn's
  MSVC workarounds were written for the only MSVC host it had seen. They
  are correct on x86 and wrong elsewhere: an x64 closure, ops forced
  present, `__cpuidex`. Each now depends on the host, not the compiler.
- **`long` is not pointer-sized on Windows.** Code from LP64 systems
  carries `UL` constants that quietly become 32-bit masks on LLP64. Only
  values above 4 GiB show it, and on Windows on ARM those are every image
  and every heap pointer.
- **A CRT's `longjmp` may be an unwinder.** A JIT that leaves its own
  frames with `longjmp` needs one that only restores registers, or unwind
  data for its code.

The ARM64 trampoline is also built on every host (`otw_arm64_seh_closure`
in `uc.c`). A unit test runs those 32 bytes as ARM64 guest code under
Unicorn. It checks that x0 is kept, x1 holds the engine, the PC reaches
the handler, and the link register is unchanged.
