# Unicorn Engine (sys) for OTW

The `unicorn-engine-sys` 2.1.5 crate from crates.io, with changes so that
several Unicorn instances can run threads of one guest process at once over
shared host memory, and so that hooks can run guest code:

- `qemu/include/exec/exec-all.h`, `uc.c`: `curr_cflags()` returns
  `CF_PARALLEL` once `otw_set_parallel_cpus(1)` was called, so locked
  instructions (`lock cmpxchg`, `lock xadd`, ...) are translated to host atomic
  operations instead of plain loads and stores.
- `qemu/target/i386/mem_helper.c`: `cmpxchg16b` without 128-bit host atomics
  falls back to the unlocked helper instead of an atomic-step exit Unicorn does
  not implement.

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
