---
title: "VirtualAlloc at the address you asked for: how jemalloc gets an aligned chunk, and why a heap can't give it one"
date: 2026-12-08
issue: [172]
tags: [memory, kernel32, firefox, debugging]
description: "32-bit Firefox spun forever in its allocator's first chunk: OTW's 32-bit VirtualAlloc ignored the address it was given and handed out page-aligned heap blocks. Sharing the 64-bit reservation manager fixed it, and an honest VirtualQuery then exposed a missing NTDLL header page."
---

32-bit Firefox 161 on OTW got past its C runtime start-up and into `main`,
and then never did anything again. The API trace of a 150-second headless
run had 3.2 million calls in it, and after the first few thousand they were
all the same six:

```
VirtualAlloc(0x00000000, 0x00100000, MEM_COMMIT|MEM_RESERVE, PAGE_READWRITE) -> 0x00803000
VirtualFree (0x00803000, 0, MEM_RELEASE)
VirtualAlloc(0x00000000, 0x001ff000, MEM_COMMIT|MEM_RESERVE, PAGE_READWRITE) -> 0x00803000
VirtualFree (0x00803000, 0, MEM_RELEASE)
VirtualAlloc(0x00900000, 0x00100000, MEM_COMMIT|MEM_RESERVE, PAGE_READWRITE) -> 0x00803000
VirtualFree (0x00803000, 0, MEM_RELEASE)
... again, forever
```

The caller is mozglue's allocator, mozjemalloc, asking for its first 1 MiB
chunk. A chunk must be aligned to its size, 1 MiB, because jemalloc finds a
chunk's header from any pointer into it by clearing the low 20 bits.

## How jemalloc gets an aligned chunk from Windows

Windows has no "reserve N bytes aligned to M" call (before
`VirtualAlloc2`), so jemalloc's `pages_map_aligned` does it in three steps:

1. Ask for `size` bytes anywhere. If the address happens to be aligned,
   done.
2. Otherwise release it and ask for `size + alignment - page` bytes
   anywhere: some 1 MiB boundary lies inside that range.
3. Release that too, and ask for `size` bytes *at* that boundary. Another
   thread may have taken the range in between, so if the answer is not the
   address asked for, release it and start over.

```mermaid
sequenceDiagram
    participant J as mozjemalloc
    participant K as VirtualAlloc (OTW, before)
    participant H as process heap
    J->>K: VirtualAlloc(NULL, 1 MiB)
    K->>H: heap block, page-aligned
    K-->>J: 0x00803000 (not 1 MiB aligned)
    J->>K: VirtualFree(0x00803000, RELEASE)
    J->>K: VirtualAlloc(NULL, 2 MiB - 4 KiB)
    K-->>J: 0x00803000
    Note over J: the boundary inside is 0x00900000
    J->>K: VirtualFree(0x00803000, RELEASE)
    J->>K: VirtualAlloc(0x00900000, 1 MiB)
    Note over K: 0x00900000 is not one of my blocks:<br/>ignore it, take a heap block
    K-->>J: 0x00803000 (not what was asked for)
    J->>K: VirtualFree(0x00803000, RELEASE)
    Note over J: lost a race, try again (forever)
```

Step 3 only works if `VirtualAlloc` with an address means what it means on
Windows: reserve exactly there if the range is free, and fail with
`ERROR_INVALID_ADDRESS` if it is not. It never returns *another* address.

## Why OTW's answer was always 0x00803000

OTW has two implementations of `VirtualAlloc`. 64-bit processes get `vmem`,
a reservation manager written for 64-bit Firefox: reservations on the
64 KiB allocation granularity anywhere in the address space, at the address
the program names, with pages committed and decommitted inside them and
`VirtualQuery` describing free, reserved and committed ranges. 32-bit
processes kept an older scheme from OTW's Windows 95 days: a `VirtualAlloc`
block was a heap block, rounded to pages. An address was honoured only if
it fell inside a block handed out before; otherwise it was ignored.

So every request got the first free heap block, 0x00803000 (the heap
starts at 0x00800000), and jemalloc's step 3 could never succeed. Two
things were wrong, and either one breaks an allocator:

| | Windows | OTW 32-bit, before |
|---|---|---|
| `VirtualAlloc(NULL, ...)` base | multiple of 64 KiB | multiple of 4 KiB |
| `VirtualAlloc(addr, ...)`, range free | exactly `addr` rounded down to 64 KiB | first free heap block |
| `VirtualAlloc(addr, ...)`, range taken | `NULL`, `ERROR_INVALID_ADDRESS` | first free heap block |
| `VirtualAlloc(addr, MEM_RESERVE\|MEM_COMMIT)` inside a reservation | `NULL`, `ERROR_INVALID_ADDRESS` | the address (committed in place) |
| `VirtualQuery` on unreserved memory | `MEM_FREE` | committed read/write, one page |

`GetSystemInfo` had told the program `dwAllocationGranularity = 0x10000`
all along.

## The fix: one reservation manager for both

Nothing in `vmem` was 64-bit specific except where it puts large
reservations (above 2 GiB, which a 32-bit program that is not large address
aware must never see). So 32-bit processes now go through it too:
`VirtualAlloc`, `VirtualFree` and `VirtualQuery` are one implementation,
the heap-backed one is gone, and a 32-bit process's large reservations
start at the pool below 2 GiB.

Once Firefox got that far again (after the header page described
below), jemalloc's three steps went through once and ended with
its chunk at the boundary it asked for, 0x40100000. The whole start-up up
to xul.dll's next stop made 38 `VirtualAlloc` calls, against 3.2 million
API calls spent in the loop before.

Making the shared implementation stricter turned up a fourth difference,
in the table's fourth row. `vmem` treated `MEM_RESERVE|MEM_COMMIT` at an
address inside an existing reservation as "commit there". For jemalloc
that is dangerous rather than merely wrong: if another thread's reservation
covers the boundary, the allocator would be handed memory that is not its
own and would not know it. On Windows reserving what is reserved fails;
now it does on OTW too.

Unit tests pin each behaviour against an address space that, like the real
back ends, maps only where nothing is: a 32-bit reservation lands on
64 KiB even when the back end's first free page is not aligned; jemalloc's
reserve / release / reserve-at-the-boundary sequence gets the boundary;
asking for a taken range (or one inside the heap) fails with 487; commit,
decommit, release and `VirtualQuery` agree page by page; and a size that
wraps the 32-bit address space is refused instead of overflowing.

## The next thing an honest VirtualQuery showed

With the allocator fixed, the next run did not reach the allocator at all.
It stopped earlier, in mozglue, with an access violation reading
0xFFF00000, which is the handle OTW gives out for `ntdll.dll`:

```
GetModuleHandleW(L"ntdll.dll")     -> 0xFFF00000
[eh] access violation reading 0xfff00000 at 0x10017b16
```

The code there is mozglue checking a module's headers at its handle:
`MZ`, then `PE\0\0` at `e_lfanew`, then the PE32 magic 0x10B, then
`SizeOfImage >= 0x138`. 64-bit processes have a page of PE32+ headers at
NTDLL's, KERNEL32's and KERNELBASE's handles; 32-bit processes had nothing
mapped there.

Why did the old code never get here? An `InitOnce` callback earlier in
mozglue calls `NtQueryVirtualMemory` on the NTDLL handle and only goes on
if the answer says committed and accessible. The old 32-bit `VirtualQuery`
said "committed, read/write" for *any* address, so mozglue took a path
that allocated memory, and ran into the allocator loop first. The honest
answer, `MEM_FREE`, sent it down the other path, straight into the missing
headers. Either way the headers had to exist: 32-bit processes now get a
page of PE32 headers at each of the three handles.

```mermaid
flowchart TD
    A[mozglue start-up] --> Q{"NtQueryVirtualMemory(ntdll handle)"}
    Q -- "old 32-bit VirtualQuery:<br/>committed RW (for anything)" --> M[allocates] --> L[jemalloc chunk loop]
    Q -- "vmem: MEM_FREE<br/>(nothing mapped)" --> R["reads MZ at 0xFFF00000"] --> AV[access violation]
    Q -- "now: committed image headers" --> OK[checks pass, start-up goes on]
```

## What it teaches

- An allocator's correctness can hinge on a *failure*. jemalloc's aligned
  path is built on `VirtualAlloc(addr)` failing when the range is taken;
  an implementation that "helpfully" returns some other address turns a
  rare race into an infinite loop.
- Allocation granularity is part of the contract. `GetSystemInfo` saying
  64 KiB while `VirtualAlloc` returns 4 KiB-aligned addresses is the kind
  of inconsistency programs are entitled not to handle.
- A lie in one API keeps another bug hidden. A `VirtualQuery` that said
  "committed" everywhere steered mozglue away from the unmapped header
  page; fixing the lie is what found it.
