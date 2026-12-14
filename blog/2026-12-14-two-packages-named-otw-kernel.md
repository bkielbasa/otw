---
title: "Two packages named otw-kernel, and test helpers that vanish across a crate line: moving OTW's kernel and file systems into crates"
date: 2026-12-14
issue: [404, 399]
tags: [build, performance, testing, kernel]
description: "Splitting OTW's kernel and its file-system/update layer out of the 336k-line otw-vm crate needed no new hook, but hit a lockfile collision with the bare-metal binary's own package name and five test helpers that #[cfg(test)] hid from the crate above. An edit in the kernel went from a 2-minute, 8.3 GB rebuild to 22 seconds."
---

OTW is an operating system that runs Windows programs: its own kernel,
its own Win32 DLLs, and a headless runner that runs the same code on a
Linux or macOS host for tests. It is being split from one big Rust crate
into a workspace ([docs/crate-split.md](../docs/crate-split.md)). Step 3
moved out the platform shim and the shader code
([the first two crates](2026-12-14-the-first-two-crates.md)). Step 4
(#404) moves the next two layers from the bottom:

- **otw-kernel** (18.8k lines): PE loading, processes and their CPU,
  scheduling, the guest address space, structured exception dispatch.
- **otw-fs** (20.2k lines): FAT32 and NTFS, Deflate and ZIP, the ACPI
  tables and their AML interpreter, sound formats and the mixer, and the
  updater of OTW's own parts (with the `build.rs` that stamps
  `update::VERSION`).

```mermaid
flowchart BT
  platform["otw-platform"]
  kernel["otw-kernel 18.8k"]
  fs["otw-fs 20.2k<br/>fat32, ntfs, archive, acpi, audio, update"]
  shader["otw-shader 15.3k"]
  vm["otw-vm (Win32, vm, shell: ~300k)<br/>pub use otw_kernel as kernel; pub use otw_fs::fat32; ..."]
  bm["otw-baremetal<br/>(binary: otw-kernel.efi)"]
  kernel --> platform
  fs --> platform
  shader --> platform
  vm --> kernel & fs & shader & platform
  bm --> vm
```

The analysis script said neither layer references anything above it, and
this time the compiler agreed: no hook was needed, unlike step 3's
`sized -> contain` edge. `otw-vm` re-exports both where they were, so
the 117 `otw_vm::kernel::...` paths of the bare-metal kernel, the tools and the integration tests, and the
thousands of `crate::kernel::...` paths in the Win32 layers did not
change. Two things the reference graph could not show broke anyway.

## The name was taken

The first bare-metal build stopped before compiling anything:

```
error: package collision in the lockfile: packages otw-kernel v0.1.0
(.../baremetal) and otw-kernel v0.1.0 (.../crates/otw-kernel) are
different, but only one can be written to lockfile unambiguously
```

The UEFI kernel's own package in `baremetal/` was already called
`otw-kernel`, after its binary. Cargo identifies a package in
`Cargo.lock` by name and version (the source is written only for
registry and git packages), so two path packages `otw-kernel 0.1.0` in
one dependency graph cannot both be recorded. The host workspace never
sees `baremetal/` (it is excluded, a workspace of its own), so the host
build and all its tests were fine; only the three kernel builds failed.
The fix renames the bare-metal *package* to `otw-baremetal` and keeps
`[[bin]] name = "otw-kernel"`: the file every script boots,
`otw-kernel.efi`, keeps its name.

## Test helpers behind `#[cfg(test)]`

`cargo check --all-targets` then failed in `otw-vm`'s tests:

```
error[E0432]: unresolved import `crate::kernel::resources::tests`
```

`#[cfg(test)]` is set only while compiling the crate whose tests are
being built. While the kernel was a module of `otw-vm`, the shell's tests
could use the kernel's test helpers: the resource builders that make a
small PE file with a manifest or a version block (`image_with`,
`version_block`), `pe::testing`'s minimal DLLs, `memory::TestWindow`.
The same went for otw-fs: the FAT32 `test_image()` and the signed test
manifests of the updater. Once they are in another crate, that crate is
built as an ordinary dependency for `otw-vm`'s tests, without `cfg(test)`,
and the helpers are not there.

```mermaid
sequenceDiagram
  participant cargo
  participant k as otw-kernel (dependency)
  participant vm as otw-vm (under test)
  cargo->>k: rustc (no --test: cfg(test) off)
  Note over k: #[cfg(test)] mod tests { image_with, ... } compiled out
  cargo->>vm: rustc --test (cfg(test) on)
  vm-->>k: use kernel::resources::tests::image_with
  k-->>vm: E0432: no `tests` in `resources`
  Note over cargo,vm: fix: otw-kernel's `testing` feature,<br/>on in otw-vm's [dev-dependencies]
```

The helpers moved into modules named `testing` under
`#[cfg(any(test, feature = "testing"))]` (the `tests` modules glob
re-export them, so the crates' own tests keep their paths), and `otw-vm`
asks for `features = ["testing"]` in its `[dev-dependencies]`. With
Cargo's second resolver, a dev-dependency's features are not unified into
an ordinary build, so the release binary and the bare-metal kernel never
contain them. otw-shader had done the same for its interpreter checks in
step 3.

## Measured

Same host and method as step 3 (mini2, `scripts/cargo.sh test --no-run`,
which builds every test binary; memory is the largest single process).
The edit changes a string in a small non-generic kernel function.

| | before | after |
|---|---|---|
| clean, dependencies included | 5m 49s, 10.6 GB | 5m 48s, 10.4 GB |
| a kernel file edited | 1m 57s, 8.3 GB | **22 s, 4.4 GB** |
| ... and edited back | 2m 04s, 8.4 GB | 21 s, 4.4 GB |
| a kernel file touched | 24 s, 4.6 GB | 21 s, 4.3 GB |

```mermaid
xychart-beta
  title "Rebuild after editing one kernel file (seconds)"
  x-axis ["before", "after"]
  y-axis "seconds" 0 --> 130
  bar [117, 22]
```

As in step 3 the clean build does not move: `otw-vm` is still the
critical path. An edit below it now rebuilds the small crate, and rustc's
incremental cache finds nothing `otw-vm` can see changed; what is left is
mostly relinking the test binaries. The kernel's own 161 tests
(`cargo test -p otw-kernel`) build in half a gigabyte.

## What it teaches

- A crate's name is global in its dependency graph, including the graphs
  of other workspaces that depend on it. Check the names of the packages
  *above* before naming one below.
- `#[cfg(test)]` is per crate. Helpers another crate's tests use need a
  feature, turned on from `[dev-dependencies]`, and a module name that
  says they are for others (`testing`), not the crate's own `tests`.
