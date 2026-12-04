---
title: "Running native ARM64 Windows programs and the App Center in EL0: separate float registers, .pdata opcodes, a 1 KiB Unicorn TLB, and GICv3 on Apple Silicon"
date: 2026-12-03
issue: [14]
tags: [arm64, kernel, pe, seh, win32]
description: "Bringing native 64-bit ARM64 Windows (0xAA64 PE32+) programs and OTW's App Center up in both Unicorn and bare-metal EL0t uncovered four places where Win64 x64 assumptions, Unicorn softmmu internals, and Apple Silicon HVF diverge sharply from AArch64 hardware."
---

Once OTW's kernel and desktop booted natively on `aarch64-unknown-uefi` in
[under 100 ms](2026-12-03-arm64-kernel-tso-and-caches.md), the next part of
issue #14 was running unmodified 64-bit ARM64 Windows (`0xAA64` PE32+) programs
and DLLs — both in the host Unicorn test runner (`otw-vm`) and in bare-metal
`EL0t` user mode across all cores — and bundling ARM64 builds of OTW's App
Center (`app-center-gui.exe`, `app-center.exe`, `otw-update.exe`) and the 16
`C:\OTW\*.EXE` guest programs via `llvm-mingw`.

On a 4-CPU Apple Silicon VM (`qemu-system-aarch64 -machine virt,gic-version=max,accel=hvf -cpu host -smp 4 -m 4G`),
OTW now reaches the desktop in 73 ms, loads the 3.4 MiB ARM64 App Center GUI
(`17,894` imports) in 13 ms, runs `SEH64.EXE` hardware-fault unwinding in 3 ms,
completes `40,026` synchronised calls across 5 SMP threads in `THREADS64.EXE`
in 109 ms, renders `FONTS.EXE`, `GLTRI.EXE`, and `D3D11TRI.EXE` side by side,
and preempts and terminates an infinite `b .` loop (`HANG.EXE`) from Task
Manager:

```
OTW kernel: 4 of 4 CPUs running (9 ms)
OTW kernel: shell ready in 2 ms (70 ms since start)
OTW kernel: desktop on the screen (73 ms since start)
OTW kernel: running C:\Program Files\App Center\app-center-gui.exe (64-bit, 1 modules, 17894 imports) after 13 ms of loading
...
OTW kernel: SEH64.EXE exited with 4660
OTW kernel: C:\OTW\THREADS64.EXE ran 109 ms, 40026 system calls, 5 threads
OTW kernel: THREADS64.EXE exited with 0
OTW kernel: DEP: DEPNX.EXE tried to run data at 0x50010000
OTW kernel: instruction abort from lower EL (EC=0x20, ISS=0xf) at 0x50010000 (0x50010000)
OTW kernel: DEPNX.EXE exited with 3221225477
OTW kernel: HANG.EXE was ended (1)
```

Getting every layer from PE loading and structured exception handling to `EL0`
preemption working cleanly turned up four architectural differences that an
x86/x64 Win32 implementation had never needed to separate.

## 1. AAPCS64 has two independent parameter banks — and `X0` is both argument 0 and return value

On Win64 x86-64, integer and floating-point arguments share a single positional
4-slot sequence (`RCX`/`XMM0`, `RDX`/`XMM1`, `R8`/`XMM2`, `R9`/`XMM3`), caller
stack frames reserve 32 bytes of shadow space above a pushed 8-byte return
address (`[RSP + 0x28]` for argument 5), and a function's return value (`RAX`)
is distinct from its first integer parameter (`RCX`).

Windows on ARM64 follows AAPCS64 instead:

- **Independent register banks:** the first 8 integer/pointer parameters go in
  `X0..X7` while the first 8 floating-point parameters go independently in
  `S0..S7` / `D0..D7` (`Q0..Q7`), only spilling to `[SP + 0]`, `[SP + 8]`, ...
  once their respective 8-register bank is exhausted (with no 32-byte shadow
  space and the return address in `X30`/`LR` rather than on the stack). Calling
  `ldexp(double x, int exp)` passes `x` in `D0` and `exp` in `W0` (not `W1` as
  `EDX` on x64); an OpenGL `iiiiffii` call like `wglUseFontOutlinesW` consumes
  `X0..X5` for its six integer/pointer arguments and `S0..S1` for its two
  `FLOAT` arguments rather than pushing arguments 5–8 onto the stack.
- **The `OTW_ThreadStart` `X0` collision:** when a process calls `CreateThread`,
  OTW starts the new thread at a synthetic `KERNEL32!OTW_ThreadStart` thunk
  with a start token so `DLL_THREAD_ATTACH` callbacks run in the new thread's
  context before `Resume` jumps to `lpStartAddress(lpParameter)`. On x64,
  `OTW_ThreadStart` placed `lpParameter` in `Resume.regs[2]` (`ECX`/`RCX`),
  leaving `RAX` untouched. On ARM64, the first boot of `app-center-gui.exe`
  faulted immediately on its background worker thread (`ldr x21, [x0]` at
  `0x1`): `X0` had carried the start token `1` into `OTW_ThreadStart`,
  `OTW_ThreadStart` wrote `lpParameter` into the x64 `ECX` slot (`X1`), and
  `apply_resume` never wrote `Resume.regs` back into `X0` — handing Rust's
  `thread_start(main: *mut c_void)` the token `0x1` instead of its boxed
  closure pointer.

Routing float arguments through separate `int_idx` / `float_idx` cursors across
OpenGL, UCRT, DirectWrite, GDI+, D3D11, and WASAPI (`memory.is_arm64()`), and
restoring `Resume.regs[0]` into `X0` in both the Unicorn and bare-metal ARM64
runners, brought multi-threaded Rust and C guests up cleanly.

## 2. Unwinding Windows ARM64 `.pdata` and `.xdata` in pure Rust

Windows ARM64 structured exception handling replaces x64's 12-byte `.pdata`
entries with 8-byte `IMAGE_ARM64_RUNTIME_FUNCTION_ENTRY` records (`BeginAddress`
plus a 32-bit `UnwindData` word). When `Flag != 0`, the entire canonical
prolog, body, and symmetric epilog are packed into those 32 bits (`CR = 0..=3`
unlinked/chained/leaf frames, saved `X19..X28` count `RegI`, saved `D8..D15`
count `RegF`, parameter homing `H`, and 16-byte `FrameSize`); when `Flag == 0`,
`UnwindData` points to an `.xdata` record with variable-length unwind opcodes
(`alloc_s/m/l`, `save_regp[_x]`, `save_fregp[_x]`, `save_lrpair`, `save_next`
pair chaining, `set_fp`, `add_fp`, `pac_sign_lr`, `end_c` fragment chaining),
epilog scopes, and an optional language handler RVA.

Three details in `src/kernel/unwind_arm64.rs` and `src/win32/seh64.rs` matter
when dispatching real MSVC / `llvm-mingw` `__try` / `__except` / `__finally`
frames against the `0x390`-byte `CONTEXT_ARM64`:

1. **`EstablisherFrame` is the caller's `SP` after unwinding** the current
   function's prolog — the exact opposite of x64, where `EstablisherFrame` is
   captured *before* unwinding the prolog (at the fixed stack or frame pointer).
2. **`__C_specific_handler` passes `FP` (`X29`), not `EstablisherFrame`, in `X1`:**
   LLVM and MSVC compile ARM64 SEH filter and `__finally` funclets to address
   parent locals relative to the parent's frame pointer `X29`. As
   `RtlVirtualUnwind` reverses `save_fplr` / `save_fplr_x`, it records the
   restored nonvolatile registers in the `0xA0`-byte `NonVolatileRegisters`
   array (`X19..X30` at indices `0..12`, `D8..D15` at `12..20`), and
   `__C_specific_handler` passes `NonVolatileRegisters[10]` (`X29`) in `X1`.
3. **`ControlPc = Pc - 2` on `CONTEXT_UNWOUND_TO_CALL`:** unwinding out of a
   `BL` / `BLR` leaves `Pc` at the return address (which can already sit at the
   first instruction *outside* a `__try` scope), whereas a synchronous hardware
   fault (`SEH64.EXE`'s null load at `0x40110c`) has `Pc` on the faulting
   instruction itself. Subtracting 2 bytes only on unwound call frames keeps
   both call-site scope matching and leaf fault matching exact.

## 3. Four Unicorn 2.1.5 traps on AArch64 and Apple Silicon

Before booting bare-metal `EL0`, every ARM64 guest (`HELLO64.EXE`, `SEH64.EXE`,
`THREADS64.EXE`, `FONTS.EXE`, `GLTRI.EXE`, `DEPNX.EXE`, and `app-center.exe`)
runs in `make test` through `src/kernel/cpu_arm64.rs` on Unicorn 2.1.5's
`Arch::ARM64` backend (`tests/arm64_guests.rs`, 6 integration tests in ~0.39 s).
Bringing that backend up exposed four emulator bugs and architecture quirks:

- **1 KiB sub-page TLB aliasing under DEP (`src/kernel/space.rs`):** Unicorn's
  x86 target uses `TARGET_PAGE_BITS = 12` (4 KiB), matching Windows page
  protection granularity. Unicorn's AArch64 target sets
  `TARGET_PAGE_BITS_MIN = 10` (**1 KiB** softmmu TLB entries) to support ARMv8
  sub-page permissions, passing `vaddr & ~0x3FF` into `UC_HOOK_TLB_FILL`.
  Returning `paddr = vaddr & !0xFFF` mapped sub-pages `+0x400`, `+0x800`, and
  `+0xC00` back onto `+0x000` whenever DEP was enabled; keeping `vaddr & !0xFFF`
  for the Win32 DEP lookup while returning `paddr = vaddr` preserved 1:1
  sub-page identity.
- **Clang 16+ silently disabling 64-bit atomics (`qemu/configure`):** Unicorn's
  configure probe tested 64-bit atomics with undeclared `__atomic_load_8` /
  `__atomic_exchange_8` calls. Modern Clang rejects implicit function
  declarations by default, which quietly left `CONFIG_ATOMIC64` unset and forced
  64-bit guest `ldaxr`/`stlxr` and `cas` loops onto `EXCP_ATOMIC` bailouts under
  `CF_PARALLEL`. Switching the probe to compiler-builtin `__atomic_load_n` /
  `__atomic_fetch_add` restored real host-atomic TCG codegen.
- **`CPACR_EL1.FPEN` and nested `SVC` callbacks:** Unicorn's Cortex-A57/max CPU
  reset leaves `CPACR_EL1.FPEN = 0`, trapping the very first NEON `movi v0.2d, #0`
  in UCRT/Rust startup as `EXCP_UDEF` unless `FPEN = 3` is set and cached TCG
  `hflags` are recomputed. And when an `SVC` (`UC_HOOK_INTR`) dispatches a Win32
  call that re-enters guest code (`WndProc`, `DllMain`, or an SEH filter),
  `cpu->exception_index` and `cpu->halted` must be cleared across the nested
  `uc_emu_start` return.
- **Apple Silicon `MAP_JIT` APRR desynchronisation (`tcg-apple-jit.h`):** on
  macOS ARM64, Unicorn's `JIT_CALLBACK_GUARD` toggles
  `pthread_jit_write_protect_np` around Rust hook callbacks without updating
  `uc->current_executable`, so a nested `uc_emu_start` or `tb_flush` inside a
  callback could return to JIT code with execute permission off (`SIGBUS`)
  until `uc->current_executable` was kept in lockstep.

## 4. Bare-metal `EL0t`, `ID_AA64*` `MRS` traps, and GICv3 on Apple Silicon HVF

Extracting OTW's architecture-independent bare-metal process machinery into
`baremetal/src/runner.rs` (`ArchProcess`) left `baremetal/src/arch/aarch64/`
with clean, focused user-mode entry, trap, and paging paths:

```mermaid
flowchart LR
    EL0["ARM64 Guest (EL0t): X18 = TEB, SP_EL0"] -- "svc #0/#1, Page/DEP Fault, MRS, IRQ" --> VEC["VBAR_EL1 (EL1h): 816-byte GPR + Q0..Q31 Frame"]
    VEC -- "Sync (slot 8)" --> STEP["aarch64/process.rs: Lockless / CoW / DEP / MRS / SEH / Win32"]
    VEC -- "IRQ (slot 9, GIC EOI first)" --> PRE["Preempt Check: WAKE_SGI / TERMINATIONS / Timer"]
    STEP -- "otw_enter_user (eret)" --> EL0
    PRE -- "sched::yield_now()" --> STEP
```

- **Nested callbacks without a TSS (`user.rs`, `vectors.rs`):** unlike x86-64,
  where every user-mode re-entry updates `TSS.rsp0` so a ring-3 -> ring-0 trap
  lands below the active kernel call stack, AArch64 traps from `EL0t` to `EL1h`
  automatically switch from `SP_EL0` to whatever `SP_EL1` was at `eret`. Saving
  a 208-byte callee frame on `SP_EL1` and chaining `Task::entry_rsp` lets
  `DispatchMessageW -> WndProc -> SendMessageW -> WndProc` nest arbitrarily
  across CPUs with zero per-CPU TSS state, while `X18` carries the Windows
  ARM64 TEB and `vectors.rs` zeroes `FPCR` on `EL1` entry so guest rounding
  modes never affect kernel code.
- **User-mode system instructions and `ring`/`rustls` CPU probing:** compiled C
  and Rust ARM64 binaries execute `DC ZVA` (cache-line zeroing in `memset`),
  read `CTR_EL0` and `CNTVCT_EL0`, and — inside `ring` / `rustls` when App
  Center or `otw-update.exe` opens an HTTPS connection — execute `MRS` reads of
  `ID_AA64ISAR0_EL1` (AES, SHA2, PMULL) and `ID_AA64PFR0_EL1`. The kernel sets
  `SCTLR_EL1.{DZE, UCT, nTWE, UCI}` (keeping `UMA = 0` so `EL0` cannot unmask
  `DAIF`), enables `CNTKCTL_EL1.{EL0PCTEN, EL0VCTEN}`, and emulates `EC = 0x18`
  `MRS` reads of `MIDR_EL1` and `ID_AA64*` registers with SVE and PAC bits
  masked out.
- **PAN-safe `FlushInstructionCache` and synthetic `0xAA64` built-in PEs:**
  because `ARMv8.1-PAN` faults if `EL1` touches a `TTBR0_EL1` user address
  directly, `AddressSpace::flush_instruction_cache` walks the process page
  tables and cleans each executable page through `DIRECT_BASE` (`dc cvau` +
  `dsb ish` + `ic ialluis` + `dsb ish` + `isb`). And OTW's built-in helper PEs
  (`CONHOST.EXE`, `CMD.EXE`, `MSIEXEC.EXE`, `RUNDLL32.EXE`) now emit a native
  `0xAA64` PE32+ stub (`ldr x16, #0x50; br x16`) on `aarch64` so console
  windows and Command Prompt run natively in `EL0t`.
- **The Apple Silicon `hvf` GICv3 trap (`irq.rs`):** when we clicked `HANG.EXE`
  to spin in `b .` (`0x14000000`) with zero syscalls and opened Task Manager to
  end it, Task Manager reported `CPU: 0%` and `HANG.EXE` kept spinning after
  `TerminateProcess`. Under `-machine virt,gic-version=max,accel=hvf -cpu host`,
  Apple M-series hardware reports `ID_AA64PFR0_EL1.GIC = 0` (Apple Silicon uses
  AIC, not GIC) even though QEMU's `virt` board exposes GICv3 redistributors in
  ACPI `MADT` and trap-emulates `ICC_*_EL1` in the hypervisor. Gating GICv3 on
  `ID_AA64PFR0_EL1.GIC` had sent `irq.rs` down the GICv2 MMIO path where no
  `GICC` exists (`WFI` still woke CPU 0 on pending PPIs without ever taking an
  IRQ). Trusting `MADT` (`gicd.version >= 3` / `GICR`) — and issuing GIC EOI
  *before* `user::leave` unwinds the IRQ stack frame on preemption — brought
  1 kHz timer preemption, CPU load accounting, and `HANG.EXE` termination to
  life across all 4 cores, cut `THREADS64.EXE`'s 5-thread SMP run from 369 ms
  to **109 ms**, and shaved boot-to-desktop down to **73 ms**.
