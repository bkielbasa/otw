# Unicorn Engine (sys) for OTW

The `unicorn-engine-sys` 2.1.5 crate from crates.io, with changes so that
several Unicorn instances can run threads of one guest process at once over
shared host memory, and so that hooks can run guest code:

- `qemu/include/exec/exec-all.h`, `uc.c`: `curr_cflags()` returns
  `CF_PARALLEL` once `otw_set_parallel_cpus(1)` was called, so locked
  instructions (`lock cmpxchg`, `lock xadd`, ...) are translated to host atomic
  operations instead of plain loads and stores.
- `qemu/configure`: use compiler-builtin `__atomic_*_n` / `__atomic_fetch_add`
  in the 64-bit atomics probe instead of undeclared libatomic `__atomic_*_8`
  calls rejected by Clang 16+, so `CONFIG_ATOMIC64` is enabled and 64-bit guest
  atomics (`stxr`/`cas`/`lock cmpxchgq`) do not spin on `EXCP_ATOMIC` under
  `CF_PARALLEL`.
- `qemu/target/i386/mem_helper.c`, `qemu/target/arm/translate-a64.c`:
  `cmpxchg16b` and AArch64 128-bit `stlxp`/`casp` without 128-bit host atomics
  fall back to the unlocked helpers instead of an atomic-step exit Unicorn does
  not implement.
- `qemu/target/arm/cpu64.c`, `qemu/target/arm/unicorn_aarch64.c`: enable
  `CPACR_EL1.FPEN = 3` at AArch64 CPU reset and rebuild `hflags` when
  `UC_ARM64_REG_CPACR_EL1` is written so NEON/FP instructions do not trap.
- `qemu/accel/tcg/cpu-exec.c`, `qemu/softmmu/cpus.c`,
  `qemu/include/tcg/tcg-apple-jit.h`: clear `cpu->exception_index` before
  `UC_HOOK_INTR` callbacks, clear `cpu->halted` when returning from a nested
  `uc_emu_start`, and keep `uc->current_executable` synchronized with
  `jit_write_protect(executable)` in `JIT_CALLBACK_GUARD`, so AArch64 `svc`
  hooks can call guest callbacks (`call_guest_wide`) and flush TBs nested
  without Apple Silicon `MAP_JIT` APRR state drifting (`SIGBUS`).
- `qemu/accel/tcg/cpu-exec.c` (#284): on x86, `env->old_exception` is reset
  before the `UC_HOOK_INTR` callbacks, as QEMU's `do_interrupt_all` resets it
  after delivering an exception. Unicorn's hooks stand in for the delivery,
  so the reset never happened: a program's second divide error (whose first
  one a handler had mended) came as a double fault, interrupt 8, and its
  third as a triple fault that halted the CPU.

- `qemu/accel/tcg/translate-all.c` (#522): `uc_invalidate_tb` (behind
  `uc_ctl_remove_cache` and every unmap) finds the range in the memory map
  region by region and drops each part's translations at that region's own
  RAM offsets. Unicorn turned only the first address into a RAM offset,
  through the CPU's TLB, and dropped that offset plus the length: across
  two regions it dropped another block's translations and kept the range's
  own, and where the TLB would not let the first page be fetched (OTW's DEP
  hook, a JIT's code while it is written) it dropped nothing. Another CPU's
  rewritten code then ran as it was translated before.

- `qemu/target/i386/ops_sse.h` (#2698): SSE4.2's string compares do what
  processors do. "Equal ordered" (a substring search) also reports a match
  that begins near the end of a full 16-byte string and goes on after it;
  QEMU left it out, so a `strstr` built on `pcmpestri` missed what lies
  across 16 bytes. The explicit lengths are the absolute values of the whole
  register: with REX.W QEMU cut them to 32 bits, and i32::MIN stayed negative
  and read past the operands. (OTW hid SSE4.2 from CPUID until then.)
  SSSE3's horizontal sums and differences (`phaddd` and the other five,
  #2707) read their source before they write: with one register as both,
  as compilers add up a vector, the upper half was a sum of sums.

- `qemu/accel/tcg/atomic_template.h`: the exchange helpers (`xchg`, and so
  every `xchg` with memory) and the min/max read-modify-write helpers use host
  atomics; Unicorn had a plain load and store, so two CPUs could both take a
  lock built on `xchg`, or one CPU's store could be lost under another's.
  They go through `qemu/include/qemu/otw-atomic.h` (GCC/Clang `__atomic`
  builtins, MSVC `_Interlocked*` intrinsics). With MSVC, `cmpxchg` and the
  add/and/or/xor helpers are compare-and-swap loops of the element's own size
  too: Unicorn's MSVC branch called 32-bit `Interlocked*` functions for every
  size, and its `atomic_cmpxchg` passed the new and expected values the wrong
  way round, so a guest's `lock cmpxchg` lost increments on Windows hosts.
- `qemu/accel/tcg/cpu-exec.c`: on MSVC, a translation block's jump slot is
  claimed with a pointer-sized compare-and-swap against NULL (it was 32 bits
  with the operands reversed), and `qemu/accel/tcg/translate-all.c` marks and
  clears that slot with 64-bit `_InterlockedOr64`/`_InterlockedAnd64`: MSVC's
  `atomic_or_fetch`/`atomic_and` were 32 bits wide, harmless only while the
  reversed compare-and-swap never filled the slot; once it did, unlinking a
  block read a truncated pointer and `g_assert` aborted the process
  (0xC0000409 in `another_threads_stop_ends_a_busy_loop`).
- `msvc/config-host.h` (#331): `CONFIG_ATOMIC64` is defined for MSVC too, as
  the configure fix above gets it for GCC and Clang. Without it a 64-bit
  guest atomic under `CF_PARALLEL` (an AArch64 `stxr` of an X register, an
  x64 `lock cmpxchg` of a qword) called `exit_atomic`; Unicorn never handles
  `EXCP_ATOMIC`, so its CPU loop ran the same instruction again for ever
  (an ARM64 Rust program hung at its first `Once`/lazy static on Windows
  hosts).
- `uc.c`, `include/uc_priv.h`, `qemu/accel/tcg/translate-all.c`,
  `qemu/include/tcg/tcg-op.h`: code and block hook callbacks may run guest
  code nested (`uc_emu_start` from a hook: OTW's API calls run callbacks and
  other threads so). When that nested emulation flushes the translations
  (the buffer filled up), the translation the hook was called from is
  overwritten; returning into it ran garbage (the host process crashed after
  minutes of Firefox). `helper_uc_tracecode` now notices the flush and goes
  back to the CPU loop instead, resuming at the PC the callbacks left (the
  hooked instruction itself without calling its hooks again); callbacks are
  always called through that helper (no inline hooks).

- `uc.c` (#489): `otw_strand_new`, `otw_strand_free`, `otw_strand_switch`
  (and `otw_nested_level` for tests). OTW runs each guest thread of a
  process on a host stack of its own ("strand"), all on one host thread
  with one engine, one at a time, and changes stacks inside hooks (a
  thread waits in the middle of an API call) and between runs. Unicorn
  files what a `uc_emu_start` in progress needs under its nesting level
  (`nested_level`, `jmp_bufs[]`, which `cpu_loop_exit` jumps to, and
  `exits[]`), which is right only while the levels are on one stack and
  end last started first. `otw_strand_switch` exchanges, for the stack
  that stops and the one that goes on: the level count with the buffers
  and exit addresses of the levels in progress, `emulation_done`,
  `resume_pending`/`resume_at`, the watched stop flag, and the CPU's
  `halted`, `created`, `stop`, `stopped` and `exception_index`. A new
  strand starts at level 1, so its runs are levels 2 and up, as a run
  nested in a hook was; only the first strand ends level 1 (the deleted
  hooks, the JIT write protection on Apple hosts). Not per strand: the
  stop and exit requests (the engine's, taken by the embedder after each
  run) and the count of flushes (a flush while a strand is parked in a
  hook is noticed when the hook returns, as for a nested run).

- `qemu/include/exec/gen-icount.h`, `qemu/accel/tcg/cpu-exec.c`,
  `qemu/include/exec/cpu-defs.h`, `qemu/include/exec/cpu-all.h`,
  `qemu/include/hw/core/cpu.h`, `uc.c`, `include/uc_priv.h` (#1107):
  `otw_slice_set`, `otw_slice_take`. A time slice counted in guest
  instructions, for guest threads that take turns on one engine: one that
  spins in its own code makes no call at which the embedder could switch.
  On x86 and AArch64 the check at the start of every block (#163) also
  takes the block's instructions off a budget, much as QEMU's `-icount`
  does (the count is patched in at the block's end); a block that takes
  it below zero leaves before it ran, by the branch an exit request
  takes, and `cpu_tb_exec` puts its instructions back. `cpu_loop_exec_tb`
  then stops the run as for `uc_emu_stop`, and `otw_slice_take` tells the
  embedder why. The same code stops at the same instruction every run.
  The budget is a word of its own next to `icount_decr`
  (`CPUNegativeOffsetState.otw_budget`, in what was padding), loaded and
  stored whole: QEMU keeps its count in the low half of `icount_decr`,
  stores 16 bits and loads 32, which the host CPU cannot forward from its
  store buffer; done so, a loop of one small block ran 2.4 times slower.
  Only engines that were given a slice translate blocks so (one flag per
  engine, set by the first `otw_slice_set` with a slice, which is to come
  before the engine translates anything): a CPU of a process whose
  threads each have one pays nothing. An instruction that faults in the
  middle of a block has the whole block charged. A block hook runs
  before the check, so it runs once more for a block that left because
  the slice was over, as for one that left for a stop.
  It may be the engine's first call, which then makes the engine, with
  the thread's JIT write state saved and restored as `UC_INIT` does (#2755).

- `qemu/accel/tcg/cputlb.c`, `qemu/accel/tcg/translate-all.c`,
  `qemu/include/exec/exec-all.h`, `uc.c`, `include/uc_priv.h` (#147): a
  guest store to a page marks the page dirty in the TLB (later stores take
  the fast path) once the page holds no translated code, as in QEMU.
  Unicorn kept every store on the slow path (`notdirty_write`: a region
  lookup, a page lock, an invalidation check) for any page code may run in,
  and for every page once any memory hook was installed, fault hooks
  included; only access hooks (read, write) keep it there now.
  `otw_slow_writes()` counts the stores that took that path (for tests).
- `qemu/tcg/tcg-op.c`, `qemu/accel/tcg/cputlb.c` (#147): on x86 and AArch64
  no helper call after every guest load and store to check for an exit
  (`check_exit_request`); the slow path of an access, where hooks run,
  checks instead (`uc_exit_at_access`), and an exit asked for from
  another thread is seen at the next block. With access hooks installed the
  per-access check stays.
- `qemu/accel/tcg/cputlb.c` (#455): a store's slow path looks for an exit
  before the store, not after it. Leaving puts the PC back to the start of
  the guest instruction, as a fault on the access would; after a store that
  ran the store again, so a read-modify-write instruction (`add [m], r`,
  `inc [m]`, an unlocked atomic) did its work twice when a stop (another
  thread's, for an unmap) came during it. Loads still look after the access.
  A store refused (unmapped or protected memory no hook mapped: the slow
  path asks for an exit and returns without storing) still leaves right
  after it, at the instruction, as a fault (`uc_exit_if_refused`).
  The bytes of a store split across pages are stored with no look in
  between.
- `qemu/tcg/tcg-op.c` (#456): the same for the check emitted into the
  translated code around every guest access (`check_exit_request_at_access`,
  on x86 and AArch64 only with `UC_HOOK_MEM_READ`/`WRITE` hooks installed,
  e.g. `OTW_WATCH`): after a load, but before a store, not after it. A stop
  that came during a store (a write hook's own, or another thread's) left
  with the PC back at the instruction, which ran again: `add [m], 5` added
  10, a post-indexed `str` stored twice. A write hook's stop is now seen at
  the next access or block.

- `qemu/include/exec/gen-icount.h`, `qemu/include/tcg/tcg.h`,
  `qemu/accel/tcg/cpu-exec.c` (#163): on x86 and AArch64 the exit check at
  the start of every translation block is inline, as in QEMU (a load of
  `icount_decr` and a branch to `exit_tb(TB_EXIT_REQUESTED)` at the block's
  end) instead of a call to `helper_check_exit_request`. `cpu_tb_exec` does
  what the helper did besides exiting: the PC is set to the block's start
  unless a hook set it (`skip_sync_pc_on_exit`); `tcg_exit_req` is cleared.
  Other targets keep the helper (delay slots).
- `qemu/hw/core/cpu.c`, `qemu/accel/tcg/cpu-exec.c` (#163): Unicorn's
  `smp_wmb`/`smp_mb` are empty; `cpu_exit` has QEMU's release fence before
  setting `icount_decr` negative, and `cpu_handle_interrupt` a full fence
  after clearing it and an acquire load of `exit_request`. Without them a
  stop could be lost on an ARM64 host (chained blocks ran on for ever).
- `qemu/accel/tcg/cputlb.c` (#163): `tlb_reset_dirty_by_vaddr` (called for
  every block translated, to re-arm `TLB_NOTDIRTY` on the block's pages)
  looks only at each page's slot in the direct-mapped TLB and at the
  victim TLB, not at every entry.

- `uc.c`, `include/uc_priv.h`, `qemu/softmmu/memory.c`, `qemu/exec.c`,
  `qemu/unicorn_common.h`, `qemu/include/exec/memory.h`, `symbols.sh` and
  the per-target symbol headers (#498): memory changes cost time in
  proportion to the regions mapped, several times over.
  - `otw_mem_begin(uc)` / `otw_mem_commit(uc)` make a batch (they nest):
    Unicorn commits a QEMU memory transaction after every region added or
    removed, and each commit renders the whole flat view and its dispatch
    tree anew (`flatviews_reset`); `uc_mem_unmap` of part of a region is
    three of them (`split_region`: the region unmapped, the parts on either
    side mapped again). In a batch the commits are skipped and one is made
    at the end (`memory_batch_commit`). Inside a batch
    `find_memory_mapping` looks in `mapped_blocks` (it asked the flat view,
    which is the one from before the batch), and regions unmapped are freed
    only after the commit (the old view's sections name them, and
    `phys_sections_free` reads them). No guest memory may be read, written
    or run inside a batch.
  - `find_ram_offset` sorts the RAM blocks by offset and walks them once;
    QEMU looked through the whole list for the block following each block,
    so once any region had been unmapped (`ram_list.freed`) placing a new
    one took the square of the regions: 0.7 ms with 950, three quarters of
    what a map cost.
  - No two regions get the same RAM offsets (translations are filed under
    them, and a store drops the translations filed where it lands, so two
    regions sharing offsets drop each other's translated code).
    `find_ram_offset_last`, used until the first unmap, put a new block
    after the last block of the list, but the list is sorted by size: after
    a small region and then a larger one it still ends in the small one,
    and every later region got the larger one's offsets. It now puts it
    after the highest offset given out (`uc->ram_top`). And the search took
    the space from a block's end rounded up to 256 KiB to the next block
    starting at or after that for free, also when a block packed in before
    the rounded offset reached past it; it now takes the block that
    follows in offset order. `otw_ram_offset(uc, address)` tells a
    region's offset (for tests).
  - `render_memory_region` finds where a region goes in the view by
    halving; it walked the view from its start for every region.
  - `memory_free` (closing an engine) empties the view in one rebuild
    instead of one per region (0.1 s with 950 regions).
  - `otw_mem_counts(uc, &rebuilds, &offset_steps)` counts the full
    rebuilds and the RAM blocks the offset searches looked at (for tests).

- `qemu/softmmu/memory.c`, `uc.c`, `include/uc_priv.h` (#2905): a
  rendering of the flat view moved, for n regions, up to n * n ranges, so
  one more mapping cost milliseconds in a process with thousands.
  - `render_memory_region` renders subregions that do not overlap in the
    order of their addresses (`subregions_in_order`), each after the last
    range of the view. QEMU's list has the newest first: regions mapped at
    rising addresses were put before all the others one by one.
  - `flatview_simplify` is one pass; it moved the rest of the view after
    every range, also onto itself where nothing had been merged.
  - `otw_mem_moves(uc)` counts the ranges moved (for tests).

- `qemu/exec-vary.c` (#1068): an AArch64 engine's target pages are 4 KiB
  (AArch64's smallest granule, and Windows'), not the 1 KiB QEMU keeps for
  ARMv5's tiny pages when no CPU asks for more (`finalize_target_page_bits`;
  Unicorn compiled out the CPU's request; `UC_CTL_UC_PAGE_SIZE` still
  overrides). `phys_section_add` asserts fewer physical sections than a
  target page has bytes, and each region mapped is one section (1000
  regions: 1001, with the unassigned one), so with 1 KiB pages an ARM64
  program's 1024th region passed it, where x86 has 4096. The assert is
  compiled out in OTW's builds (opt-level 1 and up: NDEBUG), and the limit
  matters only for sections whose number goes into a TLB entry's low bits,
  the non-RAM ones (`memory_region_section_get_iotlb`); every region OTW
  maps is RAM, whose entries carry its RAM address instead, so past it
  nothing broke, but a build with asserts stopped. OTW's ARM64 code maps
  and protects in 4 KiB pages already. `otw_mem_sections(uc, &peak,
  &limit)` tells the most sections a rendering of the map held and the
  limit (for tests: `space::tests::an_arm64_engine_holds_as_many_regions_as_an_x86_one`).

- `build.rs` watches the sources in this crate (upstream looks three levels
  up, where it lives in its own repository): watching missing paths made
  cargo rebuild Unicorn on every run. `msvc/` is watched too (#331): a
  change to its `config-host.h` was not rebuilt from a cached `target/`.

- Windows ARM64 host (#297): the MSVC build takes its host from the
  compiler (`CMAKE_C_COMPILER_ARCHITECTURE_ID`, else
  `CMAKE_SYSTEM_PROCESSOR`) instead of assuming x86: `-D__aarch64__`, the
  `qemu/tcg/aarch64` backend, `HOST_AARCH64` in `msvc/config-host.h`.
  `qemu/util/setjmp-wrapper-win-arm64.asm` (armasm64, a custom command;
  `cmake/bundle_static.cmake` adds such ready-made objects to the bundled
  library, whose `$<TARGET_OBJECTS>` leave them out) is a setjmp/longjmp
  pair that does not unwind: the CRT's ARM64 longjmp always unwinds with
  `RtlUnwindEx`, which fails on generated code. `translate-all.c`'s
  vectored handler for the lazily committed code buffer goes through an
  ARM64 closure (`otw_arm64_seh_closure` in `uc.c`; it was x64 bytes).
  `tcg-opc.h` marks andc/ctpop/shv_vec present regardless only for the
  x86 backend (on aarch64 a present op without constraints crashed
  `process_op_defs`). The aarch64 backend: `tcg_out_movi`'s masks are
  `0xffffULL` (`UL` has 32 bits on Windows and cut helper addresses to 32
  bits), a switch instead of a `[0 ... N]` range designator in
  `tcg_out_mb`, `FlushInstructionCache` for `flush_icache_range`, no GDB
  JIT image with MSVC. `atomic128.h` and `cacheinfo.c` skip their inline
  assembly with MSVC; `host_cpuid` aborts on a non-x86 MSVC host.
- `qemu/target/i386/translate.c` (#2348): protected and long mode code is
  translated as ring 3's. An engine starts at ring 0 and its selectors keep
  it there, so a program's `cli`, `hlt` or `mov eax, cr0` ran; now each is
  the general protection fault (interrupt 13, the program counter at it) a
  CPU raises in a program. So are `in`, `out`, `ins` and `outs`, whose
  check (`gen_check_io`) Unicorn had taken out. An engine with a hook on
  `in` or `out` is a machine, not a program (`otw_vm::machine`), and runs in
  the ring its selectors say. Memory accesses and the
  registers the embedder writes are as before.

Licensed as the original (GPL-2.0 with LGPL parts; see COPYING).
- `uc.c`, `include/uc_priv.h`, `qemu/softmmu/cpus.c` (#368):
  `otw_watch_stop(uc, flag)` gives the engine a byte of the embedder's to
  watch (NULL: none; it returns the one watched before). `uc_emu_start`
  clears `stop_request` and `resume_all_vcpus` clears `exit_request`, so a
  `uc_emu_stop` from another thread after the embedder last looked at its
  own stop flag and before those lines was lost; `resume_all_vcpus` now
  looks at the flag after the clearing (a full barrier between) and stops
  at once if it is set.
- `uc.c`, `include/uc_priv.h`, `qemu/softmmu/cpus.c` (#410): `uc_emu_start`
  clears `stop_request`, starts the timeout's thread, and only then
  (`resume_all_vcpus`) clears `exit_request`. A thread descheduled for longer
  than the timeout in between lost the timeout's stop (its exit request was
  cleared), and code that loops for ever ran on; so did any other thread's
  `uc_emu_stop` in that window. `resume_all_vcpus` now also looks at
  `stop_request` after the clearing, and `uc_emu_stop` puts a write barrier
  between `stop_request` and `cpu_exit`'s `exit_request`. Tests only:
  `otw_before_start(uc, fn, data)` calls `fn(data)` as `resume_all_vcpus`
  begins, standing in for the thread being off its CPU there.
- `qemu/util/qemu-timer-common.c`, `uc.c` (#454): every engine runs
  `init_get_clock` as it starts, and it set the process-wide `use_rt_clock`
  to 0 and then, once `clock_gettime(CLOCK_MONOTONIC)` answered, to 1. A
  timeout thread of another engine that read the clock in between got the
  time of day (`gettimeofday`) instead of the time since boot, and its run,
  with a 60 s limit, was stopped as timed out within milliseconds. The flag
  is now set in one store; `_timeout_fn` compares the elapsed time signed,
  so a clock that goes back waits on instead of ending the run.
- `uc.c` (#424): `helper_uc_tracecode` skips an instruction's hooks once a
  stop was asked for (`stop_request`); it now also requests the exit
  (`cpu_exit`), so that the check after it leaves before the instruction
  runs, and the instruction runs with its hooks when the CPU goes on.
  `uc_emu_stop` from another thread sets `stop_request` first and the exit
  request after it: a CPU that reached a hooked instruction in between ran
  it without its hooks. OTW's API thunks are `ret` instructions whose hook
  makes the call: the call did nothing and returned with its arguments on
  the stack (32-bit Firefox ran its own stack). Tests only:
  `otw_ask_stop_only(uc)` sets `stop_request` alone, as that thread has
  done before its `cpu_exit`.
- `qemu/accel/tcg/cputlb.c` (#522): `get_page_addr_code_hostp` gives the
  RAM offset of the block mapped at the address, from its TLB entry
  (`addr + iotlb.addr`), as a store (`notdirty_write`) and `uc_invalidate_tb`
  find it. QEMU turned the host pointer back into a RAM offset
  (`qemu_ram_addr_from_host`: the most recently used block holding it, else
  the first in the list), which is the same only while no two RAM blocks
  share host memory. `uc_mem_map_ptr` lets them (OTW maps a 64-bit
  program's memory above 4 GiB and again in a window below): a translation
  was filed under the other block's offset, and neither the code's own
  stores nor dropping the range's translations reached it, so the old code
  ran on (SpiderMonkey's patched JIT code in 64-bit Firefox).
- `uc.c`, `include/uc_priv.h`, `qemu/exec.c`, `qemu/accel/tcg/cputlb.c`,
  `qemu/accel/tcg/translate-all.c` (#2739): a store through one mapping of
  host memory drops what was translated through its other mappings. Each
  mapping is a RAM block with offsets of its own and translations are filed
  under those, so a store found only the code run at its own address. A
  processor goes by the physical address, and on x86 a program need not
  flush: CoreCLR writes its code through a read-write view, runs it through
  a read-execute one, and calls FlushInstructionCache for a method but not
  for a jump stub it puts where a freed method was; the freed method's end
  ran instead of the stub (ILSpy, once coreclr.dll was too far from its code
  for a direct call). The engine keeps its RAM blocks sorted by host address
  (`otw_host_add`, `otw_host_remove`), `notdirty_write` looks for code in
  every block holding the bytes stored (`otw_host_next`) and marks the page
  dirty only when none has any, and `tb_gen_code` re-arms `TLB_NOTDIRTY` on
  the code's other mappings. It takes guest virtual and physical addresses
  for the same, as OTW has them. One engine only: another CPU's
  translations go as it next applies the process's changes, and only for
  code that was flushed or whose rights changed.
