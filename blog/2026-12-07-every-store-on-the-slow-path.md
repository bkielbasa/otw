---
title: "Every store on the slow path: why 7-Zip unpacked at 1.4 MB/s under Unicorn"
date: 2026-12-07
issue: [147]
tags: [unicorn, qemu, emulation, performance, profiling, firefox, installer]
description: "Firefox's full installer took over four minutes to unpack in OTW's headless runner, longer than the stub installer waits for it. A profile showed two thirds of the time in Unicorn's store slow path: a fault hook over the whole address space kept every guest store from ever being marked dirty in the TLB. Two changes to the vendored Unicorn made the unpacking nine times faster."
---

OTW runs Windows programs on its own bare-metal kernel. For tests and
debugging it also has a headless runner on Linux, where the same Win32 code
runs programs on an emulated CPU: Unicorn, a library built from QEMU's
TCG. That runner is where most of OTW's real-program tests run, Firefox's
installers among them.

## The symptom

Firefox's stub installer (`Firefox Installer.exe`) downloads the full
installer, checks its signature, starts it, and then waits for its
`install.log` to appear: 2400 ticks of a 100 ms timer, 240 s. The full
installer (`Firefox Setup.exe`, 92 MB) is a 7-Zip self-extractor that
unpacks an NSIS installer into TEMP and runs it. Under the headless runner
the unpacking alone took about four minutes, so the stub gave up a few
seconds before the install finished, said *"It looks like Firefox couldn't
be installed"*, and ended, while Firefox went on to install itself
(#147). On bare metal the stub's `download.exe` finished in 13 s and the
stub saw the install finish; the code is the same there, only the CPU is
not emulated.

## Measuring the unpacking alone

The first step was a test that times only the unpacking
(`tests/firefox_sfx_speed.rs`). It runs `Firefox Setup.exe` with a launcher
of its own: when the self-extractor asks `CreateProcess` to start the
`setup.exe` it unpacked, the launcher notes the time and the size of the
folder, and refuses. The 7-Zip SFX then says *"setup.exe is not a valid
Win32 application"* and ends.

On this PC: **379,473,934 bytes unpacked in 262 s**, 1.4 MB/s. Native
7-Zip decodes LZMA at tens of MB/s, and QEMU-style translation typically
costs a factor of 5 to 20, not 50.

OTW's own API statistics (`OTW_STATS=1`) ruled out the Win32 side at once:
in 106 s the program made 143,436 calls, most of them `memcmp` (61 ms in
all), 674 `WriteFile` calls (77 ms) and 80 `ReadFile` calls (11 ms). The
one call that took long was the main thread's `WaitForSingleObject` on the
worker thread that decodes. So the time was in guest code, on the emulated
CPU.

## The profile

`perf record` on the test binary (on mini2, a Zen 3 machine, which was busy
with other jobs at the time: 461 s there) gave this flat profile:

| self time | function |
|---:|---|
| 14.6% | `store_helper` |
| 11.5% | `address_space_translate_internal` |
| 10.1% | `helper_check_exit_request` |
| 7.4% | `page_find_alloc` |
| 7.2% | `find_memory_mapping` |
| 7.1% | `notdirty_write` |
| 6.6% | `flatview_translate` |
| 3.4% | `phys_page_find` |
| 3.3% | `tb_invalidate_phys_page_fast` |
| 3.3% | `tb_invalidate_phys_page_range__locked` |

Grouped by where the code lives, 77.6% of the samples were in Unicorn
itself and only 21.5% in the translated guest code (`[JIT]`). Two thirds of
the time went to functions that belong to one path: a guest **store** that
misses the TLB's fast path and goes through `notdirty_write`.

## How QEMU tracks writes to code

QEMU caches translations of guest code (translation blocks, TBs). When the
guest writes to memory that holds translated code, the translation must be
thrown away: self-modifying code, unpackers, JIT compilers. QEMU catches
those writes with a flag in the TLB entry's write address, `TLB_NOTDIRTY`.
A store to a page whose entry has the flag cannot take the inline fast
path; it calls `store_helper`, which calls `notdirty_write`. That
invalidates any translation the store hits and, once the page holds no
code any more, clears the flag (`tlb_set_dirty`): from then on stores to the
page are inline host stores. When code is next translated on the page,
`tb_gen_code` sets the flag again.

Unicorn has no dirty-memory bitmap (`cpu_physical_memory_is_clean` always
returns true), so every writable page starts with `TLB_NOTDIRTY` set and
relies on `notdirty_write` to clear it after the first store. But
Unicorn's version clears it only when:

```c
if (!(!mr || (tlbe->addr_write != -1 && mr->priority < uc->snapshot_level)) &&
        !(tlbe->addr_code != -1) &&
        !uc_mem_hook_installed(uc, tlbe->paddr | (mem_vaddr & ~TARGET_PAGE_MASK))) {
    tlb_set_dirty(cpu, mem_vaddr);
}
```

Two conditions there never held for OTW:

* `uc_mem_hook_installed` is true if *any* memory hook covers the address,
  including hooks for unmapped memory and protection faults. OTW installs
  one such hook over the whole address space: it raises access violations
  in the guest, and maps memory another thread of the process has mapped
  meanwhile.
* `tlbe->addr_code != -1` is true for every page the TLB entry allows to
  run code in. A 32-bit program without `IMAGE_DLLCHARACTERISTICS_NX_COMPAT`
  (the 7-Zip SFX has none: its DllCharacteristics are 0) runs with DEP off,
  so all its memory is mapped readable, writable and executable.

So no page ever became dirty, and **every guest store** of the decoder
took the slow path for good: a helper call, a lookup of the memory region
(`find_memory_mapping`), QEMU's address-space translation, a page lock
(`page_collection_lock`, `page_find_alloc`) and an invalidation check on a
page with no code on it.

```mermaid
flowchart TD
    S["guest store (mov [edi], eax)"] --> T{"TLB entry: write hit<br/>and no TLB_NOTDIRTY?"}
    T -- yes --> F["inline host store<br/>(fast path)"]
    T -- no --> H["store_helper → notdirty_write"]
    H --> L["region lookup, page lock,<br/>invalidate TBs the store hits"]
    L --> Q{"clear TLB_NOTDIRTY?"}
    Q -- "before: only with no memory hook at all<br/>and no execute right (never, in OTW)" --> K["flag stays: the next store<br/>to this page comes here again"]
    Q -- "after: when the page holds no translated code<br/>and no read/write hook is installed" --> D["tlb_set_dirty:<br/>later stores are inline"]
    K -.-> S
    D -.-> S
```

## The fix, part one: mark a page dirty when it holds no code

The question `notdirty_write` has to answer is QEMU's: *does this page
still hold translated code?* QEMU answers it from its dirty bitmap; OTW's
Unicorn now answers it from the page descriptor itself.
`tb_invalidate_phys_page_fast`, which `notdirty_write` already calls on
executable pages, returns whether the page's list of TBs (`first_tb`) is
still non-empty after the invalidation. The page is marked dirty when it is
not. `tb_gen_code` re-arms `TLB_NOTDIRTY` on a page when it translates
code there (it, too, skipped that when any memory hook was installed, and
now looks at the same narrower condition), which keeps self-modifying code
working.

The hook condition is narrowed to hooks that need to see every access:
`UC_HOOK_MEM_READ`, `UC_HOOK_MEM_WRITE` and `UC_HOOK_MEM_READ_AFTER`. Fault
hooks do not: a page that is unmapped, or lacks the right, never gets a TLB
entry that would let the access through, so faults reach their hooks on
the slow path anyway.

That alone took the unpacking from 262 s to **53.6 s** on this PC.

## The fix, part two: no helper call after every access

The profile after part one (mini2, 95 s) had a new leader:

| self time | function |
|---:|---|
| 32.1% | `helper_check_exit_request` |
| 1.4% | `load_helper` |
| 0.9% | `cpu_exec` |
| 0.8% | `helper_lookup_tb_ptr` |
| ... | translated guest code, spread over many addresses |

Unicorn's TCG front end emits a call to `helper_check_exit_request` after
**every** guest load and store (`tcg_gen_qemu_ld_i32` and friends call
`check_exit_request`). It exists so that when a memory hook calls
`uc_emu_stop` during an access, emulation stops right after that
instruction instead of at the end of the block. The helper itself is
cheap, but a call from translated code is not: the translated code has to
spill the guest registers it keeps in host registers before the call and
reload them after.

Memory hooks run only on the slow path of an access (a TLB miss, a page not
yet dirty, or every access once a read or write hook is installed). So, on
x86 and AArch64, OTW's Unicorn now checks for an exit request at the end of
the slow-path helpers (`helper_le_ldul_mmu`, `helper_le_stl_mmu`, ...)
instead, with the same restore-to-the-instruction semantics, and emits the
per-access call only when access hooks are installed. A stop requested by
another host thread (OTW stops a CPU that way to apply another thread's
`VirtualFree`) is seen at the start of the next translation block, as in
QEMU.

```mermaid
sequenceDiagram
    participant G as translated guest code
    participant S as slow-path helper
    participant H as memory hook (OTW)
    participant L as CPU loop
    Note over G: before: after every load and store
    G->>G: call helper_check_exit_request
    Note over G: after: only on the slow path
    G->>S: TLB miss / not dirty
    S->>H: fault hook (maps memory, may ask to stop)
    H-->>S: handled
    S->>S: exit requested?
    S->>L: yes: cpu_loop_exit_restore
    S-->>G: no: return the value
```

With both parts the unpacking takes **28.3 s** on this PC. The profile has
turned around: 74.2% of the samples are now in the translated guest code
and 25.2% in Unicorn (mini2, 33 s). Most of Unicorn's share is one more
helper it calls where QEMU does not: at the start of every translation
block (`gen_tb_start`, 16% of the time), where QEMU checks for an exit
inline. That one is #163.

## Numbers

Firefox Setup.exe's 7-Zip extraction, 379 MB unpacked, the same test binary:

| | this PC | mini2 (busy) |
|---|---:|---:|
| before | 262.3 s | 461.0 s |
| dirty pages (part one) | 53.6 s | 94.7 s |
| and no per-access exit helper (part two) | **28.3 s** | **32.9 s** |

The Firefox real-program tests together, run one after another on this PC,
with the same assets:

| test (wall time, cargo included) | before | after |
|---|---:|---:|
| `firefox_sfx_speed` (the unpacking alone) | 265 s | 34 s |
| `firefox_stub_download` (stub, download, signature check, install) | 385 s, **failed**: the stub gave up | 44 s, the stub saw the install finish |
| `firefox_setup_service` (full installer, maintenance service) | 284 s | 51 s |
| `firefox_tasks` (installer, then the default browser agent) | 288 s | 52 s |
| `firefox_start` (runs Firefox for a fixed time) | 156 s | 155 s |
| `firefox_default_browser` | 6 s | 6 s |
| `firefox_setup`, `firefox_setup_account`, `firefox_stub` (no installer where they look: skipped) | 15 s | 15 s |
| **total, as `verify.sh` runs them** | **1399 s** | **357 s** |
| `firefox_setup` (silent install and uninstall), installer put where it looks | 284 s | 51 s |
| `firefox_setup_account` (install for a signed-in account), likewise | 281 s | 42 s |

In the run before, the stub's whole flow (download, signature check,
unpacking, install) took 260 s and the stub had given up at 240 s; after,
Firefox was installed 31 s after the test started and the stub deleted its
download, its sign that it saw the install finish.

## Keeping it

Unit tests of OTW's Unicorn alone pin each behaviour (`src/kernel/cpu.rs`,
`src/kernel/cpu_arm64.rs`):

* 100,000 stores in a loop to a page without code, with OTW's fault hook
  installed (with and without DEP's TLB hook, and on AArch64): at most two
  of them take the slow path. Unicorn now counts them
  (`otw_slow_writes()`); with the old rule it was all 100,000.
* Code rewritten after it ran runs as rewritten, also after the page was
  dirty before the code was translated, and after a store to data beside
  the code on the same page (the case where marking the page dirty too
  early would miss the rewrite).
* A fault hook that maps memory and asks to stop stops at that
  instruction; another thread's `uc_emu_stop` ends a loop of loads and
  stores.

The store count, the rewrite after a store beside the code and the hook
that stops were each checked to fail with the old behaviour put back; the
others guard what must not change. And
`firefox_sfx_speed.rs` (ignored by default, run with the real-program tests)
fails when the unpacking takes 120 s or more, half the stub's patience.
`firefox_stub_download.rs` now passes only when the stub saw the install
finish: it deletes its download then.

## What it teaches

* A profile with almost no time in the translated guest code means the
  emulator, not the program, is the problem; look at what the slow path
  is doing and why it is taken at all.
* "Any hook installed" is a coarse switch. Unicorn's fault hooks and access
  hooks need very different things from the TLB, and treating them alike
  put a library-wide slow path under every store of a program that merely
  wanted to hear about access violations.
* QEMU's self-modifying-code tracking depends on one question, *does this
  page hold code?*; a substitute that answers "it might" (the page is
  executable) is correct and very slow when, as with DEP off, every page is
  executable.
