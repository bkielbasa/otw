---
title: "A program that must live above 4 GiB: mapping vlc-cache-gen.exe twice"
date: 2026-12-05
issue: [129]
tags: [pe-loader, memory, kernel, unicorn, debugging]
description: "VLC's plugin-cache generator is a 64-bit MinGW program with no relocations, linked at 0x1_4000_0000. OTW keeps a 64-bit process's system view in 32-bit addresses, so the program is now mapped at its base and again at that base cut to 32 bits: the same memory, two addresses, and every pointer the system truncates still lands on the right byte."
---

VLC 3.0.24's 64-bit installer ends by running `vlc-cache-gen.exe`, which
scans the plugin DLLs and writes `plugins\plugins.dat`, a cache that saves
VLC from loading every plugin at each start. On OTW the installer
finished, VLC worked, and the cache was never written. The only trace was
one line from the process launcher:

```
[process] vlc-cache-gen.exe (process 0x1008) did not load: unsupported optional-header magic 0x020b (need PE32 or a relocatable PE32+)
```

The installer's `nsExec` call saw the process fail and moved on quietly.

## The program

`vlc-cache-gen.exe` is linked by MinGW-w64. Its headers:

| field | value |
|---|---|
| Machine | 0x8664 (x64), PE32+ |
| ImageBase | `0x0000_0001_4000_0000` |
| Characteristics | 0x2F, including `IMAGE_FILE_RELOCS_STRIPPED` |
| DllCharacteristics | claims `DYNAMIC_BASE` |
| Base relocation directory | empty (no `.reloc` section) |

`0x1_4000_0000` is the default base for 64-bit executables in both MSVC
and MinGW. With relocations, a loader can put such an image anywhere and
patch its absolute pointers; without them, the image can only run where
it was linked. Most x64 code is RIP-relative, but data is not: vtables,
function-pointer tables, the C runtime's initializer lists and pointers
to string constants are all absolute 64-bit addresses in `.data` and
`.rdata`, baked in at link time.

## Why OTW had nowhere to put it

OTW runs 64-bit programs, but its Win32 layer (thousands of functions)
reads and writes guest memory through 32-bit addresses: `GuestMemory`
takes a `u32`. A 64-bit process therefore lives below 4 GiB, and a
64-bit image linked above that is *moved* low and relocated. An image that
cannot be relocated was refused.

OTW already had one answer for memory above 4 GiB. When Firefox reserves
16 GiB for a WebAssembly sandbox, or asks for its JIT code at a high
address, OTW maps the reservation there and mirrors its first 64 MiB in a
*low window whose address equals the high address cut to 32 bits*. A
pointer into the reservation that reaches a system call (for a `memcpy`,
say) arrives as its low 32 bits, and those land in the mirror: the same
physical bytes.

## Two addresses, one image

That trick fits an unrelocatable image exactly. `0x1_4000_0000` cut to 32
bits is `0x4000_0000`, so the image is mapped twice, over the same
memory:

```mermaid
flowchart LR
    subgraph VA["64-bit process, virtual addresses"]
        H["0x1_4000_0000 .. +size<br/>where the program runs<br/>(RIP, its absolute pointers)"]
        L["0x4000_0000 .. +size<br/>where OTW knows the image<br/>(HMODULE, 32-bit reads)"]
        HEAP["0x5000_0000 .. 0x6000_0000<br/>64-bit extra heap<br/>(moved from 0x4000_0000)"]
    end
    M[("one block of memory:<br/>the image's bytes")]
    H --> M
    L --> M
```

* The program starts at `0x1_4000_0000 + entry`, so `lea rax, [rip+x]`
  yields the same high addresses its data tables hold, as on Windows.
* When it passes a pointer to a string in `.rdata` to `CreateFileW`, the
  system call layer reads `0x4000_xxxx` and finds the same characters.
* The image's header keeps `ImageBase = 0x1_4000_0000`: nothing was
  relocated, so nothing is rewritten.

The decision is one function, `pe::high_alias`, and a unit test pins it
down: an x64 *program* (DLLs still need relocations), base above 4 GiB on
a 64 KiB boundary, and a low view that fits between the separate-views
window (`0x2000_0000`) and the DllMain sentinel (`0x6FFF_0000`) without
touching the larger heap. That last condition is why the 64-bit extra
heap moved from `0x4000_0000` to `0x5000_0000`: MinGW's default base cut
to 32 bits lands exactly where it used to begin.

On the two back ends the mapping is the same idea in different hardware:

* **Headless runner (Unicorn):** one `SharedMemory` block, filled with
  the laid-out image and mapped into the process's address space at both
  addresses (the address-space record replays the mappings into every
  per-thread CPU).
* **Bare metal:** the same physical frames entered in the page tables at
  both virtual addresses (`map_frames` twice), the way high reservations
  and their low windows are already mapped.

## Where 32 bits still leaked

Two places assumed code runs below 4 GiB:

1. The headless CPU loop resumed after a fault, a thread switch or a
   preemption from `EIP`, which in 64-bit Unicorn is RIP's low half. That
   would have silently moved the program into the low view mid-run. It
   now resumes from all of RIP in a 64-bit process.
2. x64 exception dispatch (`RtlLookupFunctionEntry`, the virtual unwinder)
   finds a module by comparing RIP to the bases OTW knows, all low. An
   address in the high view is now translated to the low one first,
   recognised by the image's header still naming its high base.

## Result

With `OTW_TRACE_THREADS=1`, the installer's run in `tests/vlc_setup.rs`:

```
[process] vlc-cache-gen.exe starts as process 0x1008 alongside 0x1: "C:\Program Files\VideoLAN\VLC\vlc-cache-gen.exe" C:\Program Files\VideoLAN\VLC\plugins
[process] vlc-cache-gen.exe (process 0x1008) exited with 0x0
```

and `plugins\plugins.dat` is there, 306,106 bytes. The real-program test
now checks for it.

On the bare-metal kernel (a QEMU machine with 8 CPUs and 3 GiB), the
installer was run from the Start menu's Run dialog, through the User
Account Control prompt. The kernel's serial log:

```
OTW kernel: process 0x100c starts alongside 0x1004: "C:\Program Files\VideoLAN\VLC\vlc-cache-gen.exe" C:\Program Files\VideoLAN\VLC\plugins
OTW kernel: running C:\Program Files\VideoLAN\VLC\vlc-cache-gen.exe (64-bit, 3 modules, 18144 imports) after 16 ms of loading
OTW kernel: C:\Program Files\VideoLAN\VLC\vlc-cache-gen.exe ran 1040 ms, 348609 system calls, 1 threads (at 102651 ms)
OTW kernel: vlc-3.0.24-win64.exe exited with 0
```

Read back from the disk image after shutdown with `mdir`, the plugins
folder held `PLUGIN~1 DAT 306106`, the same size as on the headless
runner. After a reboot, VLC started from its desktop icon and showed its
main window and the first-start "Privacy and Network Access Policy"
dialog.

## What it teaches

Relocations are what let a loader lie about where an image is. Without
them, the image's own idea of its address is part of its data and the
loader has to tell the truth. OTW's address-space compromise (a 64-bit
CPU, a 32-bit system view) did not need a rewrite of the system call
layer to accommodate that: it needed the truncation itself to be made
harmless, by putting a second view of the same bytes exactly where the
truncated pointers go.
