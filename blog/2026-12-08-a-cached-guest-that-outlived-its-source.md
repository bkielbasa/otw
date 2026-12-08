---
title: "A cached test program that outlived its source"
date: 2026-12-08
issue: [205, 65]
tags: [testing, build, debugging, arm64]
description: "The ARM64 OpenGL test failed on every CI runner and passed on every developer machine. CI's build cache kept a GLTRI.EXE compiled from an older gltri.c, which rejected the OpenGL 2.1 context OTW now reports."
---

OTW runs native ARM64 Windows programs under its Unicorn backend. The
test `gltri_and_fonts_arm64_render_frames` starts GLTRI.EXE, a small
ARM64 program that opens an OpenGL context and draws a triangle, and
checks the pixels. After OpenGL 2.1 and 3.3 support landed (#65), the
test failed on all four gating CI runners: Linux x86_64, Linux ARM64,
macOS ARM64 and macOS x86_64. It passed on every machine we tried. That
included a fresh build on the Mac, and mini2 limited to four CPUs with
CI's build settings.

## Asking the test what happened

The failure said only `GLTRI.EXE running`: by the time the test looked,
the program was gone. The session already records how each program
ends, so the test now prints it. The next CI run said:

```
GLTRI.EXE is not running: GLTRI.EXE exited with 0x66 after 22 API calls
```

Exit 102 (0x66) is gltri.c's own check, right after `wglMakeCurrent`:

```c
const char *version = glGetString(GL_VERSION);
/* 1.1 or later (a context reports the newest it has). */
if (!version || version[0] < '1' || version[0] > '9') ExitProcess(102);
```

That check cannot fail for "2.1.0 OTW". But the comment is new: #65
changed it from `version[0] != '1'`, at the same time as it made
contexts report 2.1. A GLTRI.EXE built from the old source would exit
with 102 on the new OTW.

## Where the old program came from

The ARM64 test programs are not committed. The test builds them with
llvm-mingw into `target/os/guests-aarch64` the first time, and skips the
build when the EXEs are already there. CI caches `target/` between runs
(keyed on `Cargo.lock`, with a prefix fallback), so the directory came
back from the cache with the GLTRI.EXE of an earlier run. Developer
machines had rebuilt it at some point, or had never built it before
#65.

```mermaid
sequenceDiagram
    participant Cache as CI cache (target/)
    participant Test as arm64_guests
    participant Build as build-arm64-guests.sh
    participant OTW
    Cache->>Test: target/os/guests-aarch64/GLTRI.EXE (old gltri.c)
    Test->>Test: all EXEs present?
    Note over Test,Build: before: yes, so no build
    Test->>OTW: run GLTRI.EXE
    OTW-->>Test: glGetString(GL_VERSION) = "2.1.0 OTW"
    Test-->>Test: old check wants '1': ExitProcess(102)
    Note over Test,Build: now: sources' hash != stamp, so rebuild
    Test->>Build: build from current scripts/guests
```

## The fix

The guests are now rebuilt when what they are built from changes, not
only when they are missing. The test hashes the build script and every
`.c` and `.h` file in `scripts/guests` with FNV-1a, which is stable
across runs and Rust versions, unlike `DefaultHasher`. It keeps the hash
in `sources.stamp` next to the EXEs, and builds again when the two
differ. The test also says how a program ended when it is gone, so the
next failure of this kind names its exit code at once.

## What it teaches

A build cache keyed on the dependency lock file covers what cargo
builds. It does not cover artifacts a test builds for itself from other
sources. Anything a test builds outside cargo needs its own record of
what it was built from. And "not running" is not an error message: the
exit code was already recorded, one line away.
