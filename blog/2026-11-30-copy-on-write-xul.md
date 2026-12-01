---
title: "Eight copies of xul.dll: how a 3 GiB machine panicked, and copy-on-write pages fixed it"
date: 2026-11-30
issue: [77]
tags: [memory, kernel, pe-loader, firefox]
description: "How eight Firefox processes loading a 180 MB xul.dll panicked a 3 GiB kernel, and how shared copy-on-write pages fixed it, as section-backed images do on Windows."
---

OTW is an operating system written in Rust that boots on bare metal and runs
unmodified Windows programs natively, by reimplementing the Win32 API. Its
heaviest guest is 64-bit Firefox, and Firefox is a good stress test for a
kernel's memory management: one `xul.dll` of about 180 MB, and, with its
sandbox on, around eight processes that all load it.

This post is about the day that combination stopped the whole machine.

## The symptom

On bare metal in QEMU with 3 GiB of RAM and 8 CPUs, starting Firefox (once
right after its installer's "Launch Firefox now", once from the desktop
shortcut on a fresh boot) killed the kernel, not the program:

```
OTW kernel: running C:\Program Files\Firefox Test\crashreporter.exe (64-bit, 2 modules, 17264 imports) after 166 ms of loading
OTW kernel: stopped: panicked at .../library/alloc/src/alloc.rs:699:9:
memory allocation of 180561024 bytes failed
```

180,561,024 bytes is the size of Firefox 161's `xul.dll` file. The same disk
image started Firefox and browsed fine with 6 GiB.

## Copy number one: the file

OTW's module loader (`module::read_dll`) kept big DLLs in a cache of up to
1 GiB, so a second process loading `xul.dll` would not read it from disk
again. But each process was handed a full copy of the cached bytes
(`bytes.as_ref().clone()`). So every Firefox process asked the kernel heap
for another contiguous 180 MB, at once, and a failed Rust allocation in the
kernel is a panic.

The first fix (commit d55f643) removed the copies:

- `PeImage` keeps the file's bytes in an `Arc`, and the cache hands out the
  same bytes instead of a clone (and no longer makes one more copy when it
  stores them).
- `LoadLibrary` maps an image into the process **4 MiB at a time**
  (`loader::map_image_into`), applying base relocations per window, with a
  relocation that straddles two windows applied to both. The kernel never
  holds the whole laid-out image.
- A write that cannot be done fails the load with
  `ERROR_NOT_ENOUGH_MEMORY` instead of panicking.

The windowing mattered on its own: the first 3 GiB run after removing the
file copy still panicked, this time with
`memory allocation of 181227520 bytes failed`, which is `xul.dll`'s
`SizeOfImage`. The loader had been laying out the whole image in one buffer
before copying it into the process.

## Copy number two: every process's private image

With those fixes the next 3 GiB run got further: the browser and six
content and utility processes came up, and then, as the seventh content
process started:

```
memory allocation of 50417953 bytes failed
```

50,417,953 bytes is the size of `omni.ja`, the archive Firefox maps for its
resources. The diagnosis in the issue: each Firefox process still had its
own private pages of `xul.dll`'s 181 MB image, and each read `omni.ja` whole
into the kernel when it mapped it. Firefox 161 with its sandbox runs about
eight processes, so that was more than 1.5 GB of duplicated image and file
memory, on a 3 GiB machine.

Windows does not pay this cost because image pages are backed by the section
object and shared between processes until someone writes to them. OTW needed
the same thing.

```mermaid
flowchart TB
    subgraph BEFORE["Before: every process has its own pages"]
        direction LR
        P1["firefox.exe (browser)"] --> I1["xul.dll image, 181 MB<br/>omni.ja, 50 MB"]
        P2["content process"] --> I2["xul.dll image, 181 MB<br/>omni.ja, 50 MB"]
        P3["... about eight processes"] --> I3["xul.dll image, 181 MB<br/>omni.ja, 50 MB"]
    end
    subgraph AFTER["After 90cd88b: one set of frames, mapped copy-on-write"]
        direction LR
        Q1["firefox.exe (browser)"] --> S["SharedPages<br/>xul.dll laid out and relocated once<br/>per file and base address;<br/>omni.ja view read once"]
        Q2["content process"] --> S
        Q3["... about eight processes"] --> S
        Q2 -. "after its first write" .-> C["the written page:<br/>a private copy"]
    end
    BEFORE ~~~ AFTER
```

## The fix: shared pages, copy-on-write

Commit 90cd88b introduced `SharedPages`:

- A big DLL (1 MiB and up) is laid out and relocated **once per file and
  base address**, into pages allocated one by one (no large contiguous
  block). Every process that loads it at that base maps those pages.
- A file view of 1 MiB and up is shared the same way, keyed by path, size,
  time, offset and length. Its contents are read a megabyte at a time, and a
  view that cannot be filled fails with `ERROR_NOT_ENOUGH_MEMORY`.
- On bare metal those pages are mapped read-only with a software PTE bit,
  `COPY_ON_WRITE` (bit 10, one of the bits x86 leaves to the OS):

```rust
/// Ours: a frame shared copy-on-write (a DLL's image, a read-only view of
/// a file, which every process maps): mapped read-only, and the first
/// write to it, by the program or by the kernel for it, gives the process
/// a copy of its own.
pub const COPY_ON_WRITE: u64 = 1 << 10;

pub fn copy_on_write_entry(physical: u64) -> u64 {
    physical | PRESENT | USER | SHARED | COPY_ON_WRITE
}

pub fn copied_entry(old: u64, physical: u64) -> u64 {
    physical | PRESENT | WRITABLE | USER | (old & NO_EXECUTE)
}
```

A write fault on such a page copies it into a frame the process owns,
writable and exactly as executable as it was (the `NO_EXECUTE` bit carries
over).

```mermaid
stateDiagram-v2
    direction LR
    Shared: Shared frame, PTE read-only<br/>PRESENT, USER, SHARED, COPY_ON_WRITE
    Own: Private frame, PTE writable<br/>PRESENT, WRITABLE, USER (+ old NO_EXECUTE)
    [*] --> Shared: process maps a big DLL or file view
    Shared --> Shared: reads, by any process
    Shared --> Own: program writes, page fault
    Shared --> Own: kernel writes for it, the write checks the bit
    Own --> Own: further reads and writes
```

The detail that is easy to miss is the second writer: **the kernel
writing into a process on its behalf**. `WriteProcessMemory`, a system call
filling an output buffer, or a compare-exchange done by the kernel do not
take a page fault the way user-mode code does, so `AddressSpace::write` and
the kernel's compare-exchange check the bit and copy the page first.
Otherwise the kernel would scribble on a page every other process shares.

The shared frames are freed once no process maps them (the existing `SHARED`
bit already meant "a frame owned elsewhere, not freed when unmapped"). The
headless Unicorn test runner keeps private copies; only the bare-metal kernel
shares.

## The result

The three panics on the way, and what each fix moved on to:

```mermaid
flowchart LR
    A["panic: 180,561,024 bytes<br/>xul.dll's file size"] -- "d55f643: one cached copy, Arc" --> B["panic: 181,227,520 bytes<br/>xul.dll's SizeOfImage"]
    B -- "d55f643: map 4 MiB at a time" --> C["panic: 50,417,953 bytes<br/>omni.ja, at the 7th content process"]
    C -- "90cd88b: SharedPages, copy-on-write" --> D["no panic at 3 GiB<br/>sandbox level 9"]
```


At 3 GiB, Firefox started from the Start menu on a fresh profile, opened a
local page and showed Content Process Sandbox Level 9 in `about:support`;
closed and started again on the same profile, it did the same. No kernel
panic, where before it had panicked first at 181 MB and then at 50 MB.
Unit tests pin the pieces: `loader::window_tests::*`,
`module::tests::big_dlls_are_read_once_while_unchanged`, and a test of the
PTE helpers
(`a_shared_page_is_read_only_until_written_then_the_processs_own`).

## What it teaches

- **A kernel allocation must be allowed to fail.** The bug report's first
  "done when" item was not "use less memory" but "a failed allocation for a
  program's DLL fails that program's load, never panics the kernel". In a
  `no_std` Rust kernel the default `Vec` and `clone` paths panic on OOM; any
  allocation whose size a program controls needs a fallible path.
- **Fixing the first copy exposes the next one.** Each round of this issue
  ended with a different number in the panic message: the file size, then
  `SizeOfImage`, then `omni.ja`. Reading those numbers carefully is what
  told which copy was next.
- **Section-backed sharing is not an optimisation on Windows, it is an
  assumption.** Multi-process programs like Firefox and Chromium are sized
  for a system where a 180 MB DLL costs its physical memory once.
