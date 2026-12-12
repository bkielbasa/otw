---
title: "A trace switch that allocates on Windows only: why GetTickCount made 4 heap allocations on one CI host"
date: 2026-12-12
issue: [397, 390]
tags: [testing, performance, memory, debugging, build]
description: "A test that pins how many heap allocations one API call's dispatch makes passed on Linux and macOS and failed on the Windows CI runner. Each check of a trace switch such as OTW_TRACE_X64 read an environment variable, and on Windows the standard library puts the variable's name on the heap before it asks."
---

OTW runs Windows programs by implementing the Win32 API itself. Every call a
program makes goes through a dispatch: find the function by its DLL and
name, convert the arguments, run it. In #390 we found that this dispatch
made about ten heap allocations a call, and on OTW's bare-metal kernel
every allocation takes the heap's one lock. After the fix, a unit test
pins it: the second call of `GetTickCount` (the first may set things up)
may make at most one allocation, and that one belongs to the test's fake
memory, not to the dispatch.

```rust
let (outcome, made) = TestHeap::counted(|| SystemCalls::call(&ctx, &mut memory, dll, &import, &args, 0));
assert!(made <= most, "{name}: {made} allocations");
```

`TestHeap` is the test binary's global allocator. It counts every
allocation per thread, so tests running side by side don't affect each
other's counts.

## The symptom

The test passed on Linux and both macOS runners. On the Windows x86_64 CI
runner it failed every time:

```
panicked at src\win32\x64.rs:1893:13:
GetTickCount: 4 allocations
```

That is three more than on every other host, on every call. Nothing in
`GetTickCount` itself depends on the host: it reads a `std::time::Instant`
taken at boot and returns the milliseconds since then. That is a
`QueryPerformanceCounter` on Windows, with no heap involved.

## Tracking it down without a Windows machine

There is no Windows machine in the build farm, so the question had to be
answered on Linux: what does this dispatch do that could cost a heap
allocation on Windows and nothing on Linux? Reading the 64-bit dispatch
(`win32::x64::call`) turned up three candidates before the call reaches the
function:

```rust
if std::env::var_os("OTW_TRACE_HIGH").is_some() { ... }   // values above 4 GiB
...
if trace() { eprintln!("[x64] {dll}!{name} ..."); }        // OTW_TRACE_X64
...
if trace() { eprintln!("[x64]   = {value:#x}"); }          // OTW_TRACE_X64 again
```

These are debugging switches, and they are off in every normal run. Still,
each check reads the environment again, three reads a call.

The standard library implements `var_os` differently on each OS:

- **Unix** (Linux, macOS): the name is turned into a C string in a
  384-byte buffer on the stack (`run_with_cstr`), and `getenv` is called
  with it. A short name never reaches the heap.
- **Windows**: the name is converted to UTF-16 in a `Vec<u16>`
  (`to_u16s`), which is on the heap, and then passed to
  `GetEnvironmentVariableW`. This happens on every read, even when the
  variable is not set.

So that is one allocation per read on Windows and none elsewhere. Three
reads plus the test memory's own allocation makes 4, the number in the
failure.

To confirm the count on a host we could run, the library's view of
`std::env` now counts reads. Every module of OTW names its platform layer
`std` (`use crate::platform as std;`), so the platform module can put a
counting `var_os`/`var` in front of the standard library's, as it already
does for its locks (#366). A temporary backtrace in that wrapper showed
exactly three reads on Linux during the second `GetTickCount`: one of
`OTW_TRACE_HIGH` and two of `OTW_TRACE_X64`.

```mermaid
sequenceDiagram
    participant P as 64-bit program
    participant D as x64::call (dispatch)
    participant E as std::env::var_os
    participant H as heap
    participant F as GetTickCount
    P->>D: call GetTickCount
    D->>E: "OTW_TRACE_HIGH"?
    E-->>H: Windows: Vec<u16> for the name
    D->>E: "OTW_TRACE_X64"? (before)
    E-->>H: Windows: Vec<u16>
    D->>F: uptime_ms()
    F-->>D: ticks
    D->>E: "OTW_TRACE_X64"? (after)
    E-->>H: Windows: Vec<u16>
    D-->>P: ticks
    Note over E,H: Linux/macOS: the name goes into a stack buffer, no heap
```

## The fix

The switches are read once and kept, as `OTW_FAIL_API` already was (#173,
where reading it on every call showed up in profiles):

```rust
fn trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OTW_TRACE_X64").is_some())
}
```

After the fix, `GetTickCount` makes one allocation on every host. That
helps the bare-metal kernel as well. There, `var_os` looks the name up in
the kernel's configuration on each call, so a switch checked three times
per API call had a cost there too, just not one this test could see.

## Pinning it on every host

The allocation test only fails on Windows, and CI's Windows job is still
marked experimental. A second test now pins the cause itself, in a way
every host can check: after the first call, the dispatch of `GetTickCount`,
`WakeByAddressSingle`, `PeekMessageW` and `PostMessageW` reads no
environment variable at all.

```rust
let before = std::env::reads();
let outcome = SystemCalls::call(&ctx, &mut memory, dll, &import, &args, 0);
assert_eq!(std::env::reads() - before, 0, "{name}: variables read");
```

With the old code this test failed on Linux too, with three reads, so the
next per-call switch someone adds gets caught on any host and not only
on Windows.

## What it teaches

- If an allocation count differs between hosts, look at what the standard
  library does differently on each OS. Not every call in `std` costs the
  same on every OS. `env::var_os` is free of heap allocations on Unix and
  allocates on Windows.
- A debugging switch on a hot path should be read once. It is checked
  millions of times and almost never changes during a run.
- If a test fails only on a host you can't easily run, find a property you
  can measure everywhere (here, the number of environment reads) and pin
  that too.
