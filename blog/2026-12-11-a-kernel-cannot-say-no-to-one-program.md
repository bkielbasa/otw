---
title: "A kernel that cannot say no to one program: allocations sized by a program, and why a failed one stopped the whole OS"
date: 2026-12-11
issue: [348, 336]
tags: [kernel, memory, testing, gdi]
description: "When a block OTW made for a program could not be had, the bare-metal kernel stopped, and the headless runner never showed it. An audit found about ninety more such sizes. Ending only the program is not possible without unwinding, so the blocks are now made fallibly, tests run on a heap that refuses what bare metal would, and the blue screen names the call."
---

The [previous post](2026-12-11-room-for-colours-nobody-asked-for.md)
ended with Windows 95 Paint stopping the whole of OTW. Paint passed
`CreateDIBSection` a header with a `biClrUsed` it never set, OTW made
room for that many colours, 8 GiB, and the kernel's heap said no. That
one line is fixed. This post is about the kind of bug it was, and about
the three questions it left:

1. Where else does OTW size a block of its own from a number a program
   gives it?
2. Why did the tests not see it, and how can they?
3. When such a block cannot be had, why does the *whole OS* stop, and
   not just the program that asked?

## One subsystem, two heaps

OTW's Win32 subsystem is the same Rust code in two places. Under the
headless runner (`otw-vm --run`) it is a Linux process, and a `Vec` comes
from glibc's `malloc`. On bare metal it is part of the kernel, and a
`Vec` comes from the kernel's own heap, a first-fit allocator over the
RAM the firmware reported.

```mermaid
flowchart LR
    P[Program: CreateBitmap 65535 x 65535] --> S[OTW subsystem: vec of w*h pixels]
    S -->|headless runner| L[glibc malloc, mmap]
    L --> LO[Linux overcommit: 16 GiB promised, no page touched]
    LO --> OK[call returns, test passes]
    S -->|bare metal| K[kernel heap: real memory behind every byte]
    K --> NO[null]
    NO --> H[handle_alloc_error, panic]
    H --> B[blue screen: the whole OS stops]
```

Linux's default overcommit promises anonymous memory it does not yet
have, and `Vec::with_capacity` or `vec![0; n]` (which asks for zeroed
pages) touches none of it. So under the runner a 16 GiB request costs
nothing and the program goes on. On bare metal the same request is
refused at once.

## The audit

A script listed every `Vec::with_capacity`, `vec![x; n]`, `.resize(n)`
and `.reserve(n)` in the kernel and the subsystem whose size is not a
constant: 617 places. Four reviewers each traced one part back to the
API entry points (GDI and USER; OpenGL, Direct3D 11 and GDI+; the
kernel and the C runtimes; file formats and networking), looking for a
size that comes from a program: an argument, a field of a structure it
filled in, a header in a file it handed over. About ninety places can
be driven to gigabytes. Some examples:

| Call | Where the size comes from | Up to |
| --- | --- | --- |
| `memset`, `RtlZeroMemory`, `RtlFillMemory` | the length argument | 2^64 bytes |
| `calloc`, `HeapAlloc(HEAP_ZERO_MEMORY)` | the size, after the guest block was made | 4 GiB |
| `BCryptGenRandom`, `RtlGenRandom`, `CryptGenRandom` | the length | 4 GiB |
| `GetCurrentDirectoryW` and other W functions | the buffer's size in characters | 8 GiB |
| `CreateBitmap`, `CreateCompatibleBitmap` | width and height | 16 GiB |
| `GetDIBits` | the caller's `BITMAPINFOHEADER` | 8 GiB |
| a PE image's `SizeOfImage`, its TLS `SizeOfZeroFill` | the file | 4 GiB, per thread |
| `printf("%*d", w, n)` | the width argument | 2 GiB of spaces |
| `InternetReadFile` | the buffer's size | 4 GiB |
| a cabinet's folder table | the file | tens of GiB of copies |

Most of them share a pattern: Windows writes into the program's own
buffer, a byte at a time if it likes, and so never needs a block of the
program's size. OTW, written in Rust against a `GuestMemory` that reads
and writes slices, makes the bytes first and copies them in after. A
`memset` became `write_bytes(dest, &vec![c; n])`. That is fine for the
`n` a program means, and fatal for the `n` it got wrong.

## Why not just end the program

On Windows a program that asks the kernel for too much gets
`STATUS_NO_MEMORY` back, or at worst ends. The obvious wish for OTW is
the same: when the kernel's heap refuses a block it was making *for a
program*, end that program and leave the OS running. The issue asked
whether Rust allows it. It does not, as OTW's kernel is built.

In a `no_std` crate a failed allocation calls `handle_alloc_error`,
whose default on stable Rust is to panic. The kernel is built with
`panic = "abort"`: there is no unwinding, so the panic handler is called
on the same stack, in the middle of whatever was running, and must not
return. At that moment, deep in a program's `CreateBitmap`:

```mermaid
sequenceDiagram
    participant P as Program thread (ring 3)
    participant R as runner.system_call
    participant G as GDI (subsystem)
    participant H as kernel heap
    P->>R: import trap: CreateBitmap
    R->>R: process lock held, RefCell borrows of the process
    R->>G: call
    G->>G: shared state borrowed mutably (desktop, all processes)
    G->>H: alloc 16 GiB
    H-->>G: null
    G->>G: handle_alloc_error, panic handler
    Note over G: no unwinding: nothing below is dropped
```

To end only the program, the handler would have to leave that stack
for good. Nothing below it would ever be dropped: the process's lock
stays held, its `RefCell`s stay borrowed, and the desktop's shared
state, which every process uses, stays borrowed mutably. The next
process to touch it would panic with "already borrowed" or wait for the
lock forever. Ending the program safely needs those frames to run their
`Drop`s, which is exactly unwinding. A `no_std` kernel can get it (the
`unwinding` crate implements the Itanium unwinder for x86_64 and
AArch64, with `catch_unwind`), but that means building the kernel with
`panic = "unwind"`, unwind tables in the image, and making the code that
runs under a program's call unwind-safe. That is a project of its own,
now #349.

## Failing the call instead

What Rust does allow is asking without panicking. `Vec::try_reserve`
returns an error when the allocator returns null, and the kernel's heap
returns null when it cannot give a block. So the fix is the one Windows
itself makes: the call fails, the program sees the error, and the OS
never comes near the panic handler. A new module, `kernel::sized`, makes
the blocks a program's numbers size:

- `sized::zeroed(len)`, `filled(v, len)`, `with_capacity(n)` and
  `reserve(v, more)` return `None` above `LARGEST` (1 GiB) or when the
  heap refuses, and the call fails with the Windows error: `NULL` and
  `ERROR_NOT_ENOUGH_MEMORY` for `CreateBitmap`, `STG_E_MEDIUMFULL` for a
  stream, a load error for an image.
- `GuestMemory::fill_bytes(va, value, len)` writes a fill in 64 KiB
  pieces, as far as the program's memory goes: `memset`, the zeroing in
  `calloc`, `HeapAlloc` and `LocalAlloc`, `strncpy`'s padding,
  `memcpy_s`'s error path, Win9x's `PageCommit`, `VirtualFree`'s
  decommit (which now zeroes only the pages that were committed, not a
  JIT heap's whole gigabyte reservation). The random-number functions
  do the same in 4 KiB pieces.
- Where Windows has a real limit, OTW now has it too:
  `InitializeProcThreadAttributeList` refuses more attributes than
  exist, `MsiCreateRecord` more than 65535 fields, a cabinet's data
  block more than 32 KiB, `GetNLSVersionEx` writes its 32 bytes whatever
  size the program put in the structure.
- Where Windows writes only what is needed, OTW asks for only that:
  W functions convert through an ANSI copy of at most 32768 characters,
  `InternetReadFile` reads at most a megabyte a call, printf's width and
  precision stop at a million characters. (Writing that test turned up
  a second way to stop the kernel: Rust's `format!("{:.*}", p, x)`
  panics when `p` is above 65535, so `printf("%.70000f", x)` from any
  program did it. A double has 17 significant digits; the precision now
  stops at 65535.)
- A surface has at most 64 Mi pixels (8192 by 8192). `Surface::try_new`
  fails the API that asked; the many places that cannot fail get an empty
  surface, and a window too large to back keeps the size it had.

The headless runner's reads of a program's memory had the same hole as
bare metal's before #336: Unicorn's `mem_read_as_vec` makes the buffer
first. They now make it with `sized::zeroed` and let Unicorn check the
pages before it copies.

## Tests that see what bare metal sees

Overcommit hides a request from the process but not from the allocator.
`sized::TestHeap` is the system allocator with one change: it refuses
any block larger than `LARGEST`, as the kernel's heap would, and notes
the largest it was asked for. The library's unit tests and every
real-program test crate now run on it:

```rust
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
```

A fallible request past the limit then fails the call under test as it
would on bare metal, and an infallible one ends the test run with
`memory allocation of N bytes failed` instead of passing. The unit tests
for this issue pass the numbers a program could get wrong (`memset` of
2^48 bytes, `CreateBitmap(0x7FFFFFFF, 0x7FFFFFFF)`, `GetCurrentDirectoryW`
with a count of 0xFFFFFFFF, `InternetReadFile` with a 4 GiB buffer, a PE
image of 4 GiB, a cabinet with 65535 folders on one block) and check
that the call fails or does its job, with no block of that size asked
for: under the old code each of them aborts the test binary.

## When it still happens

About sixty of the ninety places are not fixed yet (OpenGL and Direct3D
11 texture and shader sizes, GDI+'s image decoders, list views, image
lists, the console's buffer); they are in #350, #351 and #352. Until then a
stop can still happen, and the kernel used to say only
`memory allocation of 8570923464 bytes failed`. Finding Paint's call
took a kernel built to log every import. Now the scheduler's task
notes which import of which program it is serving (one pointer stored
per call), and the panic handler adds it:

```
OTW kernel: stopped: panicked at library/alloc/src/alloc.rs:699:9:
memory allocation of 8570923464 bytes failed (in GDI32.dll!CreateDIBSection)
```

## What it teaches

A test environment that is kinder than the real one passes code that is
wrong. The fix for that is not to run every test on bare metal but to
make the kind environment measure what the real one would refuse: an
allocator that counts sees what overcommit hides.

The other lesson is about where a number comes from. In a kernel, every
size that comes from outside, a program's argument or a header in its
file, is an input to validate, the same as a pointer. Windows mostly
never needs a buffer of the program's size; when OTW does, it has to
ask in a way that can be told no.
