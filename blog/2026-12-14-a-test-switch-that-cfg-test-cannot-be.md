---
title: "A test switch that cfg(test) cannot be: moving OTW's Win32 core into a crate of its own"
date: 2026-12-14
issue: [405, 399]
tags: [build, testing, performance, concurrency]
description: "OTW's Win32 core (157k lines) left the otw-vm crate and compiled the first time, but ten places that cfg(test) switched to per-thread state stopped switching for the tests above it, and a Cargo feature could not replace them without changing the shipped runner. A run-time switch, set by a constructor before main, did. A Direct3D edit went from a 1m 49s, 7.2 GB rebuild to 28 seconds."
---

OTW is an operating system that runs Windows programs: its own kernel,
its own Win32 DLLs, and a headless runner that runs the same code on a
Linux or macOS host for tests. It is being split from one big Rust crate
into a workspace ([docs/crate-split.md](../docs/crate-split.md)). Steps 3
and 4 moved the bottom layers out (the first two
crates, the kernel and file
systems). Step 5 (#405)
moves the middle: the **Win32 core**, the DLLs every program loads
(NTDLL, KERNEL32, USER32, GDI32, the C runtimes, COM's plumbing) and the
dispatch from a system call to the function that serves it. The DLL
families around it (Direct3D, DirectWrite, GDI+, sound, MSI, the network,
...) stay in `otw-vm` for now and register with the core.

```mermaid
flowchart BT
  low["otw-platform, otw-kernel, otw-fs, otw-shader"]
  core["otw-win32-core 157k<br/>win32::{user, gdi, kernel32, nt, ...}"]
  vm["otw-vm<br/>win32::{d3d11, dwrite, msi, ...} (the leaves, 116k)<br/>vm, session, shell<br/>pub use otw_win32_core::win32::*"]
  bm["otw-baremetal (otw-kernel.efi)"]
  core --> low
  vm --> core
  bm --> vm
```

The core compiled the first time: the previous step (#403) had removed
the last reference from it to a leaf. `otw-vm`'s `win32` module became a
glob re-export of the core's plus the leaves' `pub mod` lines, so a leaf's
`crate::win32::gdi::...` still resolves, and so does every
`otw_vm::win32::...` path of the bare-metal kernel and the tests. What
broke was smaller, and one part of it was not a compile error at all.

## What the compiler found

A Rust module sees its parent's private items. The leaves under `nt6`
(WinHTTP, WinINet's, IP Helper, WinTrust) called `super::read_text`,
`super::alloc`, `super::fail`: private helpers of `nt6/mod.rs`, which a
glob re-export across a crate line does not carry. Those and a handful of
`pub(crate)` items became `pub`. One of them, `nt::fill_random`, is
called only by WinINet's TLS code *on bare metal*: the host build never
compiled the call, and only the UEFI kernel build reported it.

Test helpers behind `#[cfg(test)]` vanished for the tests above, as in
step 4, and got the same fix: `#[cfg(any(test, feature = "testing"))]`,
with `otw-vm` turning `testing` on in its `[dev-dependencies]`.

## The part that was not an error

After that, `otw-vm`'s 1,229 unit tests built, and dozens of them
failed: the shell's account and firewall pages, the VC++ runtime lookup,
the sound tests, WinINet's HTTPS test. None had changed.

They had depended on a behaviour of the core that `cfg(test)` switched.
Unit tests run side by side on many threads, and some state of a running
OTW is process-wide: the drive C: folder, the display adapter, the
logged-on session, the prompts a shell shows, the wallpaper, Explorer's
request queue. Ten places in the core held two versions of it:

```rust
#[cfg(not(test))]
static ADAPTER: Mutex<Slot> = Mutex::new(Slot::new());
#[cfg(test)]
std::thread_local! {
    // Each test thread its own adapter (tests run side by side).
    static ADAPTER: RefCell<Slot> = const { RefCell::new(Slot::new()) };
}
```

While the core was a module of `otw-vm`, `cfg(test)` was on for every
unit test of the crate: the shell's tests each had their own drive C:
and their own logged-on user. Now `cfg(test)` is on only while the core's
*own* tests are built. For `otw-vm`'s tests the core is an ordinary
dependency, built with the process-wide versions, and dozens of tests shared
one drive, one session and one adapter.

The obvious fix is the `testing` feature again: compile the per-thread
version when it is on. It would have compiled and passed the unit
tests, and changed the product under test. With Cargo's feature resolver,
a dev-dependency's features are left out of an ordinary build, but `cargo
test` *is* the build that needs the dev-dependencies, and it builds every
target of the run with them: the `otw-vm` runner binary included, which
the integration tests start to run real installers and Firefox. A feature
would have given that runner one display adapter per thread, and the
real-program tests would have tested something OTW never ships.

```mermaid
sequenceDiagram
  participant cargo as cargo test
  participant core as otw-win32-core (lib)
  participant unit as otw-vm unit tests
  participant bin as otw-vm runner (binary)
  participant it as tests/firefox_start.rs
  cargo->>core: build with feature "testing" (a dev-dependency's)
  cargo->>unit: link core
  cargo->>bin: link the same core build
  it->>bin: start Firefox in the runner
  Note over bin: a compile-time switch here would<br/>give each thread its own adapter
```

So the switch had to be made at run time. Both versions are compiled
with the `testing` feature, and a flag chooses:

```rust
fn with_slot<R>(f: impl FnOnce(&mut Slot) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_ADAPTER.with(|slot| f(&mut slot.borrow_mut()));
    }
    f(&mut ADAPTER.lock().unwrap())
}
```

`unit_tests()` is `cfg!(test) || ON.load()`: always true in the core's
own tests, false in the runner, and turned on by `otw-vm`'s unit tests.
They have no `main` of their own to do it in (libtest's harness starts
each test on a thread), so `otw-vm` puts a function pointer in the
binary's constructor section, which the loader calls before `main`:

```rust
#[cfg(test)]
#[used]
#[cfg_attr(target_vendor = "apple", link_section = "__DATA,__mod_init_func")]
#[cfg_attr(windows, link_section = ".CRT$XCU")]
#[cfg_attr(all(not(target_vendor = "apple"), not(windows)), link_section = ".init_array")]
static UNIT_TESTS: extern "C" fn() = {
    extern "C" fn start() {
        otw_win32_core::testing::enable();
        leaves::register();
    }
    start
};
```

(Correction, #417: the first version of this post, and of the code,
had only the two lines for macOS and everything else. On Windows a
section named `.init_array` is linked as plain data and nothing calls
it, so the Windows test binaries silently started with no leaves and
the per-test state off, and about a hundred tests failed there. The C
runtime of a Windows program (MSVC's and MinGW's) calls the pointers in
`.CRT$XCU` before `main`; OTW's crates now share one macro,
`before_unit_tests!`, that picks the section per target, refuses to
compile for a target it knows none for, and adds a test that fails when
the constructor did not run.)

The same constructor solves a second loss: the core's registry used to
register the leaves on first use in tests (`#[cfg(test)]
crate::leaves::register()`), and the core can no longer name them.

## Tests that asked a leaf

The core's own tests run with no leaves registered, and 11 of its 1,590
failed: they asked something only a leaf answers. `stdcall` argument
counts listed two COMCTL32 functions; 32-bit Firefox's import audit
listed CRYPT32's `CertOpenStore`; a metafile test drew with `DrawIcon`,
which COMCTL32 serves; the 64-bit subclass test called
`SetWindowSubclass`. The core cannot depend on the leaves (a
dev-dependency on a crate that depends on you builds a second copy of
you, and the two copies' types do not match), so those parts moved to
`otw-vm`'s `leaves::tests`, beside the list that registers the leaves.

One failure was older than the split: two tests of file associations
both made a drive folder named `assoc-url-<pid>`. In the 2,800-test
binary they rarely overlapped; in the core's 1,580-test binary they ran
at once on mini2 every time, and one test's cleanup removed the other's
registry.

## Measured

Same host and method as steps 3 and 4 (mini2, `scripts/cargo.sh test
--no-run`, all test binaries; memory is the largest single process):

| | before | after |
|---|---|---|
| clean, dependencies included | 7m 38s, 10.7 GB | **5m 13s, 7.9 GB** |
| a Direct3D 11 file edited | 1m 49s, 7.2 GB | **28 s, 1.8 GB** |
| a GDI file edited | 2m 06s, 6.9 GB | 1m 47s, 5.7 GB |
| a GDI file touched | 31 s, 4.0 GB | 21 s, 2.8 GB |

```mermaid
xychart-beta
  title "Rebuild after editing one Direct3D 11 file (seconds)"
  x-axis ["before", "after"]
  y-axis "seconds" 0 --> 120
  bar [109, 28]
```

For the first time in this split the clean build moved too: the largest
crate went from 300k lines to 157k, and rustc's time and memory grow
faster than one crate's lines. A leaf's edit no longer recompiles the
core. A core edit still recompiles all the leaves, which are one crate
until the next step gives each family its own.

## What it teaches

- `cfg(test)` is a switch per crate. Behaviour that tests change through
  it (per-thread state for parallel tests) stops for the crates above
  once the code moves, without a compile error: the tests that relied on
  it fail with wrong answers.
- A Cargo feature is not a test-only switch: `cargo test` builds the
  shipped binaries with the dev-dependencies' features too. For anything
  that changes behaviour, compile it in behind the feature and choose at
  run time.
- A test binary can run code before its first test: a function pointer
  in `.init_array` (`__mod_init_func` on macOS, `.CRT$XCU` on Windows),
  marked `#[used]`. The section is a convention of each platform's
  startup code, not of the linker: put it in the wrong one and nothing
  fails at build time, so give the constructor a test that checks it ran.
