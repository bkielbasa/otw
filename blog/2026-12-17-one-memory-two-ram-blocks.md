---
title: "One memory, two RAM blocks: how QEMU's host-pointer lookup hid self-modifying code from itself"
date: 2026-12-17
issue: [522]
tags: [emulation, unicorn, qemu, memory, concurrency, debugging, firefox]
description: "Map the same host memory at two guest addresses with uc_mem_map_ptr and QEMU may file a translation under the other mapping's RAM offset. Stores through the address the code runs at then never invalidate it, and a JIT's patched code runs as it was."
---

A dynamic binary translator has to notice when the guest writes over code
it has already translated. QEMU's TCG does this per page of guest RAM:
each translated block (TB) is filed under the *RAM offset* of the page its
code came from. When a store goes to a page that has code, the store looks
up that page's RAM offset and throws the blocks filed there away. It works
as long as there is only one way to get from an address to a RAM offset.

Unicorn, the CPU emulator library built from QEMU, gives you a second way
without saying so. `uc_mem_map_ptr(uc, address, size, perms, host_ptr)`
maps memory you own at a guest address, and nothing stops you from mapping
the same host memory at two addresses. Each call makes its own RAM block
with its own RAM offset. Most of QEMU takes the RAM offset from the block
mapped at the address. One function takes it from the host pointer.

## The symptom

OTW runs Windows programs on its own kernel and, for testing, under a
headless runner that gives each guest thread its own Unicorn engine. All
the engines share the guest's memory through `uc_mem_map_ptr`. A 64-bit
program's memory above 4 GiB lives in a reservation that is also mapped
into a window below 4 GiB, so the same pages show up at two addresses in
every engine.

64-bit Firefox started there died in between one run in seven and one in two of an access
violation, always somewhere in SpiderMonkey's JIT code and never at the
same place: a read of `0x60`, a write to `0x48`, a jump into memory full
of `0xED` bytes. `0xED` is `JS_SWEPT_CODE_PATTERN`, what SpiderMonkey
writes over JIT code it has freed. The failing threads were running code
that SpiderMonkey had already patched or thrown away.

## Tracking it down

Earlier fixes in the same area had dealt with other ways that OTW kept old
translations alive (a flush that dropped one memory region's
translations when the range covered several). They helped, but the crash
stayed at about the same rate. Fixing two more holes (memory handed back to
the 64-bit allocator, protection changes above 4 GiB that never reached the
CPUs) did not change it either: 2 failures in 12 runs with those fixes, as
against 1 in 8 without them.

So the question became whether the store that patches the code reaches
the translation at all. QEMU decides that in two places:

- `get_page_addr_code_hostp` (in `accel/tcg/cputlb.c`) gives the RAM offset
  that a new TB is filed under. It looks up the TLB entry for the address,
  works out the host pointer `p = addr + entry->addend`, and returns
  `qemu_ram_addr_from_host(p)`.
- `notdirty_write`, the slow path a store takes to a page that may hold
  code, uses `mem_vaddr + iotlbentry->addr`: the RAM offset of the block
  that is mapped at the address being written.

Unicorn's `uc_ctl_remove_cache` / `uc_invalidate_tb`, which OTW calls when
another thread changed code, also uses the mapped block's offset.

`qemu_ram_addr_from_host` asks the most recently used block whether it
holds the pointer, then walks the block list (largest first, equal sizes
in the order they were mapped) and takes the first block whose host range
contains it. With one memory in two blocks, both contain it.

A single `fprintf` in `get_page_addr_code_hostp` that printed both numbers
whenever they differed settled it. In a failing Firefox run, on x86-64 and
on an ARM64 Mac alike:

```
[alias] code at 174faed5000 filed under RAM baf18000, stores to it reach RAM baf19000
```

Forty such lines in one run. Each one is a block of JIT code that its own
patches can never invalidate.

```mermaid
sequenceDiagram
    participant JIT as SpiderMonkey (guest)
    participant TCG as QEMU TCG
    participant TBs as TBs by RAM page
    JIT->>TCG: run code at 0x2_4000_0000 (high mapping)
    TCG->>TCG: p = host pointer of the page
    TCG->>TBs: file TB under ram_addr_from_host(p) = low block's offset
    JIT->>TCG: store a new call target into that code
    TCG->>TBs: invalidate TBs at high block's offset (from the TLB)
    TBs-->>TCG: none here
    JIT->>TCG: run the code again
    TCG->>TBs: look up the TB: found, the old one
    TCG-->>JIT: old call target: freed code full of 0xED
```

Why only with a thread per engine? An engine that starts with the process
maps the high reservation first, so with equal sizes its block comes first
in the list and the lookup picks the right one. An engine that a later
thread brings up maps everything that exists so far, in address order: the
window below 4 GiB first. Its lookup finds the window's block, and every
translation of the JIT code on that thread is filed under the wrong offset.
Most of Firefox's JavaScript runs on threads like that.

## Reproducing it without Firefox

Two small tests pin it down, with no program and no OS: one engine, one
host buffer mapped at `0x2_4000_0000` and at `0x4000_0000`, and this code
at the high address:

```
B8 02 00 00 00        mov eax, 2
C6 05 F5 FF FF FF 03  mov byte [rip-11], 3   ; the immediate of the mov above
```

Run it twice. The first run returns 2 and rewrites its own immediate; the
second must return 3. With the low mapping made first, it returns 2 again,
and the `fprintf` shows the TB filed under offset `0x0` and the store going
to `0x2000`. The second test brings up a second engine after both mappings
exist, as a later thread does, and fails the same way for a one-page and a
two-page buffer.

## The fix

The TLB entry already knows the right answer, because `tlb_set_page` stored
the mapped block's offset there (`iotlb = ram_addr - vaddr_page`). So
`get_page_addr_code_hostp` now returns what the store path computes:

```c
-    return qemu_ram_addr_from_host_nofail(env->uc, p);
+    return addr + env_tlb(env)->d[mmu_idx].iotlb[index].addr;
```

After that, translations, stores and explicit invalidation agree on one RAM
offset per guest address, however many addresses share the memory. Both
tests pass. 64-bit Firefox, run for 150 seconds each time with a CPU per
thread, on the same machine, base and fix side by side:

| Build | Round 1 | Round 2 | Total |
|---|---|---|---|
| before the fix | 3 of 12 died | 7 of 12 died | 10 of 24 |
| with the fix | 0 of 12 died | 0 of 12 died | 0 of 24 |

## What it teaches

- **A reverse lookup is a second source of truth.** QEMU had two ways to get
  from a guest address to a RAM offset: forward through the TLB, and back
  from the host pointer. They agree only while host memory belongs to one
  block. Wherever an emulator, a cache or a page table keeps both a forward
  map and an inverse, aliasing (one physical thing, two names) is where
  they part.
- **If an API lets you alias memory, check every place that keys on it.**
  `uc_mem_map_ptr` doesn't forbid mapping one buffer twice, and most of
  QEMU copes. The one lookup that doesn't is used only when code is
  translated, so the bug appears as stale code and not as wrong data.
- **Print both answers.** Comparing the two keys right where they are
  computed found in one run what days of following the JIT's crashes had
  not.
