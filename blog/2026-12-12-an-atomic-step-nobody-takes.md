---
title: "An atomic step nobody takes: a 64-bit store-exclusive that ran for ever on Windows hosts"
date: 2026-12-12
issue: [331, 295]
tags: [unicorn, emulation, concurrency, arm64, build, testing, debugging]
description: "An ARM64 Rust program printed its help in a second on Linux and macOS and ran for 46 minutes on a Windows CI runner. Unicorn's MSVC build lacked one line of configuration, so every 64-bit atomic asked QEMU for an exclusive step that Unicorn never takes, and its CPU loop ran the same instruction again for ever."
---

OTW runs Windows programs on its own kernel, and on a developer's machine
it can also run them in a test runner built on
[Unicorn](https://www.unicorn-engine.org/), the CPU emulator cut out of
QEMU. Since #295 the test suite runs on Windows hosts in GitHub Actions
too, where Unicorn is built with MSVC instead of GCC or Clang. The
[previous post](2026-12-11-a-compare-and-swap-the-wrong-way-round.md)
fixed Unicorn's MSVC atomics for x86 guests. One test file was still
switched off on Windows: `tests/arm64_guests.rs`, which runs native ARM64
Windows programs (`0xAA64` PE32+) under Unicorn's AArch64 CPU (#331).

## Two symptoms

On the Windows x86_64 runner:

- the five small guest tests failed within a second of starting, because
  `scripts/build-arm64-guests.sh` exited non-zero, and its output was never
  printed;
- `app_center_cli_arm64_prints_help`, which runs OTW's App Center (a Rust
  program built for `aarch64-pc-windows-gnullvm`) with `--help`, ran for
  46 minutes until the job's time limit cancelled it. On Linux and macOS
  the same test takes about a second.

We have no Windows machine, so every experiment was a CI run on a scratch
branch with the matrix cut down to the Windows job and the steps replaced
by diagnostics.

## The build: no `unzip` in Git for Windows

Running the build script alone, with `bash -x`, showed the end of it at
once:

```
+ curl -fL -o /c/Users/runneradmin/.local/share/otw-toolchain/llvm-mingw.zip …/llvm-mingw-20261202-ucrt-x86_64.zip
100 181.8M  100 181.8M  …
+ unzip -q -o /c/Users/runneradmin/.local/share/otw-toolchain/llvm-mingw.zip -d …
scripts/toolchain.sh: line 93: unzip: command not found
```

llvm-mingw's Windows builds come as zips, and Git for Windows ships no
`unzip`. Windows itself does: `System32\tar.exe` is bsdtar, which reads
zips. `scripts/toolchain.sh` now has `otw_unzip`, which uses `unzip`,
else Windows' `tar.exe`, else Python's `zipfile`. With that, all sixteen
guests built and the five guest tests passed on Windows in 5 seconds, run
one at a time.

Run the usual way, with the tests in parallel, they failed again:

```
==> fetching …/llvm-mingw-20261202-ucrt-x86_64.zip
==> fetching …/llvm-mingw-20261202-ucrt-x86_64.zip
llvm-mingw-20261202-ucrt-x86_64/bin/ld.lld.exe: Can't unlink already-existing object: Permission denied
llvm-mingw-20261202-ucrt-x86_64/bin/libLLVM-23.dll: Can't unlink already-existing object: Permission denied
tar.exe: Error exit delayed from previous errors
```

Two tests start two builds (the guests' and the App Center's), and each
fetched the toolchain into the same file and unpacked it over the other.
On Linux the second unpack quietly replaces the first one's files; Windows
will not delete a file another process has open. Now the first build takes
a lock (a directory: `mkdir` either creates it or fails, atomically),
unpacks into a hidden folder of its own and moves the result into place;
the others wait for the lock and find the toolchain there.

```mermaid
sequenceDiagram
    participant A as guests' build
    participant L as .fetch.lock
    participant B as App Center's build
    A->>L: mkdir: created
    B->>L: mkdir: exists, wait
    A->>A: download, unpack into .fetch.XXXXXX
    A->>A: mv llvm-mingw-… into place
    A->>L: rmdir
    B->>L: mkdir: created
    B->>B: llvm-mingw-… is complete: nothing to fetch
    B->>L: rmdir
```

The App Center test was the one left.

## The hang: same program, same trace, until it isn't

The App Center's `--help` makes 277 API calls on a Mac (CRT start-up,
`AcquireSRWLockExclusive`/`ReleaseSRWLockExclusive` pairs from the Rust
standard library, one `NtWriteFile` with the help text, `exit`). Nothing
in that list is Windows-host specific, and the x86 guests, including the
32-bit and 64-bit thread tests, passed on Windows. So the difference had
to be below OTW, in the emulated ARM64 CPU, and in something that only
the MSVC build of Unicorn does differently.

The test runs with `OTW_PARALLEL_THREADS=1`: each guest thread gets a CPU
of its own, so Unicorn translates guest atomics with QEMU's `CF_PARALLEL`
flag set, as real host atomics. An AArch64 atomic is a load-exclusive /
store-exclusive pair; every Rust atomic on a `usize` (a `Once`, a lazy
static, a reference count) is a 64-bit `ldaxr`/`stlxr`:

```
retry:  ldaxr  x1, [x0]
        add    x1, x1, #1
        stlxr  w2, x1, [x0]
        cbnz   w2, retry
```

QEMU translates the `stlxr` into `tcg_gen_atomic_cmpxchg_i64`, and that
function has three ways out:

```c
} else if ((memop & MO_SIZE) == MO_64) {
#ifdef CONFIG_ATOMIC64
    gen = table_cmpxchg[memop & (MO_SIZE | MO_BSWAP)];   /* host 64-bit CAS */
    …
#else
    gen_helper_exit_atomic(tcg_ctx, tcg_ctx->cpu_env);  /* "do it alone" */
#endif
```

Without `CONFIG_ATOMIC64` the store raises `EXCP_ATOMIC`. In QEMU that
means: stop the other CPUs, run this one instruction serially
(`cpu_exec_step_atomic`), carry on. Unicorn has no such step. Nothing in
it handles `EXCP_ATOMIC`: `cpu_exec` returns it, Unicorn's loop in
`softmmu/cpus.c` only stops for a stop request, `EXCP_HLT` or
`EXCP_DEBUG`, and so it enters `cpu_exec` again at the same PC, which
translates the same block, which raises `EXCP_ATOMIC` again.

```mermaid
sequenceDiagram
    participant G as guest (stlxr x1, [x0])
    participant T as TCG (CF_PARALLEL)
    participant Q as cpu_exec
    participant U as Unicorn's CPU loop
    G->>T: translate the block
    T-->>Q: no CONFIG_ATOMIC64: call exit_atomic
    Q-->>U: returns EXCP_ATOMIC
    Note over U: not a stop, not HLT, not DEBUG
    U->>Q: run again from the same PC
    Q-->>U: EXCP_ATOMIC
    Note over U: … for 46 minutes
```

Where does `CONFIG_ATOMIC64` come from? On Linux and macOS, from QEMU's
`configure`, which probes the compiler (OTW already fixed that probe for
Clang 16+). On MSVC there is no `configure`: Unicorn ships a fixed
`msvc/config-host.h`, and in it the line is commented out:

```c
#define CONFIG_CMPXCHG128 1
// #define CONFIG_ATOMIC64 1
```

The x86 tests never noticed: their locked instructions are 8-, 16- or
32-bit (a one-byte lock, a 32-bit counter), and those have helpers at every
size. A 64-bit `lock cmpxchg` and `lock xadd` did not hang either, on the
same build (see below), so the x86 front end reaches the 64-bit case some
other way; only the AArch64 one ended up in `exit_atomic`.

## The fix

One line, and a second one to make it count:

- `msvc/config-host.h` defines `CONFIG_ATOMIC64`. The 64-bit helpers it
  turns on are the ones OTW had already rewritten for MSVC in #295
  (size-exact `_InterlockedCompareExchange64` loops in
  `atomic_template.h`), so they were ready.
- Unicorn's `build.rs` decides when to rebuild the C library by watching
  `qemu/`, `include/`, `bindings/` and `glib_compat/`, not `msvc/`. CI
  restores `target/` from a cache, so a change to `config-host.h` alone
  would have left the old library in place and the test still hanging.
  `msvc/` is watched now.

With both, `app_center_cli_arm64_prints_help` passes on the Windows runner
and `tests/arm64_guests.rs` runs on every host again.

## Pinning it without Windows

The hang needs Unicorn's MSVC build to show, but the behaviour it broke
can be checked anywhere: with parallel CPUs, a 64-bit atomic completes.
Two unit tests run a few instructions on a bare Unicorn engine with
`otw_set_parallel_cpus(1)` and a 5-second engine timeout, so a regression
fails instead of hanging:

- `cpu_arm64::tests::a_64_bit_exclusive_store_on_parallel_cpus_completes`:
  the `ldaxr`/`add`/`stlxr`/`cbnz` loop above must reach its end, with the
  value incremented and `stlxr`'s status 0;
- `cpu::tests::locked_64_bit_instructions_on_parallel_cpus_complete`: a
  64-bit `lock cmpxchg` and `lock xadd` must complete with the right
  values.

On the Windows runner, with the `#define` taken out again, the ARM64 test
fails after its 5 seconds:

```
assertion `left == right` failed: the exclusive store never completed
  left: 4104      (0x1008: the stlxr)
 right: 4112      (0x1010: the end)
```

and with it, it passes. The x86 test passed both ways; it stays, as a
guard for the 64-bit x86 helpers that the `#define` now turns on there
too. `tests/toolchain_fetch.rs` checks `otw_unzip` with a zip it writes
itself (with whatever the host has and, on Unix, with a `PATH` that holds
only Python), and starts four `ensure_llvm_mingw` at once on a `file://`
archive: exactly one of them may print `==> fetching`, and all four must
find the same complete toolchain, with no lock or unpacking folder left.

## What it teaches

- A missing feature flag in an emulator is not always a slow path. Here it
  was a request for a mechanism (the exclusive step) that the embedding
  had cut out, and the result was an endless loop with no error.
- A vendored library's per-compiler configuration is a second source of
  truth. `configure` and `msvc/config-host.h` described the same build and
  disagreed on one line.
- Shared caches need the same care as shared memory. Two builds
  installing one toolchain is a race like any other; Linux's file
  semantics hid it and Windows' showed it.
- Build-script change detection is part of the fix. A fix that a cached
  build does not pick up is not yet a fix in CI.
