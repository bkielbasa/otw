---
title: "A GitHub Actions cache that can never fill: a job that always times out saves nothing, and path dependencies fill 10 GB with builds Cargo throws away"
date: 2026-12-14
issue: [400, 410]
tags: [build, performance, testing, memory]
description: "actions/cache saves only after a successful job, so a job that keeps running out of time never gets the cache that would speed it up. And a Rust cache that includes the workspace's own crates is gigabytes of builds Cargo discards after every checkout, enough to push other jobs' caches out of the repository's 10 GB. Add Homebrew dropping bottles for Intel Macs, and OTW's macOS jobs hit their 75-minute limit in nearly every run."
---

Two things about caching in GitHub Actions are easy to miss, and together
they can keep a slow job slow for good:

- `actions/cache` saves the cache in a post step that runs only when the
  job succeeds. A job that fails or runs out of time saves nothing. If
  the job is timing out because it has no cache, it never gets one.
- A repository gets 10 GB of caches, and GitHub evicts the least
  recently used. One job with an oversized cache can push out the caches
  of every other job. For a Rust project, most of a cached `target/` is
  often the project's own crates, which Cargo rebuilds after every fresh
  checkout anyway.

This post shows how both happened in OTW's CI, along with a third cause
outside the cache: Homebrew stopped shipping prebuilt packages for Intel
Macs.

OTW's CI runs `cargo test` on six runners: Linux, macOS and Windows, each
on x86-64 and ARM64. In December the two macOS jobs started to end the
same way in nearly every run, on `master` too: cancelled at their
`timeout-minutes: 75`. The Linux jobs took 13 to 18 minutes for the same
work, and "All checks" turned red whatever a change did. It looked like
a single cause ("macOS runners are slow"). There were three, and the
runner's speed was only part of one of them.

## What the logs showed

GitHub's job API gives every step's start and end time, so the first
step was a table of where each job spent its time:

| run (master) | job | step that ran out of time | in it for |
|---|---|---|---|
| 49253939105 | Tests (macOS x86_64) | `Packages (macOS)`: `brew install cmake ninja llvm openssl@3` | 75 min |
| 49246886886 | Tests (macOS ARM64) | `Tests`: compiling `otw-vm` | 74 min |
| 48978051680 (branch) | Tests (macOS ARM64) | `Tests`: 35 min for the lib's unit tests, then 38 more | 73 min |

The x86-64 job never reached the compiler.

## 1. Homebrew stopped shipping bottles for the Intel Mac

On 11 December the Intel job's `brew install` log changed from

```
==> Pouring llvm--22.1.8_2.sonoma.bottle.tar.gz
```

to

```
==> 12 homebrew/core formulae that would build from source
...
This is a Tier 3 configuration:
```

Homebrew had moved Intel macOS to its lowest support tier, which gets no
prebuilt bottles. `brew install llvm` now meant compiling LLVM (and
CMake, Python and OpenSSL as its dependencies) on a 4-core runner. That
took 40 to 75 minutes, and when it finished `brew link openssl@3` failed
on files the runner image had already put there.

The runner image already has most of what OTW needs. Xcode ships
libclang, which bindgen can use, and the image has `cmake`. So the step now
installs only the formulae that are missing, and never upgrades. On Intel
that is OpenSSL 3, which has a bottle for every platform:
`HOMEBREW_NO_INSTALL_UPGRADE`, `HOMEBREW_NO_AUTO_UPDATE`, and
`brew list --versions` before `brew install`. The step went from 75
minutes to 11 seconds.

## 2. The cache that never hit

The test job cached `~/.cargo/registry`, `~/.cargo/git` and `target/`
under `test-<runner>-<hash of Cargo.lock>`. On the macOS jobs it never
hit:

```
Cache not found for input keys: test-macos-15-c2e09f94..., test-macos-15-
```

There were two reasons.

**`actions/cache` saves only after a successful job.** Its post step
does nothing when the job fails or is cancelled. A job that always ran
out of time therefore never saved a cache, and the next run started
cold, ran out of time again, and saved nothing again.

**What was saved was mostly OTW's own code.** `gh cache list` showed the
caches the Linux and Windows jobs had saved:

```
6937M  test-ubuntu-24.04-9010...
4496M  test-ubuntu-24.04-arm-c2e0...
1760M  test-windows-11-arm-534a...
```

GitHub keeps 10 GB of caches per repository and evicts the least
recently used. Two Linux caches nearly filled it alone, so a macOS cache
saved by a rare successful run was gone before the next run needed it.

Almost all of those gigabytes were useless. Cargo decides whether a path
dependency (one of the workspace's own crates, or the vendored Unicorn)
is up to date by comparing file times, and a fresh checkout gives every
source file the time of the checkout, which is later than the restored
build. So every job rebuilt `otw-vm`, the four crates under `crates/`
and Unicorn's CMake build, whatever the cache held. Even in a run whose
cache did hit, the log showed `Compiling unicorn-engine-sys` and
`Compiling otw-vm`. The cache was carrying 80 integration-test binaries
and two copies of a 300k-line crate that Cargo would never use.

```mermaid
flowchart LR
    A["job N: restore<br/>(miss)"] --> B["build deps + OTW<br/>(cold)"]
    B --> C{"job succeeds<br/>within 75 min?"}
    C -- no --> D["actions/cache saves nothing"]
    C -- yes --> E["save 2-7 GB:<br/>deps + OTW's own crates"]
    E --> F["10 GB repository limit:<br/>LRU evicts other caches"]
    D --> G["job N+1: restore (miss)"]
    F --> G
    G --> B
```

The fix has three parts. Restore and save are now separate steps
(`actions/cache/restore` and `actions/cache/save` with `if: always()`),
so a failed or timed-out job still saves its dependencies. Before the
save, `cargo clean -p otw-vm -p unicorn-engine-sys` plus a `-p` for each
crate under `crates/` removes what would be rebuilt anyway. The key also includes a hash of `rustc -vV`, because a new
stable compiler rebuilds every dependency, and an old key that still
matched Cargo.lock would keep restoring the old compiler's build without
ever saving a new one. Each test cache is now 82 to 88 MB instead of
1.7 to 6.9 GB, and all twelve CI caches fit in about 1.3 GB.

## 3. The compiler itself, in 7 GB

With the packages and the cache fixed, the ARM64 Mac still compiled for
over an hour on 12 December. The `macos-15` runner has 3 cores and 7 GB
of memory. A memory sampler added to the job (`vm.swapusage`,
`memory_pressure` and the largest processes, every two minutes) showed
up to 680 MB of swap in use during the build, with free memory between
35 and 60 per cent. `cargo test` builds the `otw-vm` lib twice: once with
`cfg(test)` for its own 2,800 unit tests, and once without, for the 80
integration tests. With line tables on
(`[profile.test] debug = "line-tables-only"`), the lib's test build alone
peaks at about 8 GB on a Linux machine.

CI never reads a backtrace (a panic message gives its file and line
without debug info), so the CI environment sets
`CARGO_PROFILE_TEST_DEBUG=0`. A developer's machine keeps the line tables.

That is not the whole difference, and the measurements cannot separate
the causes. The same days also took 54k lines out of `otw-vm` into four
crates of its own (#402, #404), which now build in parallel with each
other, and these shared runners vary from run to run. Here is what the
ARM64 Mac took to build the tests in each run:

| run | `otw-vm` | test debug info | build |
|---|---|---|---|
| 48978051680 (12 Dec) | one crate, 356k lines | none; lib tests built first, alone | 35 + 38 min (cancelled) |
| 49253939105 (master, 14 Dec) | two crates split out (#402) | line tables | 36.6 min |
| 49275160749 (ci-400) | four crates split out (#404) | none | 22.3 min |
| 49284251069 (ci-400) | four crates split out (#404) | none | 20.6 min |

The Intel Mac has 4 cores and 15 GB, but it is the slowest compiler of
the six. Run as one job it built the tests in 39 minutes and needed 50
in all. Built separately, the lib's unit tests take 23 to 26 minutes and
everything else 8 to 13. So on Intel the matrix has two entries, `part:
lib` (`cargo test --lib`) and `part: rest` (`cargo test --bins --test
'*'`, then `--doc`), and they run side by side. The ARM64 Mac stays a
single job of 26 to 28 minutes. Splitting it too would make six macOS
jobs per run, and GitHub runs only five macOS jobs at a time for the
account, so the sixth would wait in the queue for one of the others.

```mermaid
gantt
    dateFormat mm
    axisFormat %M min
    section before (master)
    x86_64 brew install (cancelled)  :crit, 00, 75m
    ARM64 build (cancelled)          :crit, 00, 75m
    section after (run 49284251069)
    ARM64, one job                   :done, 00, 26m
    x86_64 unit tests                :done, 00, 31m
    x86_64 integration tests         :done, 05, 22m
```

## The numbers

| | before (master, 11-14 Dec) | after (ci-400) |
|---|---|---|
| macOS ARM64 | cancelled at 75 min in most runs; the passing ones 42-67 min | 25.6 min (one job); 27.4 min with a warm cache |
| macOS x86_64 | cancelled at 75 min (in `brew install`) | 31.2 min (unit) and 22.1 min (integration), side by side |
| `Packages (macOS)`, x86_64 | 40-75 min | 11-20 s |
| test cache per runner | 1.7-6.9 GB, evicted | 82-88 MB |
| whole run | over 75 min, red | 31 min |

With the jobs now finishing, the Intel Mac reaches a test that had
been failing there all along. `a_timeout_ends_endless_chained_blocks`
expects Unicorn's 2 ms timeout to stop the CPU, but on Intel macOS the
test's 2-second rescue thread stops it instead (#410). Master's Intel job
failed the same test on 11 December, in the few runs that got that far.

## What it teaches

- A job that never succeeds never fills an `actions/cache` cache. If the
  cache is what is supposed to make the job succeed, save it with
  `if: always()`.
- Cache only what the build can reuse. With Cargo that means
  dependencies from a registry or git. A fresh checkout makes every path
  dependency out of date, so caching its artifacts costs space and
  restore time and saves nothing. In a repository with several large
  caches, it also gets the other jobs' caches evicted.
- A job's step times show where the time goes before any guessing
  starts: here, an hour of `brew install` that no compiler setting
  would have changed.
