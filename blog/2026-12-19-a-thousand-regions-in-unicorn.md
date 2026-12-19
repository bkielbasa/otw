---
title: "A thousand regions in Unicorn: the cost everyone blamed was a quarter of it, the rest was a search in squares"
date: 2026-12-19
issue: [498, 491]
tags: [emulation, unicorn, qemu, performance, profiling, memory, dotnet]
description: "With about a thousand mapped regions, every uc_mem_map_ptr in Unicorn took 0.7 ms looking for a free RAM offset, and every map or unmap rendered the whole memory map again. Measured with timers where perf was not allowed, fixed with a sort and a batch; and Unicorn can give two regions the same RAM offsets."
---

Unicorn, the CPU emulator library built from QEMU's TCG, is usually given a
handful of memory regions. Give it a thousand and change them often, and
`uc_mem_map_ptr` and `uc_mem_unmap` become the most expensive calls in the
program. This is what they cost, where the time actually goes (not where
the stacks suggested), the changes to Unicorn that took a mapped and unmapped view from 10 ms to
1 ms per engine and a new engine's start from 110 ms to 2 ms, and a bug
found on the way that gives two regions the same RAM offsets.

## The symptom

OTW's headless runner can give every thread of a Windows program a Unicorn
engine and a host thread of its own. All engines map the same host memory,
and each applies the address-space changes the others make. ILSpy, a WPF
program on .NET 8, ran with it, but took 145 to 150 seconds where the same
test with the threads taking turns on one engine took 39.

.NET keeps JIT-compiled code write-xor-execute: to write code it maps a
second, writable view of the code's memory, writes, and unmaps the view.
Every compiled method is a view mapped and unmapped, and with an engine
per thread every engine has to follow. ILSpy has about 950 regions mapped
and 17 threads.

Stack samples of the waiting threads pointed at one place: QEMU's
`memory_region_transaction_commit`, with `generate_memory_topology`,
`render_memory_region` and `phys_page_set_level` under it. Unicorn commits
a memory transaction after every region added or removed, and a commit
renders the whole "flat view" of all regions and builds its lookup tree
anew, whatever the size of the change. So the plan wrote itself: make one
commit per batch of changes instead of one per change.

## Measuring before believing it

The build host allows neither `perf` (`perf_event_paranoid` is 4) nor
attaching a debugger to a running process. What it allows is a benchmark of the address-space
code alone, and a C compiler. The benchmark: two engines, a 256 MiB range
mapped in 64 MiB regions, 950 more regions, then a 64 KiB view mapped into
the big range and unmapped again, fifty times, on the first engine, the
second engine following.

| 950 regions | time |
|---|---|
| a new engine mapping everything | 108 ms |
| a view mapped and unmapped, on the engine doing it | 10.0 ms |
| the same, applied by another engine | 7.0 ms |
| closing an engine | 110 ms |

With 50 regions the same view costs 0.2 ms, so the cost is all in the
number of regions. To see where, each suspect got a pair of
`clock_gettime` calls around it and a static accumulator, printed when an
engine closes:

```c
static uint64_t otw_tm[16];
#define TM(i, code) do { uint64_t t0 = now_ns(); code; otw_tm[i] += now_ns() - t0; } while (0)
...
TM(0, memory_region_init_ram_ptr(uc, ram, size, ptr));
...
TM(1, render_memory_region(view, mr, int128_zero(), ...));
```

Both engines together, for the whole run (2822 commits):

| where | time | share |
|---|---|---|
| `memory_region_init_ram_ptr` (a region's RAM block) | 1279 ms | 71% |
| `render_memory_region` | 365 ms | 20% |
| building the dispatch tree (`flatview_add_to_dispatch`) | 98 ms | 5% |
| compacting it | 33 ms | 2% |
| everything else (TLB flushes, dropping translations, ...) | 30 ms | 2% |

The commits, the thing the stacks showed and the plan was about, were a
quarter. Nearly three quarters went into a function nobody had named:
giving a new region its RAM block.

## The search in squares

Every region of RAM in QEMU has a `RAMBlock` with an offset in one linear
"RAM address" space; translated code is filed under those offsets. A new
block needs a free range of offsets, and `find_ram_offset` finds the
smallest gap that fits:

```c
RAMBLOCK_FOREACH(block) {
    candidate = block->offset + block->max_length;
    /* Search for the closest following block and find the gap. */
    RAMBLOCK_FOREACH(next_block) {
        if (next_block->offset >= candidate) {
            next = MIN(next, next_block->offset);
        }
    }
    if (next - candidate >= size && next - candidate < mingap) { ... }
}
```

For every block it walks every block: with 950 of them, 900,000 steps,
about 0.7 ms, for each region mapped. QEMU proper has a few dozen RAM
blocks at most and never notices. Unicorn added a shortcut that puts a new
block after the last one, but only until the first block is ever freed
(`ram_list.freed`); from the first `uc_mem_unmap` on, every map pays the
full search. And unmapping part of a region is, in Unicorn, unmapping all
of it and mapping what is left on either side: two more searches.

```mermaid
flowchart TD
    A["a 64 KiB view mapped inside a 64 MiB region, then unmapped"] --> B["uc_mem_unmap (cut the hole)"]
    B --> B1["unmap the whole region: commit"]
    B --> B2["map the left part: find_ram_offset, commit"]
    B --> B3["map the right part: find_ram_offset, commit"]
    A --> C["uc_mem_map_ptr (the view): find_ram_offset, commit"]
    A --> D["uc_mem_unmap (the view): commit"]
    A --> E["uc_mem_map_ptr (fill the hole): find_ram_offset, commit"]
    B2 --> F["find_ram_offset: for each of n blocks, walk all n blocks"]
    B1 --> G["commit: render all n regions, each by walking the view from its start; build the dispatch tree of all of them"]
```

Six commits and four searches for one view, on every engine.

Closing an engine had the same shape: `memory_free` deletes the regions one
by one and each deletion commits, so an engine with 974 regions rendered
its shrinking map 974 times on the way out. A .NET thread pool starts and
retires threads all the time; each paid 108 ms to arrive and 110 ms to
leave.

## The fixes

**The search.** Copy the blocks' (offset, end) pairs into an array, sort it
by offset, and walk it once: the block that follows each block is the next
element. The same gap is chosen as before (the smallest that fits), in
n log n steps instead of n².

**The commits.** Two new calls, `otw_mem_begin(uc)` and
`otw_mem_commit(uc)`, bracket a batch. Inside a batch
`memory_region_transaction_commit` returns at once; the outermost
`otw_mem_commit` renders the view once. OTW wraps each of its own
operations in one: a view mapped into the big range (the cut and the
view), a view unmapped (the unmap and the fill), an engine catching up on
however many changes it is behind by, and a new engine mapping everything.

A batch is not just a skipped function call, because Unicorn's own map and
unmap code reads the flat view that is now out of date:

- `uc_mem_unmap` finds the region at an address with
  `address_space_translate`, through the flat view. A second cut in the
  same batch would find the region the first cut had already freed. Inside
  a batch the lookup uses Unicorn's own sorted list of mapped regions
  instead, which is kept current.
- A region unmapped in a batch cannot be freed yet: the old view's
  sections still point at it, and destroying the view reads them
  (`phys_section_destroy` looks at `mr->subpage`). Freed regions are
  parked on a list and freed after the commit.
- Nothing may read, write or run guest memory inside a batch. That is the
  embedder's promise, and the reason the batch is two explicit calls and
  not something lazy.

**The rendering.** `render_memory_region` puts each region into the view's
sorted list of ranges by walking the list from its start; a binary search
finds the place.

**Closing.** `memory_free` disables every region, commits once (the view
is then empty), and deletes them without commits.

```mermaid
sequenceDiagram
    participant O as embedder
    participant U as Unicorn
    Note over O,U: before: one view = 6 commits, 4 quadratic searches
    O->>U: otw_mem_begin
    O->>U: uc_mem_unmap (cut): 1 unmap, 2 maps, no commit
    O->>U: uc_mem_map_ptr (view): no commit
    O->>U: otw_mem_commit
    U->>U: render the flat view once, free the regions unmapped
    Note over O,U: after: one view mapped = 1 commit, 3 sorted searches
```

## Two regions at the same offsets

Reading the offset search closely enough to rewrite it turned up something
else. A test that asks every region for its RAM offset and asserts that no
two regions overlap failed before any region had been unmapped:

```
the region at 0x1400000 has RAM offsets 0x5000..0x8000, the one at 0x1200000 starts at 0x5000
```

Until the first unmap, Unicorn's shortcut (`find_ram_offset_last`) places
a new block after `ram_list.last_block`. But `ram_block_add` keeps the
list sorted by size, as QEMU does: a block larger than a page goes before
the first smaller one, and `last_block` is only updated when a block is
appended. Map a 20 KiB region, then a 556 KiB one, then anything: the list
still ends in the 20 KiB block, and the third region gets the offsets
right after it, the ones the second already has.

The search used after the first unmap has a quieter version of the same
thing. It takes each block's end, rounds it up to 256 KiB, and calls the
space from there to the nearest block *starting at or after that* free.
QEMU's blocks all start on such boundaries; Unicorn's packed ones do not,
so a block can start before the rounded offset and reach past it, and the
"gap" lies inside it. (This one is read from the code; the test covers
both paths but only the first was seen failing.)

Nothing crashes. Translated code is filed under RAM offsets, and a store
to a page drops the translations filed for that page, so two regions that
share offsets drop each other's translated code whenever one is written,
and writes to the other go through the slow path that looks for code to
drop. It costs time, in proportion to how unlucky the layout is, and shows
up as `tb_gen_code` in samples of a program that is not running new code.
The fixes: place a block after the highest offset given out so far, and in
the search take the block that follows in offset order.

## Results

The same benchmark, same host:

| 950 regions | before | after |
|---|---|---|
| a new engine mapping everything | 108 ms | 2.4 ms |
| a view mapped and unmapped, on the engine doing it | 10.0 ms | 1.06 ms |
| the same, applied by another engine | 7.0 ms | 0.63 ms |
| fifty views applied at once, per view | 6.1 ms | 0.11 ms |
| closing an engine | 110 ms | one rendering |

ILSpy's test with an engine per thread went from 135 to 150 seconds to 61
to 71 on a quiet host, and its CPU time from about 360 seconds to about
105. The same test with all threads on one engine takes 35 to 45.

Timings make poor regression tests, so the vendored Unicorn also counts:
full renderings of the view, and RAM blocks looked at by the offset
searches. The unit test maps and unmaps views with 50 and with 950 regions
and asserts the same number of renderings in both (two on the engine doing
it, one on an engine catching up, one for a backlog of twenty views, one
for an engine joining) and a number of blocks looked at that is linear in
the regions.

## What it teaches

- A stack sample that fits the theory is not a measurement. The commits
  were deep, recognisable stacks and matched what everyone knew about
  QEMU's memory API; the offset search is a leaf with an unremarkable
  name. A dozen lines of timers around the suspects, summed and printed at
  exit, gave shares that add up to the whole, and changed the plan.
- The vendored Unicorn (2.1) has three costs that grow with the number of mapped
  regions and are invisible with a few: every `uc_mem_map*` after the
  first unmap searches the RAM blocks in n²; every map, unmap or protect
  renders the whole flat view; `uc_close` renders it once per region. If
  you keep hundreds of regions, map big and seldom, or patch these.
- Code lifted out of the system it was written for keeps that system's
  assumptions. QEMU's offset search assumes aligned blocks and its list
  order assumes nobody asks for "the last block"; Unicorn added a shortcut
  that broke both, and nothing failed, because the only symptom of two
  regions sharing RAM offsets is lost translations. An invariant that only
  costs time when broken needs a test that states it.
- QEMU's memory API is transactional for exactly this reason
  (`memory_region_transaction_begin`/`commit` nest and commit once);
  Unicorn made `begin` a no-op and commits every time. Putting the batch
  back is easy only once the code between begin and commit stops reading
  the view it is about to replace.
