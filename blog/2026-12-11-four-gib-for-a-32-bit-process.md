---
title: "Four GiB for a 32-bit process: why a 1 GiB reservation needed KERNEL32 to move"
date: 2026-12-11
issue: [250]
tags: [kernel, memory, firefox, emulation]
description: "On 64-bit Windows, a 32-bit program marked large address aware gets the whole 4 GiB. OTW gave it 3 GiB, and Windows 95's addresses for its system DLLs split the upper half so that 32-bit Firefox's 1 GiB reservation found no room anywhere."
---

OTW runs unmodified Windows programs on its own kernel. Every 32-bit
Firefox process logged two failed reservations:

- mozglue: `VirtualAlloc(0xF0DE0000, 64 KiB, MEM_RESERVE)` failed with
  ERROR_INVALID_ADDRESS (487);
- xul: `VirtualAlloc(NULL, 0x40000000, MEM_RESERVE)` failed. On bare
  metal the log said `no room for 0x40000000 bytes`.

Firefox falls back in both cases, but other programs might not.

## What Windows gives

A 32-bit program whose file header has `IMAGE_FILE_LARGE_ADDRESS_AWARE`
(0x20) runs under WOW64 on 64-bit Windows with 4 GiB of user space, up to
0xFFFEFFFF. Without the flag it gets 2 GiB. Firefox's `firefox.exe` has
the flag (characteristics 0x0122). OTW gave every 32-bit process at most
3 GiB: `map_exact` stopped at 0xC0000000, and on bare metal `find_free`
never looked above the thunks at 0x70000000.

## Why raising the limit was not enough

Raising the end to 4 GiB makes the 64 KiB at 0xF0DE0000 possible. The
1 GiB reservation still has nowhere to go. OTW keeps its 32-bit system
DLLs at Windows 95's addresses. KERNEL32's image is at 0xBFF70000, Windows
95's own address, which some old programs check for. KERNELBASE's image
is at 0xBE380000, and the handles of the DLLs that OTW implements itself
(USER32 at 0xBFF60000, GDI32 at 0xBFF30000 and about 40 more) lie in
between. NTDLL sits at 0xFFF00000. That leaves these holes in the upper
half:

```
0x8000_0000 ┌──────────────────────┐
            │ free: 0x3E38_0000    │  < 1 GiB
0xBE38_0000 ├──────────────────────┤ KERNELBASE, then the system DLLs' handles
0xBFF7_0000 │ KERNEL32             │
0xBFF8_0000 ├──────────────────────┤
            │ free: 0x3FF8_0000    │  < 1 GiB, by half a MiB
0xFFF0_0000 ├──────────────────────┤ NTDLL
0xFFFF_0000 └──────────────────────┘ end of a WOW64 process's space
```

Each hole falls short of 0x40000000. The lower one misses by about 29 MiB,
and the upper one by half a MiB.

## The fix: move the whole span, for these processes only

Windows 95 programs keep the old addresses. They are never large address
aware, so nothing changes for them. For a large-address-aware process, the
whole 32 MiB span 0xBE000000–0xC0000000 moves down to 0x78000000, below
2 GiB. That span holds KERNELBASE's image, the synthetic DLL handles and
KERNEL32's image. The mapping is `memory::system_handle32`, and
`system_handle32_of` reverses it:

```mermaid
flowchart LR
    A["GetModuleHandle(&quot;user32&quot;)"] --> B["system_module: 0xBFF60000<br/>(Windows 95's)"]
    B -->|large address aware| C["system_handle32: 0x79F60000"]
    B -->|otherwise| D[0xBFF60000]
    E["GetProcAddress(0x79F60000, ...)"] --> F["system_handle32_of: 0xBFF60000"] --> G[USER32.dll]
```

The places that must agree on the new addresses are:

- the runner that maps the KERNEL32 and KERNELBASE headers (Unicorn and
  bare metal);
- the export table written at KERNEL32's handle;
- `GetModuleHandle` / `LoadLibrary` (`process_module_handle`);
- the reverse lookups used by `GetProcAddress` (`process_module_name`).

After the move, 0x80000000–0xFFF00000 is one hole of almost 2 GiB.

The search order follows Windows' bottom-up allocation. Memory goes below
the thunks first, as before. A large-address-aware process then gets
from `LARGE_ADDRESS_START` (2 GiB) up to `user_end`, which is 0xFFFF0000.
Both runners share `memory::first_free32`. `GetSystemInfo` and
`NtQuerySystemInformation(SystemBasicInformation)` now report
0xFFFEFFFF as the highest user address for these processes, as WOW64
does.

## The tests

- `PeImage::large_address_aware` reads the flag: Firefox's 0x0122 has it,
  and 0x0102 does not.
- `user_end` is 3 GiB without the flag, and 4 GiB with it or for a 64-bit
  process.
- With images and heaps filling the space below the thunks, a 1 GiB
  reservation fails without the flag. With the flag it lands at
  0x80000000, and a second one of almost 1 GiB lands at 0xC0000000.
- KERNEL32's, KERNELBASE's and USER32's handles in such a process are
  below 2 GiB. KERNEL32's and KERNELBASE's are where their images are, and
  each one maps back to its DLL's name. `GetSystemInfo` reports 0xFFFEFFFF
  for such a process and 0x7FFEFFFF for any other.

## What it teaches

Fixed addresses that a 1995 program might check cost nothing while a
process's address space is mostly empty. Once a program asks for a
quarter of the whole space at once, every fixed address in that space
gets in the way.
