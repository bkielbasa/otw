---
title: "The first two crates: what splitting 20k lines out of a 356k-line crate bought, and the one dependency the analysis could not see"
date: 2026-12-14
issue: [402, 399]
tags: [build, performance, testing, memory, d3d11, kernel]
description: "OTW was one 356k-line Rust crate. Moving the platform shim and the shader code into crates of their own showed a dependency from the heap's size checks up into the kernel's process containment that no reference graph listed, three rules of macro and crate re-exports, and, measured, an edit to a shader file going from a 3-minute, 9 GB rebuild to 41 seconds (6 seconds for the shader crate's own tests)."
---

OTW is an operating system that runs Windows programs: its own kernel,
its own Win32 DLLs, and a headless runner that runs the same code on
Linux or macOS for tests. Until this week all of it was one Rust crate,
`otw-vm`: 356k lines, 470 files. One crate is one compilation unit for
rustc. Change a comment in the Direct3D shader interpreter and rustc
re-checks every module of the crate, from the FAT32 driver to the
taskbar; the lib's test build peaked at 8 to 14 GB in one process.

Issue #399 planned the way out: a Cargo workspace whose crates follow the
layers and the DLL families, so a change says what it can affect
([docs/crate-split.md](../docs/crate-split.md)). Its step 3 (#402) is the
first real move, the two crates that need nothing above them:

- **otw-platform** (4.6k lines): what OTW needs from the system it runs
  on. With the `std` feature it *is* the standard library
  (`pub use ::std::*`); without it, it is the part of std's interface OTW
  uses, built on `core` and `alloc` and on what the bare-metal kernel
  provides. Every module of OTW names it `std`
  (`use crate::platform as std;`).
- **otw-shader** (15.3k lines): the DXBC shader bytecode and its
  interpreter, texture formats and block compression, the tessellator,
  the GLSL front end and the rasterizer, the code Direct3D 11, OpenGL and
  the HLSL compiler share.

```mermaid
flowchart BT
  platform["otw-platform<br/>std shim, print macros, sized, TestHeap"]
  shader["otw-shader<br/>dxbc, bc, format, tessellator, glsl, raster"]
  vm["otw-vm (the rest, 336k)<br/>re-exports both where they were"]
  kernel["baremetal: otw-kernel (UEFI)<br/>no_std, 3 targets"]
  shader --> platform
  vm --> shader
  vm --> platform
  kernel --> vm
```

`otw-vm` re-exports both where they used to be
(`pub use ::otw_platform as platform;`,
`pub use otw_shader::{bc, dxbc, format, tessellator};` inside
`win32::d3d11`), so of the 34,000 references in the code almost none
changed.

## The dependency nobody listed

The analysis of step 1 (`scripts/module-deps.py`, a parser of `src/`
that resolves every `crate::` path, `use` and `super::`) said that
`platform` used one thing above it: `kernel::sized`, the helpers that
make a buffer whose size a program chose (`sized::zeroed(len)` returns
`None` instead of stopping the kernel when a program asks for 8 GiB).
`sized` belongs in the platform anyway, so it moved with it. The first
build said:

```
error[E0433]: cannot find `contain` in `super`
  --> crates/otw-platform/src/sized.rs:50:34
   |
50 |     let _may_be_refused = super::contain::fallible();
```

`sized` itself used the kernel: `kernel::contain`, the code that ends
only a nested program when a block its call needed cannot be had (#366).
On the headless runner the tests' allocator (`TestHeap`, which refuses a
block past 1 GiB as the bare-metal heap would) calls
`contain::host::refused(size)`: if the thread is serving a call of a
program started by another one, that program is ended with
`STATUS_NO_MEMORY` and the run goes on. And `sized::zeroed` marks its own
requests `fallible()` first, so a refusal it handles itself is left
alone.

The analysis could not list it: while `sized` lived in `kernel`, the
reference `super::contain` went from `kernel` to `kernel`, an edge inside
one unit. Only the move made it an edge between crates, and the wrong
way. A reference graph of modules says what a move of a whole module
costs; what moving *part* of a module costs, the compiler says.

The fix inverts it, as #387 did for the end of a process:

```mermaid
sequenceDiagram
  participant vm as vm::NestedLauncher
  participant host as kernel::contain::host
  participant sized as otw-platform sized
  participant heap as TestHeap (global allocator)
  vm->>host: nested(pid)
  host->>sized: on_refused(refused)  (an AtomicPtr store)
  Note over sized,heap: later, on a thread serving that program's call
  heap->>heap: alloc(2 GiB): past LARGEST
  heap->>sized: refused(bytes)
  sized->>host: hook(bytes)
  host->>host: decide: fallible()? nested? locks held?
  host-->>vm: on_ended(pid, STATUS_NO_MEMORY), thread given up
```

The `fallible()` counter (a thread-local) moved down into `sized`, which
needs it, and `contain` reads it (`sized::is_fallible()`). The refusal
is a hook: `TestHeap` calls whatever function was registered, and
`contain::host` registers itself in `nested(pid)`, the first moment a
refusal can matter (only a nested process's call is ever ended; for
anything else `decide` returns nothing). The tests of #366 that end a
nested process asking for 2 GiB pass unchanged.

## Three rules of re-exporting a crate

**`#[macro_use] extern crate` takes every macro at the crate's root,
re-exported ones too.** Without std, OTW's `eprintln!`, `println!` and
`thread_local!` were `macro_rules!` in `lib.rs`. A macro has to be
`#[macro_export]`ed to leave its crate; the crates above take them with
`#[macro_use] extern crate otw_platform;`. That also brought in `vec!`
and `format!`: otw-platform's root re-exports `alloc::{vec, format}`
without std and `std::*` with it, and `#[macro_use]` imports those as
well. The old `#[macro_use] extern crate alloc;` of `otw-vm` became
unused (a warning), and was dropped.

**A crate named by `extern crate` cannot be re-exported.**
`#[macro_use] extern crate otw_platform;` plus
`pub use otw_platform as platform;` is `pub_use_of_private_extern_crate`,
a future-incompatibility lint that is deny-by-default (an error), even
written as `::otw_platform`: both resolve to the private `extern crate`
item. Renaming the item (`extern crate otw_platform as
otw_platform_macros;`) leaves the name `otw_platform` to the dependency
Cargo passes in, which may be re-exported.

**`extern crate alloc` at a root that glob-re-exports std shadows
`std::alloc`.** With std, otw-platform's root is `pub use ::std::*;`. An
`extern crate alloc;` beside it is a private item named `alloc`, and it
wins over the glob: `otw_platform::alloc` (`std::alloc` to every module
above: `Layout`, `System`) would be the private crate, not std's module.
Rust warns ("private item shadows public glob re-export"). So the crate
declares `alloc` only without std, and its two std-mode users name
`::std::alloc` and `crate::vec::Vec` instead.

## Tests that need two crates

139 unit tests moved with the shader code. Four of them did not fit: they
run WebRender's pixel shaders and a shader with flow in every lane
through the interpreter, a quad at a time against a pixel at a time, and
the shaders are compiled from HLSL by OTW's own `d3dcompiler`, which
stays in `otw-vm`. A dev-dependency of otw-shader on otw-vm would compile
all of otw-vm for the shader's tests. Instead the checks they use (the
bindings that answer with what they were asked, "a helper run records
what the whole program does", "the lanes of a quad run as pixels on their
own") became `otw_shader::dxbc::testing`, compiled for otw-shader's tests
and under a `testing` feature that `otw-vm` turns on as a
dev-dependency; the HLSL parts of the four tests live in `otw-vm`
(`win32::d3d11::compiled_shader_tests`). The bytecode-only parts stayed.

## Measured

Same host (mini2: Zen 3, 16 threads, 28 GB; another agent's job in the
other slot, as usual), `scripts/cargo.sh test --no-run`, which builds
every test binary, before (master) and after. The edit is a constant in
the interpreter (`STEP_LIMIT` in `dxbc/exec.rs`); memory is the largest
single process (GNU time's maximum RSS: rustc on `otw-vm`).

| | before | after |
|---|---|---|
| clean, dependencies included | 7m 15s, 13.9 GB | 7m 32s, 13.7 GB |
| OTW's own crates from scratch | 7m 26s, 13.7 GB | 6m 25s, 13.5 GB |
| a shader file edited | 2m 58s, 9.0 GB | **41 s, 5.9 GB** |
| ... and edited back | 3m 04s, 8.8 GB | 43 s, 5.7 GB |
| a shader file touched (no change) | 1m 18s, 5.7 GB | 38 s, 5.6 GB |
| edited, only the shader crate's tests (`-p otw-shader`) | (the lib: 2m 58s) | **5.9 s, 0.54 GB** |

```mermaid
xychart-beta
  title "Rebuild after editing one shader file (seconds)"
  x-axis ["before: test --no-run", "after: test --no-run", "after: -p otw-shader"]
  y-axis "seconds" 0 --> 180
  bar [178, 41, 6]
```

A clean build does not get faster: `otw-vm` is still 336k lines in one
unit, the build's critical path and its peak memory. What changes is an
edit below it. After the split, otw-shader is rebuilt (seconds), and then
`otw-vm` is "compiled" again because a dependency changed, but rustc's
incremental cache finds that nothing `otw-vm` can see of otw-shader
changed (a function body behind a non-generic, non-inline signature) and
reuses nearly all of its work; what is left of the 41 seconds is mostly
relinking the 77 integration-test binaries and the lib's. Before, the same edit was a change inside
the crate, and incremental compilation redid three minutes of it. And
when only the shader matters, its 139 tests build alone in 6 seconds and
half a gigabyte, where they used to need the whole 356k-line test
binary.

## What it teaches

- A module dependency graph sees edges between the units it was given.
  Moving part of a unit (one file out of `kernel`) can uncover an edge
  that was inside it; the compiler is the only complete check.
- An allocator in a lower crate that must call up into a higher one
  takes a hook, registered by the higher crate at the moment the call
  can first matter, not at start-up (there is no start-up in a test
  binary's global allocator).
- Re-exporting a crate under the name its users already use keeps a
  split cheap: no call site changed for `platform`, `kernel::sized`,
  `win32::d3d11::dxbc` or `win32::raster`.
