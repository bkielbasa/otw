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

- `qemu/accel/tcg/atomic_template.h`: the exchange helpers (`xchg`, and so
  every `xchg` with memory) and the min/max read-modify-write helpers use host
  atomics; Unicorn had a plain load and store, so two CPUs could both take a
  lock built on `xchg`, or one CPU's store could be lost under another's.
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

- `build.rs` watches the sources in this crate (upstream looks three levels
  up, where it lives in its own repository): watching missing paths made
  cargo rebuild Unicorn on every run.

Licensed as the original (GPL-2.0 with LGPL parts; see COPYING).
