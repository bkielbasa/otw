---
title: "94 ms to the desktop on ARM64: a TRB read backwards, an emptied TTBR0, and MADV_DONTNEED on 16 KiB pages"
date: 2026-12-03
issue: [14]
tags: [kernel, arm64, memory, usb, smp, macos]
description: "Bringing OTW's bare-metal Rust kernel up on ARM64 UEFI and Apple Silicon HVF exposed three assumptions that x86-64 and Linux had been quietly forgiving: an xHCI ring entry read before its cycle bit, secondary CPUs turning on the MMU after TTBR0 had already been emptied, and a VirtualFree zeroing path built on Linux-only MADV_DONTNEED."
---

OTW's bare-metal kernel (`baremetal/`) originally booted only on 64-bit x86
PCs (`x86_64-unknown-uefi`). Issue #14 asks for ARM64 support, starting with
bringing the kernel and desktop up on `aarch64-unknown-uefi` machines and
Apple Silicon / Linux VMs before wiring up ARM64 Windows PE execution.

On Apple Silicon under QEMU's Hypervisor.framework backend (`accel=hvf`, 4
CPUs, 2 GiB RAM), the first boot reached the interactive desktop in 94 ms:

```
OTW kernel: starting
OTW kernel: moved into the direct map (2008 addresses fixed)
OTW kernel: W^X (PXN/UXN/RO) on, PAN on
OTW kernel: own tables loaded; 2020 MiB of memory (33 MiB from the firmware)
OTW kernel: SPCR Pl011 UART at 0x9000000
OTW kernel: PCIe ECAM segment 0 buses 0..=255 at 0x4010000000
OTW kernel: GIC + Generic Timer, clock 24 MHz
OTW kernel: 4 of 4 CPUs running (10 ms)
OTW kernel: disk NVMe QEMU NVMe Ctrl (317 MiB)
OTW kernel: USB: port 5: keyboard (xHCI 00:03.0)
OTW kernel: network address 10.0.2.15/24 (router Some(10.0.2.2), name servers [10.0.2.3])
OTW kernel: USB: port 6: tablet (xHCI 00:03.0)
OTW kernel: shell ready in 3 ms (90 ms since start)
OTW kernel: desktop on the screen (94 ms since start)
```

Getting from an x86-only kernel and Linux-only host tooling to that log
turned up three places where code that looked portable was relying on
guarantees only x86's Total Store Order (TSO), PC physical memory layout, or
Linux's `madvise` give you.

## 1. Reading an xHCI ring entry backwards

On ARM64 QEMU (`-machine virt`), there is no i8042 PS/2 controller: keyboard
and mouse input come entirely through PCIe USB xHCI (`baremetal/src/usb/xhci.rs`).

An xHCI Transfer Request Block (TRB) in an event ring is 16 bytes in DMA
memory: an 8-byte `parameter`, a 4-byte `status`, and a 4-byte `control` word
whose bit 0 is the **cycle bit** that the controller flips when it finishes
writing the entry. The driver's consumer helper originally read the entry
from lowest offset to highest:

```rust
let p = (self.virtual_base + index * 16) as *const u32;
let parameter = (p.read_volatile() as u64) | ((p.add(1).read_volatile() as u64) << 32);
let status = p.add(2).read_volatile();
let control = p.add(3).read_volatile();
```

On x86-64, even that order is already racing the device if an event arrives
mid-poll: if `parameter` is read before the controller writes the TRB and
`control` is read just after, the driver sees the new cycle bit paired with
the *previous* ring lap's `parameter`. On ARMv8's weakly ordered Normal
memory, the CPU is also free to speculate the loads of `parameter` and
`status` ahead of `control` even if you move `control` first in source order.

```mermaid
sequenceDiagram
    participant X as xHCI controller (DMA)
    participant M as Event Ring TRB in RAM
    participant C as ARM64 CPU
    rect rgba(200, 0, 0, 0.08)
    Note over X,C: Broken: payload read before (or reordered ahead of) cycle bit
    C->>M: speculative load parameter, status (old lap)
    X->>M: write new parameter, status
    X->>M: write control (cycle bit flipped)
    C->>M: load control (sees new cycle bit!)
    Note over C: consumes stale parameter with valid cycle bit
    end
    rect rgba(0, 160, 0, 0.08)
    Note over X,C: Fixed: check control first, dmb ishld, then read payload
    C->>M: load_volatile control
    Note over C: cycle bit matches -> dmb ishld (arch::dma_rmb)
    C->>M: load_volatile parameter, status
    end
```

`realtek_net.rs` had the mirror-image bug on the producer side: `rx_descriptor`
wrote `OWN` into `opts1` *before* writing the buffer's physical address,
handing the descriptor to the NIC before its address was in place.

The fix checks `control`'s cycle bit first, executes `arch::dma_rmb()` (`dmb
ishld` on AArch64, `fence(Acquire)` on x86-64), and only then reads
`parameter` and `status`; on submission rings, `arch::dma_wmb()` (`dsb sy` on
AArch64) orders Normal Write-Back ring stores before the `Device-nGnRnE`
doorbell write.

## 2. Secondary CPUs, an emptied `TTBR0_EL1`, and PoC vs. PoU

On x86-64, OTW maps `[0, memory_end)` both at `0` and at `DIRECT_BASE`
(`0xFFFF_8000_0000_0000`) inside a single `CR3` root, and leaves the first
2 MiB identity-mapped so secondary CPUs starting in 16-bit real mode can turn
on paging before jumping high.

ARM64 splits the address space across two page-table roots: `TTBR0_EL1` for
the lower half (`0x0000_...`) and `TTBR1_EL1` for the kernel's upper half
(`0xFFFF_...`). Two hardware rules shape how boot and SMP interact with them:

1. **RAM does not start at `0`.** On QEMU `virt`, `0x0000_0000..0x4000_0000`
   holds boot flash, the GIC, the PL011 UART (`0x0900_0000`), and PCIe MMIO;
   DRAM begins at `0x4000_0000`, and PCIe ECAM sits up at `0x40_1000_0000`.
   Mapping `[0, memory_end)` as Normal Write-Back would cover device MMIO and
   Secure regions with cacheable attributes, inviting speculative fetches and
   SErrors. And when `ramfb` carves its framebuffer out of DRAM, leaving its
   2 MiB `DIRECT_BASE` block Write-Back while mapping the framebuffer
   Non-Cacheable creates an ARMv8 mismatched-attribute alias unless that 2 MiB
   block is split to 4 KiB pages and cleaned with `dc civac` across every
   cache line of each page.
2. **Secondary CPUs start with the MMU off *after* `protect_kernel` has run.**
   Once the boot CPU switches to its higher-half stack, `protect_kernel_memory`
   replaces `TTBR0_EL1` with an empty zeroed root table so null/user-range
   dereferences fault immediately, and splits the kernel image into 4 KiB W^X
   pages (`PXN`/`UXN`/read-only `.text` + `PAN`). Later, `smp::start_others`
   wakes CPUs 1..N through `PSCI_CPU_ON_64` at `aarch64_secondary_entry` — a
   physical address around `0x4xxx_xxxx` with `SCTLR_EL1.M == 0` and caches
   off.

That sequence hides two traps:

- **The empty-`TTBR0` cliff:** if a secondary CPU loads the post-W^X empty
  `TTBR0_EL1` before setting `SCTLR_EL1.M = 1`, the very next `isb` / `br`
  at physical PC `0x4xxx_xxxx` faults on instruction fetch because `0x4xxx_xxxx`
  is translated through `TTBR0_EL1`. `paging.rs` therefore keeps the boot
  identity table alive in `BOOT_TTBR0` solely as a three-instruction bridge:
  each secondary CPU enables the MMU with `TTBR0_EL1 = BOOT_TTBR0` and
  `TTBR1_EL1 = KERNEL_TTBR1`, branches into `DIRECT_BASE`, and immediately
  swaps `TTBR0_EL1` to `page_table_root()` (the empty root) before touching
  anything else.
- **PoU vs. PoC under HVF:** when `efi_main` applies PE base relocations to
  move the kernel to `DIRECT_BASE`, cleaning modified code with `dc cvau`
  pushes lines only to the **Point of Unification** (enough for CPU 0's own
  I-cache with the MMU on). Under `accel=hvf` or `kvm`, UEFI enters the kernel
  at `EL1` rather than `EL2`, so no `EL2 -> EL1` full-image clean ran; a
  secondary CPU starting with `SCTLR_EL1.M == 0` fetches from the **Point of
  Coherency** (RAM). Cleaning the relocated image to PoC with `dc civac` +
  `ic ialluis` ensures the secondary entry trampoline is already in RAM before
  `PSCI_CPU_ON_64` fires.

## 3. `MADV_DONTNEED` does not zero memory on macOS (and pages are 16 KiB)

To build disk images (`otw-disk`) and run the host unit tests natively on
Apple Silicon Macs, OTW's `SharedMemory` (`src/kernel/memory.rs`, which backs
Win32 `VirtualAlloc` / `VirtualFree(MEM_DECOMMIT)`) had to work on Darwin as
well as Linux.

When a Win32 guest recommits a page after `MEM_DECOMMIT`, Windows guarantees
fresh zero-filled bytes. On Linux, `SharedMemory::zero` implemented that with
a single call:

```rust
libc::madvise(addr, length, libc::MADV_DONTNEED);
```

On Linux, `MADV_DONTNEED` on a private anonymous mapping immediately discards
the underlying pages so the next read faults in zeroes. On macOS (and BSDs
following POSIX's advisory `posix_madvise` semantics), `MADV_DONTNEED` is
purely a paging hint: it returns `0`, and every `0xAA` byte previously written
to the page is still sitting there when the caller reads it back. Worse,
Win32 allocations are 4 KiB-granular while Apple Silicon's kernel page size
(`sysconf(_SC_PAGESIZE)`) is **16 KiB** — so zeroing a 4 KiB Win32 page inside
a 16 KiB host page cannot unmap the whole host page without destroying its
three neighbours.

Writing a unit test first caught both behaviors immediately (`assertion left ==
right failed: left: 170, right: 0`). The fix queries `_SC_PAGESIZE` once,
uses `write_bytes(..., 0)` on the unaligned 4 KiB head and tail slices inside
partially covered 16 KiB host pages, and reclaims whole interior host pages
atomically with `mmap(..., MAP_PRIVATE | MAP_ANON | MAP_FIXED, -1, 0)`.

## Keeping hardware logic host-testable

Just as `baremetal/src/protection.rs` tests x86-64 page-table and `CR4` rules
on the host, all of the ARMv8 4 KiB/2 MiB descriptor encodings, `MAIR_EL1` /
`TCR_EL1` bitfields, GICv3 `ICC_SGI1R_EL1` affinity target packing, `ESR_EL1`
decoding, and the binary parsers for ACPI `MADT` (GICC/GICD/GICR), `FADT`
(`ARM_BOOT_ARCH`), `GTDT`, `MCFG`, and `SPCR` live in inline-asm-free modules
(`baremetal/src/arch/aarch64/tables.rs` and `baremetal/src/acpi_tables.rs`).
Running `rustc --test` on the host caught descriptor permission and ACPI edge
cases in milliseconds, before QEMU booted the image for the first time — and
when QEMU finally booted it, it went straight to the desktop.
