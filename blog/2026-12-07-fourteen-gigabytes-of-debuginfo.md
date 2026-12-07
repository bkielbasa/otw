---
title: "14 GB to compile the unit tests: full debuginfo times sixteen LLVM threads"
date: 2026-12-07
issue: [156]
tags: [testing, performance, memory, build]
description: "Building OTW's 2,000 library unit tests took 14.4 GB in one rustc process, more than the build hosts' job caps. The linker and rustc's front end were not to blame: it was full debuginfo in the LLVM modules that 16 codegen threads hold at the same time. Line tables only halved it, and backtraces still have line numbers."
---

OTW's library crate is about 250,000 lines of Rust: the Win32 layers, the
shell, the kernel's portable parts. Its unit tests (2,024 `#[test]`
functions in the same crate) are compiled into one test binary by one
`rustc` process. On the build host, a 16-thread Zen 3 machine with 28 GB
that runs two jobs at a time under systemd memory caps, that one process
grew to 14.4 GB. Jobs capped at 12 GB were OOM-killed before a single test
ran, and every test suite had to be given a 16 GB cap, which left room for
little else on the machine.

## Measuring the right thing

Each measurement was a cold compile of the lib test crate alone: build
everything once, `cargo clean -p otw-vm`, then
`time -f %M cargo test --lib --no-run`. GNU time's `%M` is the largest
resident set of any single process in the tree, not the sum, so it points
at one process. (On NixOS there is no `/usr/bin/time`; `env time` finds
the one on the `PATH`.)

The first suspect was the linker: a test binary with full DWARF is large,
and linkers are known to use a lot of memory. Wrapping the linker in its
own `time` settled it:

| debuginfo | whole build, peak | linker alone, peak |
|---|---|---|
| full (`debug = 2`, the dev default) | 13.8 GB | 3.9 GB |
| line tables only | 7.6 GB | 1.8 GB |

So the peak was rustc itself. Its own `-Z time-passes` report (rustc
1.100, with `RUSTC_BOOTSTRAP=1`) shows where its memory goes, measured at
the edges of each pass:

| pass | rss at the end, full debuginfo | rss at the end, line tables |
|---|---|---|
| type checking | 1.3 GB | 1.3 GB |
| borrow checking | 2.1 GB | 2.1 GB |
| monomorphization | 3.4 GB | 3.4 GB |
| `codegen_crate` | 7.8 GB | 6.2 GB |

The front end does not care about debuginfo: up to monomorphization the two
builds use the same memory. Everything that differs happens in
code generation, and even there the pass-boundary numbers (7.8 GB) are well
under the 14 GB that `time` saw. The peak is inside `codegen_crate`, while
it is running.

## What happens inside codegen

In a debug build with incremental compilation, rustc splits the crate into
up to 256 codegen units. The main thread turns each one into an LLVM
module; worker threads optimize and emit them. The number of workers is
limited by cargo's jobserver, and the lib test crate is the last thing
cargo builds, so it gets every token: 16 on this machine. Each in-flight
module carries its own debuginfo metadata, and with `debug = 2` that is
every type, every local variable and every inlined scope, duplicated in
each unit that uses them.

```mermaid
sequenceDiagram
    participant C as cargo (jobserver, 16 tokens)
    participant M as rustc main thread
    participant W as LLVM workers (up to 16)
    C->>M: last crate: all 16 tokens free
    loop for each of ~256 codegen units
        M->>M: MIR -> LLVM IR + debuginfo metadata
        M->>W: hand over the module
        Note over W: each worker holds a whole module<br/>(IR + DWARF types, scopes, variables)<br/>while it optimizes and emits it
    end
    W-->>M: object files
    M->>C: link (separate process, 3.9 GB peak)
```

The peak is the main thread's state plus up to 16 modules at once. Two
measurements change one factor each:

| test profile | jobs | peak | time |
|---|---|---|---|
| full debuginfo | 16 | 14.4 GB | 253 s |
| full debuginfo | 4 | 9.9 GB | 398 s |
| full debuginfo, not incremental (16 large units) | 16 | over 16 GB (OOM-killed) | - |
| line tables, not incremental | 16 | 12.4 GB | 396 s |
| line tables | 16 | 7.9 GB | 204 s |
| line tables, 64 codegen units | 16 | 7.8 GB | 220 s |
| no debuginfo | 16 | 6.4 GB | 181 s |

Fewer threads lower the peak but make the build much slower. Turning
incremental compilation off makes things worse, not better: without it
rustc uses 16 codegen units, so each module in flight is far larger.
Changing the number of codegen units barely moves the result. The thing
that matters is how much debuginfo each module carries.

## The fix

```toml
[profile.test]
debug = "line-tables-only"
```

Line tables are what a backtrace needs. A panicking test still shows
`at ./tests/zz_bt_probe.rs:10:14` for each frame. What goes away is the
type and variable information a debugger uses to print locals, and the
test binaries are rarely run under a debugger. `cargo build` (the dev
profile) keeps full debuginfo, and the UEFI kernels have their own workspace
and release profile and are not affected (2.5 GB and 2.8 GB peaks).

| | before | after |
|---|---|---|
| `cargo test --lib --no-run`, peak | 14.4 GB | 7.9 GB |
| `cargo test --lib --no-run`, time | 253 s | 204 s |
| full `cargo test` (build + 2,240 tests), peak | 14.6 GB | 7.6 GB |
| full `cargo test`, time | 330 s | 296 s |

The build is faster too: less metadata to generate, optimize and write
out, and a smaller binary to link.

## What it teaches

- A large peak in rustc during codegen depends on two things multiplied
  together: how big each LLVM module is (debuginfo is a large part of
  that) and how many of them are in flight (the jobserver tokens free when
  the crate builds). A crate that builds last gets every token.
- `time -f %M` is the largest single process, which makes it easy to tell
  rustc and the linker apart once the linker is wrapped in its own `time`.
- `-Z time-passes` only sees memory at pass boundaries. A peak that is
  higher than any boundary number happened inside a pass, and here that
  pass was the parallel codegen.
- Test binaries need line numbers for backtraces, not full debuginfo.
