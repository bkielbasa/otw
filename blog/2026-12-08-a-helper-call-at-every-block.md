---
title: "A helper call at every block: putting QEMU's inline exit check back into Unicorn"
date: 2026-12-08
issue: [163, 147, 173]
tags: [unicorn, qemu, emulation, performance, profiling, concurrency, arm64, firefox, installer]
description: "After the store fixes, a sixth of Unicorn's time in an LZMA decoder went to one helper called at the start of every translation block, to ask whether anyone wanted the CPU to stop. QEMU asks that with two inline instructions. Putting them back made chained blocks three times faster and Firefox's unpacking 18% faster, and woke a lost-stop race on ARM64 hosts that Unicorn's empty memory barriers had always allowed."
---

OTW runs Windows programs on its own bare-metal kernel. For tests and
debugging it also has a headless runner on Linux, where the same Win32 code
runs programs on an emulated CPU: Unicorn, a library built from QEMU's
TCG. The [previous post](2026-12-07-every-store-on-the-slow-path.md) took
the unpacking of Firefox's full installer (a 7-Zip self-extractor) under
that runner from 262 s to 28 s by getting guest stores off Unicorn's slow
path. Its last profile still had one Unicorn function far ahead of the
rest. This post is about that one.

## The profile

`perf record` (cycles, user space) on three of OTW's real-program tests,
on mini2 (a Zen 3 build machine), with Unicorn as it was after #147:

| test | what the guest does | top Unicorn function | share |
|---|---|---|---:|
| `firefox_sfx_speed` | 7-Zip SFX unpacks 379 MB (LZMA) | `helper_check_exit_request` | **16.2%** |
| `firefox_setup_service` | the full Firefox install (unpack, NSIS install) | `helper_check_exit_request` | **11.9%** |
| `vlc_setup` | VLC's NSIS installer, then VLC's first start | `helper_check_exit_request` | **10.6%** |

In the unpacking, 74.1% of the samples were in translated guest code
(`[JIT]`) and 25.3% in the test binary, mostly Unicorn; the next Unicorn
functions after the helper were `load_helper` (2.2%) and
`helper_lookup_tb_ptr` (1.3%). One helper was two thirds of Unicorn's
share.

## What the helper is for

QEMU translates guest code in *translation blocks* (TBs): straight-line
runs of guest instructions that end at a branch. Translated blocks jump
straight to each other (*chaining*: a direct jump from the end of one
block's host code to the start of the next), so a loop in the guest can
run for ever without returning to QEMU's CPU loop. Something has to be
able to stop it: another thread that wants the CPU (in QEMU, the I/O
thread raising an interrupt; in Unicorn, `uc_emu_stop` from a hook, from
the timeout thread of `uc_emu_start`, or from another host thread; OTW
stops a CPU so to apply another guest thread's `VirtualFree` or to end a
process).

The mechanism is a counter in the CPU state, `icount_decr`. `cpu_exit()`
sets its high half to -1, which makes the 32-bit value negative. Every TB
starts by checking it. In QEMU (`gen_tb_start` in
`include/exec/gen-icount.h`) that check is two TCG ops:

```c
tcg_gen_ld_i32(count, cpu_env, offsetof(ArchCPU, neg.icount_decr.u32) -
                               offsetof(ArchCPU, env));
tcg_gen_brcondi_i32(TCG_COND_LT, count, 0, tcg_ctx->exitreq_label);
```

and at the end of the block, `gen_tb_end` places the label before
`exit_tb(tb, TB_EXIT_REQUESTED)`. On an x86-64 host that is a `mov` from
memory relative to the env register, a `test`, and a `jl` that is never
taken, about one cycle.

Unicorn replaced it with a call:

```c
static inline void gen_tb_start(TCGContext *tcg_ctx, TranslationBlock *tb)
{
    TCGv_ptr puc = tcg_const_ptr(tcg_ctx, tcg_ctx->uc);
    TCGv_i32 tmp = tcg_const_i32(tcg_ctx, 0);
    // Unicorn:
    //    We CANT'T use brcondi_i32 here or we will fail liveness analysis
    //    because it marks the end of BB
    if (tcg_ctx->delay_slot_flag != NULL) {
        tcg_gen_mov_i32(tcg_ctx, tmp, tcg_ctx->delay_slot_flag);
    }
    gen_helper_check_exit_request(tcg_ctx, puc, tmp);
    ...
}
```

The reason is in the comment: on MIPS and SPARC (branch delay slots) the
block can start with a value in a TCG temporary (`delay_slot_flag`) that
has to survive the check, and a branch ends a TCG basic block, after which
ordinary temporaries are dead. The helper takes the flag as an argument and
does not exit inside a delay slot. The cost is paid on every target, every
block: a call from translated code means materialising the two constant
arguments, saving the caller-saved host registers TCG is using, the call,
the helper's own load and compare, and the return.

```mermaid
flowchart LR
    subgraph before["before: every TB"]
        direction TB
        B1["movabs rdi, uc<br/>xor esi, esi"] --> B2["call helper_check_exit_request"]
        B2 --> B3["helper: load icount_decr,<br/>compare, return"]
        B3 --> B4["guest instructions"]
    end
    subgraph after["after: every TB (x86, AArch64 guests)"]
        direction TB
        A1["mov eax, [rbp - off]  (icount_decr)<br/>test eax, eax"] --> A2{"jl exit"}
        A2 -- "never, unless asked" --> A4["guest instructions"]
        A2 -. "exit request" .-> A5["exit_tb(tb, TB_EXIT_REQUESTED)<br/>at the TB's end"]
    end
```

## How much the call costs on its own

A guest loop of two blocks that jump to each other (`add eax, 1; jmp B` /
`add ebx, 1; cmp ebx, N; jne A`, and the same on AArch64), 200 million
blocks, Unicorn alone, on this PC:

| | x86 guest | AArch64 guest |
|---|---:|---:|
| helper at every block | 378 to 722 ms (1.9 to 3.6 ns/block) | 375 to 381 ms (1.9 ns/block) |
| inline check | 115 to 124 ms (0.6 ns/block) | 114 to 121 ms (0.6 ns/block) |

A block of two instructions took about three times as long with the call
as without it. Real code has longer blocks, so the share is smaller, but
LZMA's decoder is a tight loop of short blocks (bit decoding: a compare,
a branch).

## What the helper did besides exiting

The helper was not only a check. When it saw a request it:

1. restored the guest PC to the block's start (`cpu_loop_exit_restore`:
   longjmp to the CPU loop after looking up the guest PC for the host
   return address; at a block's first instruction, that is the TB's PC);
2. unless a hook had set the PC itself (`uc_reg_write` of the PC sets
   `skip_sync_pc_on_exit`), in which case it left the PC alone;
3. cleared `tcg_exit_req`, and made the JIT region writable again for the
   outermost `uc_emu_start` on Apple Silicon (`tb_exec_unlock`).

The first point matters more than it looks. A chained jump does not
write the guest PC, on x86 or AArch64: `gen_goto_tb` emits the
`goto_tb` first and the store of the PC after it, for the case the jump
is not (yet) patched. The PC in the CPU state is
whatever was last stored, often the start of an earlier block. If the
check exits without setting it, emulation resumes at the wrong place.

QEMU handles that in `cpu_tb_exec`: when the TB returns with
`TB_EXIT_REQUESTED`, it calls `synchronize_from_tb` (PC = TB's start).
Unicorn's `cpu_tb_exec` still has that code, but guarded by conditions
from Unicorn 1 (no `UC_HOOK_CODE` installed, no memory error pending, no
`quit_request`) that the helper did not have. OTW always has code hooks
installed (they implement the API thunks), so that path would have left
the PC stale.

## The fix

On x86 and AArch64 guests (no delay slots), OTW's Unicorn now emits QEMU's
inline check in `gen_tb_start` and sets the exit label in `gen_tb_end`.
Other targets keep the helper. In `cpu_tb_exec`, a `TB_EXIT_REQUESTED`
exit on those two targets does what the helper did: the PC is set to the
TB's start unless `skip_sync_pc_on_exit` is set (then the flag is
cleared), and `tcg_exit_req` is cleared. `cpu_tb_exec` already unlocks the
JIT region after every TB. The rest is QEMU's normal path:
`cpu_loop_exec_tb` sees the exit, does not chain the block, and
`cpu_handle_interrupt` sees `exit_request` and returns to Unicorn's loop.

The worry in Unicorn's comment (liveness) does not apply here: on these
targets nothing is written to a TCG temporary before the check. The block
hook, which Unicorn emits before `gen_tb_start`, passes its arguments as
constants to a helper call.

```mermaid
sequenceDiagram
    participant S as stopper (hook, timeout or other thread)
    participant T as translated block B
    participant L as cpu_tb_exec / CPU loop
    participant U as uc_emu_start
    S->>S: uc_emu_stop: cpu_exit sets icount_decr.high = -1
    Note over T: chained from block A, PC not written (AArch64)
    T->>T: load icount_decr, negative
    T->>L: exit_tb(B, TB_EXIT_REQUESTED), no guest instruction run
    L->>L: skip_sync_pc_on_exit? no: PC = B.pc
    L->>L: tcg_exit_req = 0, do not chain
    L->>U: exit_request: back to the loop, stop_request: return
    Note over U: uc_emu_start(PC) later resumes at B's first instruction
```

## The stop that got lost on the Mac

The unit tests below passed on Linux. On the user's Mac (Apple M5, an
ARM64 host: Unicorn's TCG emits AArch64 host code there), one run of the
suite hung for hours. Run one at a time with a time limit, 150 times each,
the AArch64 guest's timeout test hung **4 times in 150** with the inline
check and **0 in 150** with master's helper. macOS's `sample` of a hung run
showed the test thread entirely in two JIT addresses, 0x300000300 and
0x300000480: the two chained blocks, going round. The timer thread of
`uc_emu_start` was gone. It had already called `uc_emu_stop`.

So the stop had been made and then forgotten. `cpu_exit` writes three
fields, and the CPU thread reads them in another order:

```c
// the stopper (uc_emu_stop -> cpu_exit)     // the CPU thread
uc->stop_request = true;                     // TB: load icount_decr: -1, exit
cpu->exit_request = 1;                       // cpu_handle_interrupt:
cpu->icount_decr_ptr->u16.high = -1;         //   icount_decr.high = 0;
                                             //   if (cpu->exit_request) ... // reads 0
```

QEMU has `smp_wmb()` between the last two stores and `atomic_mb_set` for
the clear, and the comment about them is still in Unicorn's
`cpu_handle_interrupt`. But Unicorn defines `smp_mb`, `smp_wmb`, `smp_rmb`
and even `barrier()` as nothing (*"we do not really support multiple CPUs,
so we dont care"*). On x86 hosts (TSO: stores become visible in order)
that mostly holds. On ARM64 the `-1` can become visible before
`exit_request = 1`. The CPU thread then sees the request in the block,
clears it, reads a stale `exit_request` of 0, and goes back into the
chained blocks, which will never look at anything but `icount_decr`
again:

```mermaid
sequenceDiagram
    participant S as timer thread (uc_emu_stop)
    participant M as memory as the CPU thread sees it
    participant C as CPU thread
    S->>M: exit_request = 1 (still in the store buffer)
    S->>M: icount_decr.high = -1 (visible first: no barrier)
    C->>M: TB start: icount_decr < 0, exit_tb(REQUESTED)
    C->>M: cpu_handle_interrupt: icount_decr.high = 0
    C->>M: read exit_request: 0 (the old value)
    C->>C: no exit: back into the chained blocks
    Note over S,M: exit_request = 1 arrives, too late:<br/>no block checks it, icount_decr stays 0
    Note over C: runs for ever
```

The race was there before, with the helper. It slept because the
helper's path from seeing the request to reading `exit_request` was long:
`cpu_loop_exit_restore` searches the TB's instruction table and
`siglongjmp`s back to the CPU loop. That is enough time for the store
buffer to drain. The inline exit returns straight to the loop.

The fix is QEMU's own: `cpu_exit` has a release fence before it stores
the `-1` (so `stop_request` and `exit_request` are visible first), and
`cpu_handle_interrupt` has a full fence after clearing it and a read
fence after it reads `exit_request`. Unicorn's macros are empty, so these
are OTW's own: `__atomic` fences with GCC and Clang, and `_mm_mfence` or
`__dmb` with MSVC (the Windows build). With them: **0 hangs in 300 runs**. The
timeout tests now run 100 timeouts of 2 ms each, with a rescuer thread
that stops the engine every 2 s. A lost stop then makes a run take far
longer than its timeout and the test fails (5 runs in 40 without the
fences) rather than hanging the suite.

## A second, smaller one: re-arming the TLB

The profile of the full install (`firefox_setup_service`, which
translates more code than the unpacking) then had
`tlb_reset_dirty_by_vaddr` at the top with **2.5%**. #147 added it: when a
block is translated on a page that stores had made *dirty* (writes go
straight to memory, not through the slow path that invalidates
translations), the page's TLB entries get their `TLB_NOTDIRTY` flag back.
It did so by scanning *every* entry of the TLB, for every MMU index,
for every block translated.

QEMU's softmmu TLB is direct-mapped: the entry for a virtual page can only
be at one index (`tlb_index`: the page number masked by the table size),
or in the 8-entry victim TLB. So the function now looks at the slot of
each page of the block (one, or two for a block that crosses a page) and
at the victim TLB, instead of a few thousand entries. After that it is
below 0.3%.

## Numbers

The same three tests on mini2, run one after another with the same
binaries apart from Unicorn (mini2 was also running other jobs):

| test | before | inline exit check | and TLB re-arm by index |
|---|---:|---:|---:|
| `firefox_sfx_speed`: unpacking 379 MB | 34.1 s | 28.2 s | **27.8 s** (-18%) |
| `firefox_setup_service`: full Firefox install | 54.5 s | 48.2 s | **47.0 s** (-14%) |
| `vlc_setup`: VLC install, then a fixed 60 s+ of VLC's first start | 164.6 s | 161.2 s | **160.4 s** |

The profile of the unpacking has turned further: translated guest code
went from 74.1% of the samples to **88.3%**, Unicorn and OTW from 25.3%
to 10.9%. The top Unicorn functions are now `load_helper` (2.8%, loads that
miss the TLB), `helper_cc_compute_c` and `helper_lookup_tb_ptr` (1.4%
each: x86 flags computed lazily, and indirect jumps looking up their
target), all as in QEMU itself.

What is left in the VLC and install profiles that is OTW's own: every API
call reads `OTW_FAIL_API` from the environment (`getenv` walking the
environment with `strncmp`: together up to 1.8%), filed as #173.

## Keeping it

Unit tests of OTW's Unicorn alone, for both guests (`src/kernel/cpu.rs`,
`src/kernel/cpu_arm64.rs`), on the two-block loop above:

* another host thread calls `uc_emu_stop` every 0.5 ms while the loop
  runs 20 million times; after each stop the PC must be at the start of
  block A or B, with the counters as that block's start has them
  (`eax == ebx` at A, `eax == ebx + 1` at B), and resumed from there the
  loop must end with exactly N in both: no instruction run twice or
  skipped;
* a block hook that stops every 333rd block: the PC is that block's start,
  none of its instructions ran, and the counts come out exact;
* a block hook that moves the PC elsewhere (as OTW's API thunks return to
  their caller): the block does not run, the code at the new PC does;
* `uc_emu_start`'s timeout ends a block that jumps to itself, and the
  endless two-block loop (100 times, 2 ms each), at a block's start and
  within 500 ms; resumed, the loop goes on.

Run against a build that leaves out the PC update in `cpu_tb_exec`, the
stop tests fail on both guests and the AArch64 timeout test fails (stopped
at an address that is not a block's start; the x86 one, then with three
runs, happened to stop where the stale `eip` was right). Against a build that
ignores `skip_sync_pc_on_exit`, the PC-moving hook tests fail.

## What it teaches

* A helper call is not "a function call": in translated code it is the
  call plus everything the register allocator has to put back around it.
  At a block's start, on every block, it was a sixth of the run.
* When a fork swaps a fast mechanism for a general one to fix one case
  (here: branch delay slots), the cost lands on every case. Restoring the
  fast path only where the special case cannot occur kept both.
* Making a path faster can wake a race that its slowness hid. Unicorn's
  empty memory barriers were harmless while the exit went through a
  table search and a longjmp; with two instructions, an ARM64 host lost
  one stop in forty. Run cross-thread tests many times, on a weakly
  ordered host too, and make a lost wake-up fail a test, not hang it.
* The check's *side effects* are the hard part. The exit itself is two
  instructions; setting the guest PC correctly when chained blocks do not
  write it is what the tests have to pin down.
