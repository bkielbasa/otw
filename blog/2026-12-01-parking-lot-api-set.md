---
title: "\"parking_lot requires either NT Keyed Events or WaitOnAddress\": a Rust crash that waited for a contended lock"
date: 2026-12-01
issue: [92]
tags: [firefox, kernel32, ntdll, concurrency, pe-loader]
description: "Firefox died in Rust's parking_lot only on a drive where it had run before. The lookups parking_lot makes had always failed: GetModuleHandle did not know API set names and ntdll had no keyed events. They just had not run yet."
---

Firefox is part C++, part Rust, and much of the Rust uses the
`parking_lot` crate for its mutexes, read-write locks and condition
variables. On Windows `parking_lot` needs a way to put a thread to sleep
and wake it again, and it finds one at run time, from the operating system.
On OTW it found none, and stopped Firefox.

## The symptom

On bare metal (QEMU, a kernel built without profiling), Firefox's parent
process crashed three launches in a row, about 6.5 s after it started,
with 72 threads running. OTW's exception tracer showed a breakpoint in
`xul.dll`, and the registers pointed at two strings:

```
OTW kernel: breakpoint at 0x17584550 (0x1c941480)
[eh] rsi -> "/builds/worker/checkouts/gecko/third_party/rust/parking_lot_core/src/thread_parker/windows/mod.r"
[eh] r8 -> "parking_lot requires either NT Keyed Events (WinXP+) or WaitOnAddress/WakeByAddress (Win8+)"
OTW kernel: firefox.exe exited with 2147483651
```

`0x80000003` is `STATUS_BREAKPOINT`: Rust's `panic!` under `panic=abort`
ends in an `int3`. The odd part was when it happened. The same Firefox
folder on a fresh drive C: started normally, and so did a kernel built
with profiling. Only a drive where Firefox had run before (so its
profile existed) crashed. That looks like a timing bug, but it was not
one.

## What parking_lot asks for

`parking_lot_core` keeps one global "thread parker backend", made the
first time any thread has to park, that is the first time a lock is
contended. To make it, it tries two things in order:

```rust
// WaitAddress::create
let synch = GetModuleHandleA(b"api-ms-win-core-synch-l1-2-0.dll\0".as_ptr());
let wait = GetProcAddress(synch, b"WaitOnAddress\0".as_ptr())?;
let wake = GetProcAddress(synch, b"WakeByAddressSingle\0".as_ptr())?;

// KeyedEvent::create
let ntdll = GetModuleHandleA(b"ntdll.dll\0".as_ptr());
let create = GetProcAddress(ntdll, b"NtCreateKeyedEvent\0".as_ptr())?;
let release = GetProcAddress(ntdll, b"NtReleaseKeyedEvent\0".as_ptr())?;
let wait = GetProcAddress(ntdll, b"NtWaitForKeyedEvent\0".as_ptr())?;
```

If both fail it panics with the message above.

```mermaid
sequenceDiagram
    participant T as Rust thread (xul.dll)
    participant PL as parking_lot_core
    participant K as OTW KERNEL32 / ntdll
    T->>PL: lock() finds the mutex held: park
    PL->>PL: first park in the process: make the backend
    PL->>K: GetModuleHandleA("api-ms-win-core-synch-l1-2-0.dll")
    K-->>PL: NULL (before: API set names unknown)
    PL->>K: GetModuleHandleA("ntdll.dll")
    K-->>PL: ntdll's handle
    PL->>K: GetProcAddress(ntdll, "NtCreateKeyedEvent")
    K-->>PL: NULL (before: no keyed events)
    PL->>T: panic! (int3, STATUS_BREAKPOINT)
```

Both lookups failed in OTW every time.

- **API set names.** `api-ms-win-core-synch-l1-2-0.dll` is not a file.
  It is an API set, a contract name that Windows resolves to the DLL that
  implements it (`KERNELBASE.dll` on Windows 8 and later). OTW already
  handled API sets in `LoadLibrary` and in import tables, where
  `api_set_host` maps every set to the DLL that hosts it in OTW. But
  `GetModuleHandleA` only looked for loaded modules by name, and then for
  OTW's built-in DLLs by name. No module is called
  `api-ms-win-core-synch-l1-2-0`, so it returned NULL with
  `ERROR_MOD_NOT_FOUND`. On Windows the same call returns KERNELBASE's
  handle, because API set resolution runs there too.
- **Keyed events.** OTW's ntdll had no `NtCreateKeyedEvent` at all.

So "intermittent" only meant that Firefox did not always reach the
lookup. A run that never had a contended `parking_lot` lock never made
the backend and never noticed. A profile that already existed meant more
work at start (session restore, more Rust components starting together),
so somewhere among 72 threads two of them met on a lock. A profiling
kernel changes the timing enough that they did not.

The headless runner shows the same thing from the other side: a 240 s
run of the same Firefox there never asked GetProcAddress for a keyed
event function at all. With no contended lock, nothing looked.

## The fix

Both paths now work, so neither depends on the other.

**GetModuleHandle knows API sets.** When no module and no built-in DLL
has the requested name, an `api-ms-win-*` name (or `KERNELBASE`) is
mapped to its host the same way `LoadLibrary` does, and the host's
handle comes back. For the synch set that is KERNEL32, whose
`GetProcAddress` already served `WaitOnAddress` (natively, as a short
inline compare with a system call only when the thread must sleep) and
`WakeByAddressSingle`/`All`. Unknown `ext-ms-win-*` sets still return
NULL, as they do on Windows when nothing implements them.

**NT keyed events exist.** A keyed event is a rendezvous object: a
thread calls `NtWaitForKeyedEvent(handle, key, ...)` and sleeps until
another thread calls `NtReleaseKeyedEvent(handle, key, ...)` with the
same key. Any pointer-sized value can be the key; `parking_lot` uses the
address of the parked thread's state word. On Windows a release also
blocks until a waiter arrives. OTW's version keeps a release that finds
nobody waiting, counted per (event, key), and the next wait on that key
takes it at once:

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Kept: Release(key), no waiter
    Kept --> Idle: Wait(key) takes it, returns at once
    Idle --> Sleeping: Wait(key), nothing kept
    Sleeping --> Idle: Release(key) wakes it
    Sleeping --> Idle: timeout (STATUS_TIMEOUT)
```

The waiting thread sees exactly what it would see on Windows. The
releasing thread never blocks, which suits `parking_lot`: it releases a
key only after it has seen the parked state, that is when the other
thread is asleep or about to be. Even its timeout path matches. A
`park_until` that times out but finds its state already set to
"unparked" waits once more to take the release that is on its way, and
here that release is already counted. A sleeping thread uses the
subsystem's ordinary wake-up machinery (the same as `WaitOnAddress` and
condition variables), keyed on the low 32 bits of the key. The full
64-bit key decides which wait takes which release, so two keys that
share a wake-up slot only cause a harmless second look.

On bare metal (QEMU, the same kind of kernel) Firefox then started four
times on one drive C: with its profile kept: three times in one boot and
once more after a shutdown and a fresh boot. Its window came up each time,
and nothing in the serial log came from `parking_lot`.

## Pinning it down

The unit tests make the lookups the way `parking_lot` makes them,
through `GetModuleHandleA` and `GetProcAddress` in a 64-bit process:
the API set gives KERNEL32's handle, `WaitOnAddress` and
`WakeByAddress*` are found there, and the three keyed event functions
are found in ntdll. They make the same calls as several threads and get
the same answers, since the result depends on nothing a thread has. The
keyed event tests cover a release kept for its key and taken once, keys
that differ only above bit 32, bad handles (`STATUS_INVALID_HANDLE`)
and Windows' own null-handle event, and a waiting thread that comes off
the CPU and gets past its wait once its key is released.

## What it teaches

- A crash that appears "only sometimes" can be a lookup that always
  fails, done lazily. `parking_lot` resolves its backend on the first
  contended lock, so the bug shows up only when a lock is contended.
  Reading what the failing code asks for, rather than timing the runs,
  found it.
- API set names are module names too. Any function that takes a module
  name (`LoadLibrary`, `GetModuleHandle`, import tables, delay-load
  helpers) has to resolve them the same way, or programs that use one
  path and not another fail in odd places.
