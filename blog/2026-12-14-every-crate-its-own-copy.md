---
title: "Every crate its own copy: how splitting a Rust crate made a fat-LTO binary 32% larger, and -Zshare-generics"
date: 2026-12-14
issue: [407, 405, 411]
tags: [build, rust, performance, kernel]
description: "Splitting one Rust crate into a workspace grew a fat-LTO, one-codegen-unit release binary from 14.9 to 19.7 MB, all of it code. Generic functions are instantiated again in every crate that calls them, and LTO does not merge the copies. -Zshare-generics=y took it back to 15.1 MB on x86_64, and 13.0 MB on ARM64 (from 23.0)."
---

You split a big Rust crate into a workspace of smaller ones: faster
incremental builds, enforced layering, nothing else should change. The
release profile is as lean as Cargo allows: `lto = true` (fat LTO),
`codegen-units = 1`. The binary should come out the same size, give or
take. Ours grew by a third.

The binary is OTW's kernel, a UEFI executable (`otw-kernel.efi`) that
boots on bare metal and runs Windows programs through OTW's own Win32
DLLs. Those DLLs were one 300k-line crate; we moved its core into one
crate and four DLL families (Direct3D, DirectWrite, GDI+, the HLSL
compiler) into crates of their own, and measured the kernel at each
step, with the same toolchain (rustc 1.100.1):

| | one crate | core split out | + four DLL crates |
|---|---|---|---|
| x86_64 image kernel | 14,899,200 | 16,355,328 | **19,695,104** |
| ARM64 kernel | 18,051,584 | 19,729,920 | **22,993,920** |

All of it was code: `.text` went from 13.7 MB to 18.4 MB on x86_64,
read-only data grew 0.09 MB. With seven more families to go, the kernel
was on its way to +50%.

## Where the copies come from

Rust compiles a generic function where it is *used* with concrete
types, not where it is defined: the definition crate ships its MIR in
the `.rlib`, and every downstream crate that calls `f::<T>` instantiates
its own `f::<T>` (and every generic function `f` calls, with the same
`T`). Inside one crate there is one instance per `T`. Across crates
there is one per crate.

OTW's Win32 core is full of functions like this one, about 540 of them:

```rust
pub fn read_wide_string<M: GuestMemory + ?Sized>(memory: &mut M, at: u32) -> Option<String>
```

`GuestMemory` is the program's address space. Most callers pass a
`&mut dyn GuestMemory` (the registry hands one to every DLL family), so
`M` is the same type everywhere. But each crate that calls it, the core
and every family above it, compiled its own `read_wide_string::<dyn
GuestMemory>`, and its own copy of everything that calls into.

```mermaid
flowchart TB
    subgraph before["one crate"]
        A1["d3d11 code"] --> F1["read_wide_string::&lt;dyn GuestMemory&gt;<br/>(one instance)"]
        B1["gdiplus code"] --> F1
        C1["core code"] --> F1
    end
    subgraph after["one crate each"]
        A2["otw-win32-gfx3d"] --> F2["its own instance"]
        B2["otw-win32-gdiplus"] --> F3["its own instance"]
        C2["otw-win32-core"] --> F4["its own instance"]
    end
```

## Why fat LTO does not fix it

The intuition is that fat LTO puts all the code in one LLVM module, so
duplicates should collapse. They do not, for two reasons:

- The instances have **different symbol names**: each is mangled with
  the instantiating crate's hash, and they are local to it. LTO merges
  modules, it does not unify functions by what they are.
- LLVM's function merging (`MergeFunctions`) folds only functions that
  are **identical** after optimisation. Each crate optimises its copy
  before LTO, inlining whatever that crate's callers made attractive, so
  the copies are rarely identical by the time LTO sees them.

So the copies survive, one per crate, and every crate added makes more.

## -Zshare-generics

rustc has a switch for this: `-Zshare-generics=y`. With it, a crate
exports the generic instances it compiled, and a downstream crate that
needs the same instance links to the upstream one instead of making its
own. Debug builds have it on by default (it saves compile time there).
Optimised builds do not, and it is a `-Z` flag: nightly only, or a
stable toolchain with `RUSTC_BOOTSTRAP=1`.

The same kernels, built with it:

| | one crate | core split out | + four DLL crates |
|---|---|---|---|
| x86_64 image kernel | 14,899,200 → 15,073,792 | 16,355,328 → 15,066,624 | 19,695,104 → **15,067,648** |
| ARM64 kernel | 18,051,584 → 12,924,416 | 19,729,920 → 12,982,272 | 22,993,920 → **12,988,416** |

With sharing, the split costs nothing: the three columns are within
0.5% of each other on both architectures. Two things in the table are
worth knowing before you turn it on:

- **It changes the unsplit build too.** Sharing made the one-crate
  x86_64 kernel 1% larger (8% on the other x86_64 target) and the ARM64
  one 28% smaller. Instances shared from upstream crates, the standard
  library's among them, are not inlined and specialised as freely, which
  can cost or save. It is a different build, not only a fix for the
  split: measure both, and test what you ship.
- **It is unstable.** We set it for every build of the kernel in one
  place, `baremetal/.cargo/config.toml`: the flag in each target's
  `rustflags`, and `RUSTC_BOOTSTRAP = "1"` in its `[env]` section. Cargo
  passes `[env]` to every rustc it runs (it reached the target probes
  too), so a plain `cargo build --target ...` in that directory, the
  image script, CI and the release all build the same kernel on the
  stable toolchain.

## The stable fix, done (#411)

The copies exist because the functions are generic over a type that is
nearly always `dyn GuestMemory`. Taking `&mut dyn GuestMemory` makes
them ordinary functions, compiled once in their crate and called from
everywhere, with no flag. Since every caller ended up with
`M = dyn GuestMemory` anyway, no code that runs changed: about 900
signatures, rewritten by a script (drop `<M: GuestMemory + ?Sized>`,
`&mut M` becomes `&mut dyn GuestMemory`, `::<M>` goes).

The compiler had one objection, five times:

```rust
// fn pumped(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32)
pumped(ctx, memory, memory.current_thread());
// error[E0502]: cannot borrow `*memory` as immutable because it is
// also borrowed as mutable
```

With `memory: &mut M` this compiled: passing `memory` is an implicit
reborrow, and a reborrow is a *two-phase borrow*, which lets later
arguments read through it before the call activates it. Passing a
`&'a mut (dyn Trait + 'a)` where the callee wants its own, shorter
object lifetime is not a reborrow but a coercion (`&mut T` is invariant,
so the trait object's lifetime can only shrink through rustc's unsizing
coercion), and that coercion's reborrow is not two-phase (a known
limitation, rust-lang/rust#47489). Reading the value into a `let` first
fixes it.

What each DLL crate compiled of the core went from about 2,300
functions to at most 14 (the core's functions that take a closure, one
per closure). The kernels, without and with `-Zshare-generics=y`:

| | before | after |
|---|---|---|
| x86_64 image kernel | 23,671,296 / 15,144,960 | **15,042,560** / 15,107,072 |
| ARM64 kernel | 27,169,792 / 13,078,016 | 18,244,608 / **13,059,584** |

Without sharing the split now costs about 1% (the unsplit kernels were
14,899,200 and 18,051,584). Sharing makes the x86_64 kernel slightly
larger, so it is off there; on ARM64 it is still 28% smaller, as it was
before any split, so that one target keeps the flag. A loop of API
calls through the core ran as fast as before.

## What it teaches

- Splitting a crate is not free at run time. Generic code is
  instantiated once **per instantiating crate**, and fat LTO with one
  codegen unit does not undo that. Measure the release binary before
  and after a split, not only the build times.
- `-Zshare-generics=y` removes the per-crate copies. It is unstable and
  it changes code generation beyond the split; measure and test it on
  every target.
- A generic parameter that is almost always one type (`dyn Trait`) is
  duplication waiting for a crate boundary. A `&mut dyn Trait` parameter
  is compiled once.
- Moving from `&mut M` to `&mut dyn Trait` can break
  `f(x, x.read())`: a coercion is not a two-phase borrow.
