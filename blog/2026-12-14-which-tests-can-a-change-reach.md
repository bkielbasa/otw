---
title: "Which tests can a change reach? Picking OTW's real-program tests from the crate graph and a table of DLL calls"
date: 2026-12-14
issue: [406, 399]
tags: [testing, build, performance]
description: "Every OTW merge reran all 34 real-program tests (Firefox, VLC, installers). A script now follows a change's files to crates, the crates that use them, and the DLL families each test's program was seen calling: a Direct3D 11 change runs 5 of the 34. Two traps on the way: the core's one link to the top crate made every leaf reach everything, and a script that names a folder usually writes to it."
---

OTW is an operating system that runs Windows programs: its own kernel,
its own Win32 DLLs, and a headless runner that runs the same code on a
Linux or macOS host for tests. Besides about 3,400 unit tests it has 34
*real-program tests*: Firefox installs and starts, VLC plays a clip,
Notepad++, IrfanView, the Visual C++ runtime and Internet Explorer 5
install. They are the tests that matter most and they are slow: three at a
time on a build host, the real-program phase of the full check takes most
of its time. Until now every merge ran all of them, whatever it changed.

OTW is being split from one big crate into a workspace
([docs/crate-split.md](../docs/crate-split.md), #399). Step 7 (#406) is the
payoff: run only the tests a change can affect.

## Three sources of truth

A change is a list of files. To get from there to tests, the script
`scripts/affected-tests.py` uses three things that already exist:

```mermaid
flowchart LR
  F[changed files] -->|deepest package dir<br/>cargo metadata| C[crates]
  C -->|dependencies, backwards| R[crates that use them]
  R -->|cargo test -p| U[unit and integration tests]
  R -->|leaf crates| T[tests/real-test-dlls.tsv]
  T --> P[real-program tests<br/>whose program calls a leaf]
  F -->|src/win32/FAMILY, before the split| M[module-deps.py<br/>proposed crate + module graph]
  M --> R
```

1. **`cargo metadata`** gives every workspace package, its directory and
   its dependencies. A file belongs to the deepest package directory that
   holds it; following the dependencies backwards gives every crate whose
   tests could notice. Nothing in the script names a crate, so the crates
   #405 is adding right now need no edit.
2. **The test-to-DLL table**, `tests/real-test-dlls.tsv`. Step 1 of the
   split ran each real-program test with `OTW_TRACE_API=1`, which logs
   every call into the Win32 subsystem as `api DLL!Name` (Firefox's start
   alone: 1.4 million calls to 816 functions), and mapped each call to the
   crate that will serve it: d3d11, dxgi, dcomp, opengl32 to the 3D
   graphics crate, `ImageList_Create` to the common controls, and so on.
   The table keeps the result per test file:

   ```
   firefox_start   otw-win32-audio,otw-win32-com,otw-win32-crypto,otw-win32-dwrite,otw-win32-gfx3d,otw-win32-net,otw-win32-shell
   gdiplus_vm      otw-win32-gdiplus
   paint_alloc     -
   ```

   `scripts/test-dlls.sh`, which records the traces, now rewrites the rows
   of the tests it ran.
3. **The rule for everything else.** A crate that is neither one of those
   leaves nor the top crate (the kernel, the Win32 core, the platform
   layer) can be reached by every program: a change there runs all 34.
   So do `Cargo.toml`, `Cargo.lock`, build scripts, `vendor/` (Unicorn),
   `baremetal/`, CI files, and any path the script cannot place.
   Documentation runs nothing.

## Before the leaves are crates

Today the DLL families are still modules of the one `otw-vm` crate:
`src/win32/d3d11/`, `src/win32/gdiplus/`, ... With only `cargo metadata`,
every Win32 change is "a change to otw-vm" and selects everything, which
would make the tool useless until #405 lands. But the split's own analysis
script, `scripts/module-deps.py`, already reads the sources into a graph
of 245 modules and 1,637 references and knows which crate each module is
proposed for. So for a file of the top crate, `affected-tests.py` asks it:
which proposed crate is this file in, and which proposed crates refer to
it?

The first run said that a change to `src/win32/d3d11/pipeline.rs` was
used by *every* crate: the core, all eleven leaves, the top. That is not
what the code does. The chain was:

```mermaid
flowchart RL
  gfx3d[otw-win32-gfx3d<br/>d3d11, opengl] -->|registered by| top[otw: src/leaves.rs]
  top -.->|"win32::dlls -> leaves<br/>(the one reference up)"| core[otw-win32-core]
  core -->|used by| all[every leaf]
  style top fill:#fde
```

The top crate registers the leaves with the core (`src/leaves.rs`, the
registry of #401), so the top refers to every leaf, as it should. And the
core still has *one* reference up to the top: `win32::dlls` calls the
registration hook. Following "who uses this" backwards from d3d11 went to
the top, from the top to the core through that hook, and from the core to
everything. In the finished workspace that edge cannot exist (the core
will not depend on the top crate; Cargo forbids the cycle), and the top is
by construction above everything, so the walk now stops at the top crate.
After that, and after #403 removed the last three references from the
core down into leaves (glyph outlines from DirectWrite, MD5 from the
crypto module, icon drawing from the common controls), a d3d11 change
reaches only `otw-win32-gfx3d` and the top:

```
$ scripts/affected-tests.py --commit 94d10e8e
  src/win32/d3d11/pipeline.rs: otw-win32-gfx3d (in otw-vm); used by otw, otw-win32-gfx3d; real-program tests of otw-win32-gfx3d: 4
# cargo test: -p otw-vm
# real-program tests: selected, 5 of 34 tests in 4 of 28 files (29 skipped)
  angle_real (1)  firefox32_start (1)  firefox_start (1)  vlc_play (2)
```

## A script that names a folder writes to it

Tests depend on more than Rust code: C sources of small guest programs
(`scripts/guests/d3d11tri.c`), the scripts that compile them, prebuilt
guests in `binaries/guests/`, a video clip in `tests/media/`. For such a
file the script looks for who names it, by path or (in the same folder) by
file name, and follows scripts that are named by other scripts:
`tests/d3d11_vm.rs` names `build-graphics-guests.sh`, which names
`guests/d3d11tri.c`, so a change to that C file runs the d3d11 test.

Two things made that walk find "everything" where it should not:

- `binaries/guests/THREADS32.EXE`, a prebuilt guest, was "used" by six
  build scripts. They name the folder `binaries/guests`, because they
  **write** their output there. A folder named by a script now counts as
  a use only when the namer is code (a test that reads the folder), not
  another script.
- `scripts/guests/d3d11tri.c` reached `crates/otw-platform`, which would
  mean everything: `build-os-image.sh` names `build-arm64-guests.sh`,
  which names the C file, and otw-platform has
  `include_str!("../../scripts/build-os-image.sh")` (a test that checks
  the image script's kernel target). That include reads the script's
  *text*; it does not depend on what the script runs. Through a script,
  only what *runs* it counts now: a test or a build script.

## What it would have saved

Replayed over the 300 commits before it (each commit's files against
today's crates, module graph and table), the selection would have run
5,142 of the 10,200 real-program test runs:

| Commits | Real-program tests run |
|---|---|
| 112 (101 of them documentation) | none |
| 23 (Direct3D 11, the D3D compiler, OpenGL, DirectComposition) | 5 |
| 19 (one test's own file, GDI+, comctl32, DirectWrite, ...) | 1 to 11 |
| 146 (the core, the kernel, the build, several layers at once) | all 34 |

The 146 are the honest part: most of OTW's work is in KERNEL32, USER32,
GDI and the kernel, which every program uses. The selection does not try
to be clever there.

## Where it runs

- **CI**: a `select` job runs the script on a pull request's range and
  hands `cargo test` its `-p` list; a documentation-only pull request
  skips the test matrix. Pushes to master still run everything.
- **The full check** (`verify.sh`, which the coordinator runs once per
  merge batch on a build host) gets an `OTW_SELECT=1` mode: the selection
  is worked out before the job starts, `cargo test` gets the `-p` list,
  and the real-program phase runs only the chosen test binaries.

The rules are pinned by a self-test with a made-up workspace and module
graph (18 cases: documentation, build files, a crate everything uses, a
leaf other leaves use, a new crate, scripts through scripts, the registration
hook), run from `tests/affected_tests.rs` with a few checks against the real
workspace.

What it teaches: a dependency graph answers "what can this change
reach" only if its edges point the way the build does. The one
registration hook that points up, and a "names" relation that cannot tell
reading from writing, each turned a precise answer into "everything".
