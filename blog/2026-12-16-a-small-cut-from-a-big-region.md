---
title: "A 64 KiB cut from a 3 GiB region: how one small unmap in Unicorn cost 40 ms on every CPU"
date: 2026-12-16
issue: [491, 522]
tags: [emulation, unicorn, qemu, performance, concurrency, locking, debugging, dotnet, firefox]
description: "Unicorn unmaps part of a region by unmapping all of it and mapping the rest back, flushing page by page. With a CPU per guest thread and a lock held while catching up, .NET's code views stalled ILSpy for good."
---

Unicorn, the CPU emulator library built from QEMU's TCG, lets you map
memory you own into a guest with `uc_mem_map_ptr` and take it away again
with `uc_mem_unmap`. How much an unmap costs is not in the API. It turns
out to depend not on how much you unmap, but on how big the region is that
you cut it out of. Combined with one emulated CPU per guest thread and a
lock held at the wrong moment, a 64 KiB unmap stopped a whole .NET
program.

## The symptom

OTW's headless runner can give every thread of a Windows program a Unicorn
engine and a host thread of its own (`OTW_PARALLEL_THREADS=1`). With it,
ILSpy (a WPF decompiler on .NET 8) never drew its window: after 9 minutes
there was no screenshot at all, the process sat at 100% of one host CPU,
and it never ended. Without parallel threads the same test passed in about
two minutes.

The program's last calls (OTW keeps each thread's last N API calls) showed
nothing alarming: the UI thread's last completed call was a
`MapViewOfFileEx` followed by `VirtualAlloc` of the view, and a dozen other
threads sat in `WaitForSingleObject`. Nobody was spinning in guest code.

## Getting host stacks without ptrace rights

The build host had `kernel.yama.ptrace_scope = 1` and no root, so `gdb -p`
could not attach, and `perf` was not allowed either. Yama's rule 1 still
lets a process trace its own descendants. So the test binary was started
under gdb instead of attached to:

```sh
gdb -q -batch -x cmds --args ./dotnet_ilspy-HASH --ignored --nocapture &
# later, from another shell, as often as samples are wanted:
kill -INT <pid of the test process, a child of gdb>
```

with `cmds` holding `run`, then `thread apply all bt 30` and `continue`
pairs. Each SIGINT stops the program and dumps every thread's stack.

## What the stacks said

Every guest thread's host thread was waiting for the process's lock
(OTW's "big lock" that serialises calls into its Win32 implementation),
the UI thread among them, at the entry of an API call. One thread held it,
and it was not running a call. It was in Unicorn:

```
tb_flush_jmp_cache            translate-all.c
memory_unmap                  memory.c
uc_mem_unmap                  uc.c
split_region                  uc.c
uc_mem_unmap                  uc.c
AddressSpace::sync            space.rs     <- apply other CPUs' changes
wait_holding                  sync.rs      <- right after taking the lock back
WaitForSingleObject
```

Thirty seconds later another waiting thread held the lock, in the same
place. The threads that had been waiting took turns at the lock, each
replaying the memory map changes it had missed, while the UI thread, the
only one with work to do, waited behind them.

## Why one unmap is expensive

Each engine has its own memory map, so OTW keeps a log of address-space
changes and every CPU applies the log before it runs guest code again. A
64-bit process's low 4 GiB are one big range of host memory (a "pool",
0x40000000 to 0xFFF00000, about 3 GiB) mapped once into every engine, so
that allocating is bookkeeping. A view of a file mapping placed inside that
range is a hole cut out of the pool, in every engine.

CoreCLR maps views a lot. Since .NET 7 it keeps JIT-compiled code
W^X: the code lives in a shared memory section mapped executable at one
address, and to write code into it the runtime maps a writable view of the
section, writes, and unmaps the view again. Compiling methods means mapping
and unmapping views, over and over.

Cutting a hole in Unicorn goes through `split_region`:

```mermaid
flowchart TD
    A["uc_mem_unmap(0x53FF8000, 64 KiB)"] --> B["split_region: the region holding it is 0x40000000..0xFFF00000"]
    B --> C["memory_unmap(whole 3 GiB region)"]
    C --> D["uc_invalidate_tb over 3 GiB: page_find for ~786k pages"]
    C --> E["for every page: tlb_flush_page, tb_flush_jmp_cache (2 x 64 entries)"]
    B --> F["map the left part back (0x40000000..0x53FF8000)"]
    B --> G["map the right part back (0x54008000..0xFFF00000)"]
    F --> H["memory_region_transaction_commit: rebuild the flat view of every region"]
    G --> H
```

The unmap of a whole region invalidates translations and flushes the TLB
page by page for the region, not for the 16 pages asked for. A benchmark of
OTW's address-space code alone, 20 holes cut out of the 3 GiB pool:

| | first CPU (cuts) | second CPU (applies) |
|---|---|---|
| one 3 GiB region | 818 ms | 720 ms |
| 64 MiB regions | 10 ms | 10 ms |

About 40 ms per cut, per engine. ILSpy had 17 engines. The work is linear
in the number of engines and in the number of views, and every engine does
all of it.

## Why it stopped rather than crawled

The cost alone made it slow. The lock made it stop. A waiting thread wakes
every second or so to look again; OTW's wait loop then did:

```mermaid
sequenceDiagram
    participant W as waiting thread (one of 13)
    participant L as process lock
    participant UI as UI thread
    W->>L: release, park up to 1 s
    W->>W: catch up on the change log (no lock)
    UI->>L: take, MapViewOfFile (a cut: one more change for everyone), release
    W->>L: take back (queued behind the others)
    Note over W,L: catch up AGAIN under the lock: every change made while it queued
    UI->>L: wants to take it for its next call
    Note over UI: waits for 13 threads, each replaying 40 ms per change
    W->>L: release
```

Each waiting thread's backlog was the changes made while it waited for the
lock, and it applied them holding the lock. The address-space record had
its own mutex, also held for the whole catch-up, so even the UI thread's
own change had to wait for it. Thirteen threads, each with a backlog of
cuts at 40 ms apiece, kept one host CPU busy around the clock, and the
thread making progress got the lock only rarely.

## The fix

Three changes, each pinned by a unit test:

1. **The pool is mapped as 64 MiB regions.** A cut now splits a 64 MiB
   region: 0.5 ms instead of 40 ms. (16 MiB was no better: past a point the
   cost is the flat-view rebuild, which grows with the number of regions.)
2. **A CPU applies the log without holding the record's mutex.** It copies
   the pending entries (they keep the memory they refer to alive), applies
   them, and only then records how far it got, so the memory is not freed
   under it and other CPUs can append meanwhile.
3. **A waiting thread catches up while it is parked, not after it takes the
   lock back.** Anything that touches guest memory under the lock already
   catches up first if it is behind, and so does the return to guest code;
   the unconditional catch-up after the wait was only ever cost.

With them, ILSpy's test passes with a CPU per thread (2 of 2, 11 and 12
minutes on a loaded 20-core host, against never finishing before).

## The catch: a flush that assumes one region

Splitting the pool broke something else, and only a measurement showed
it. With a CPU per thread, Firefox's start-up test failed 9 times in 12 on
the branch against 1 in 12 on the base, alternating runs on the same host:
access violations inside the JavaScript JIT's code, at pointers such as
`0xfffe00007b77cfc8` and `0xfff9000000000118`. Those are SpiderMonkey's
boxed values (the top bits are the type tag), dereferenced as if they were
addresses: code was running that no longer matched the data it was given.

Each emulated CPU keeps its own translations of guest code, so when one
thread rewrites code, every other CPU must drop its translations of those
bytes. OTW does that with `uc_ctl_remove_cache(start, end)`. Inside
Unicorn that call turns only `start` into its RAM offset (the `ram_addr_t`
QEMU indexes translations by) and then drops the translations of
`[offset, offset + (end - start))`:

```c
start = get_page_addr_code(env, start_addr);   /* the first address only */
end = start + len;
tb_invalidate_phys_range(uc, start, end);
```

That is right only if the guest range is one contiguous block of
Unicorn's RAM, which it is inside one region. Two regions next to each
other in the guest are two RAM blocks, and Unicorn places blocks wherever
a gap fits, more so once holes have been cut and remainders mapped back:

```mermaid
flowchart LR
    subgraph guest["guest addresses"]
        A["region A<br/>0x4000_0000 .. +64 MiB"] --- B["region B<br/>next 64 MiB"]
    end
    subgraph ram["Unicorn RAM offsets"]
        RA["A's block"] --- RX["some other block"] --- RB["B's block"]
    end
    A --> RA
    B --> RB
    F["flush A's last page .. B's first page"] -. "computed from A's offset + length" .-> RX
```

A flush crossing from A into B dropped translations in some unrelated
block and kept B's stale ones. The same function also runs when a region
is unmapped, and it has a second blind spot: it finds the first page
through the CPU's TLB, as if fetching code there. Where the TLB will not
let that page be fetched (OTW keeps data from running with a TLB fill
hook, and a JIT's pages are not executable while it writes them), the
lookup faults, the fault is swallowed, and nothing at all is dropped.

With one 3 GiB region the first problem almost never came up; with 48
regions of 64 MiB, flushes crossed a boundary often enough to matter.

The fix went into the vendored Unicorn: `uc_invalidate_tb` now looks the
range up in the sorted list of mapped regions, and drops each region's
part at that region's own RAM offsets, without the TLB. Two unit tests pin
it, each failing on the old function: code in the second of two adjacent
regions (with a third block placed between them in RAM) runs anew after a
flush that starts in the first; and code rewritten while its page is not
executable, flushed with the CPU stopped on that page, runs anew once the
page is executable again.

That halved the failures but did not bring them down to the base's rate.
The rest came from something the big region had been hiding. An x86 JIT
does not have to call `FlushInstructionCache`: the hardware keeps the
instruction cache coherent. SpiderMonkey makes its code writable, writes
it, and makes it executable again. Each emulated CPU notices its own
writes to translated code, but not another CPU's; OTW's protection change
flushed every CPU's TLB, which leaves the translations, and the blocks
chained straight to them, in place.

So why did the base mostly work? Because with the pool in one 3 GiB
region, every view cut (every `MapViewOfFile` there) unmapped the whole
region on every CPU, and the unmap dropped every translation in the pool.
Stale JIT code was wiped clean several times a second, by accident. Cut
the region into 64 MiB pieces and each cut drops one piece's
translations; the stale code elsewhere lives on.

```mermaid
sequenceDiagram
    participant J as JIT thread (CPU 1)
    participant O as other thread (CPU 2)
    J->>J: VirtualProtect(code, RW)
    J->>J: write new code
    J->>J: VirtualProtect(code, RX)
    Note over O: TLB flushed, old translation kept
    O->>O: jumps into the code: runs the OLD translation
    Note over J,O: before: a view cut nearby dropped all pool translations on every CPU, hiding this
```

The fix is to treat a change to code's protection as what it is in a
W^X JIT, the edge of a rewrite: every CPU drops its translations of the
range, through the same change log that carries unmaps.

With both fixes, the last measurement ran the branch and the base side
by side on the same host, 12 runs each: the branch failed 0 times, the
base 2 (a handled access violation still shows up in the log of some
passing runs on both sides; Firefox's own exception handlers deal with
it).

| Firefox start-up, a CPU per thread, 12 runs | failed |
|---|---|
| base (one 3 GiB pool region) | 1 and 2 (two sessions) |
| 64 MiB regions, nothing else | 4 (of 12) |
| 64 MiB regions + catch-up changes | 9 |
| + `uc_invalidate_tb` by region | 4-5 |
| + protection change drops translations on every CPU | 0 |

## What it teaches

- **In Unicorn (and QEMU's memory API under it), cost follows regions, not
  bytes.** Unmapping or changing the protection of part of a region rebuilds
  the whole region, and every map or unmap re-renders the flat view of all
  regions. If you map one huge region and then punch holes in it, map it as
  moderate chunks instead.
- **Check what an API assumes about the regions it is given.** Unicorn's
  `uc_ctl_remove_cache` takes a guest range but treats it as one block of
  its own RAM, found through the TLB. It is right for one executable
  region and quietly wrong across two, or when the first page may not be
  fetched.
- **A coarse flush can hide a missing fine one.** Dropping all of a huge
  region's translations on every unmap made a missing cross-CPU
  invalidation invisible; making the unmap precise exposed it. When an
  optimisation makes a cache flush narrower, look for whoever relied on
  the wide one.
- **Measure a "pure performance" change for correctness too.** The
  64 MiB regions passed every unit test; alternating runs of a real
  program on the base and the branch are what showed the stale code.
- **Replicated state multiplies every change by the number of replicas.**
  One emulated CPU per thread means one copy of the memory map per thread;
  a change that was cheap once is paid N times.
- **Do not catch up under the lock you queued for.** A thread that replays
  a backlog after acquiring a contended lock makes its own backlog the
  next waiter's wait: a convoy. Catch up before taking the lock, and let
  the work that truly needs fresh state catch up lazily.
- **ptrace_scope=1 is not the end of stack sampling.** You cannot attach
  to a running process, but you can start it as gdb's child and interrupt
  it with SIGINT as often as you like.
