---
title: "Who takes the heap's lock: a million allocations a second, and most of them were a DLL's name in lower case"
date: 2026-12-12
issue: [390]
tags: [kernel, memory, performance, profiling, concurrency, locking, d3d11, firefox]
description: "While Firefox's WebRender drew, OTW's kernel heap took well over a million calls a second through one spin lock. Counting the allocations by the kernel work that made them showed the draw's own per-triangle buffers, but mostly the dispatch of every system call: argument lists and lower-cased DLL names, made on the heap before the function did anything."
---

OTW's kernel has one heap, and the heap has one spin lock. Every `Vec`,
`Box` and `String` the kernel makes, on any processor, goes through it.
The previous round (#382) added two counters to the kernel's profile
report: how many allocations and frees the heap served in the last 10
seconds, and how many of them found the lock taken. While Firefox's
WebRender drew the WebGL cube page on a 4-CPU VM, the report said:

```
[profile] heap: 377 blocks on the ordered free list; 13708237 allocations and frees, 1928007 found the heap's lock taken
```

That is 1.4 million heap calls a second (the earlier run in #390's
report had 2.4 to 3 million), and 8 to 14% of them found another
processor holding the lock. A spin lock that four processors keep
taking is also a cache line bouncing between them: every allocation
moves it, whether or not it waits.

The two ways out are the usual ones: make fewer calls, or give each
processor its own cache of small blocks so that most calls never touch
the shared lock. The second is the bigger change, and it hides the
callers instead of fixing them, so the first question was who makes the
calls.

## Counting by who asked

A sampling profiler was already there (OTW_PROFILE): at each timer
interrupt it notes what each processor was doing, and the kernel tags its
work as it goes. A system call is tagged with its name
(`USER32.dll!PeekMessageW`), the pixel stage of a split draw with
`d3d11 pixels`, the desktop's drawing with `[desktop draw]`. The tag is
a word in the running task, readable from anywhere without a lock.

The heap now uses the same tag. Every eighth allocation is counted in a
fixed table by (tag, size rounded up to a power of two):

```mermaid
flowchart LR
  A["alloc(layout)"] --> L["take the heap's lock<br/>(count: taken or waited)"]
  L --> S{"8th allocation?<br/>(profile on)"}
  S -- no --> H["serve it"]
  S -- yes --> T["tag = running task's tag"]
  T --> K["key = (tag, size class)"]
  K --> P["probe the table:<br/>claim a free slot with a CAS,<br/>or find the key's slot"]
  P --> C["count += 1 (atomic)"]
  C --> H
```

The table cannot allocate (it is called from the allocator) and cannot
take a lock (it is called with the heap's lock held, from any
processor). It is 4096 slots of atomics: a slot is claimed for a key
with a compare-and-swap, its count is added to atomically, and a key
that finds no slot within 64 probes is counted as lost.

The first version kept the keys forever. Every system call has its own
tag, so after Firefox's start the 512 slots it had then were full of
calls made once during start-up, and 820,000 of the samples in each 10
seconds were "lost". Now a key that was not counted in the last report's
window gives its slot up when the report reads the table.

The second mistake was subtler. The sample was taken when the heap's
call counter, which counts allocations and frees together, was a
multiple of 8. Code that allocates and frees in a fixed pattern (two
allocations, two frees, over and over) puts the same kind of call on
each multiple of 8, and whole callers disappeared from the sample. The
sample now counts allocations alone.

With both fixed, a steady 10 seconds of the cube page looked like this
(sizes are the share of that work's allocations):

```
[profile] heap allocations by work (~7425616 counted one in 8, 0 lost):
  d3d11 pixels ~1215968 (<=128 B 17% <=16 B 14% <=256 B 13%),
  kernel32.dll!GetQueuedCompletionStatus ~486328 (<=16 B 38% <=8 B 23% <=32 B 14%),
  USER32.dll!PeekMessageW ~465264 (<=16 B 70% <=8 B 12% <=32 B 6%),
  d3d11.dll!D3D_Context_DrawIndexedInstanced ~325552 (<=128 B 20% <=32 B 17% ...),
  d3d11.dll!D3D_Texture2D_Release ~291768 (<=8 B 54% <=16 B 32% ...),
  d3d11.dll!D3D_ShaderResourceView_GetDesc ~273368 (<=8 B 46% <=16 B 34% ...),
  d3d11.dll!D3D_ShaderResourceView_GetResource ~261816 (<=8 B 47% <=16 B 36% ...),
  wait: pipes ~223016 (<=128 B 45% <=256 B 36% <=512 B 13%),
  api-ms-win-crt-math-l1-1-0.dll!powf ~207264 (<=32 B 38% <=4 B 30% ...),
  KERNEL32.dll!WriteFile ~206632 (<=16 B 51% <=8 B 26% ...),
  ...
```

Two things stand out. The draws' own work is the biggest single tag,
but it is less than a fifth of the total. The rest is spread over
dozens of system calls, and nearly all of them allocate blocks of 8 and
16 bytes. `ShaderResourceView::GetDesc` copies a structure into the
program's memory; it has no reason to allocate anything. Something on
the way to every function did.

## The draws

A WebRender draw is an instanced draw: one quad, drawn a few hundred
times with different per-instance data. OTW's software Direct3D 11 ran
the vertex stage instance by instance, and for each one made a new
vertex cache (a `HashMap`), a new shader invocation (half a dozen
`Vec`s for its registers), a new list of primitives, and each shaded
vertex twice (once for the cache, once for the triangle). Then the
pixel stage, in each band a triangle touched, copied the triangle's
flat values into a `Vec` and allocated another `Vec` for the
interpolated values of its fragments.

The library's tests run on a test heap (`TestHeap`), which now
also counts each thread's allocations, so a test can pin how many a
piece of work makes. Drawing WebRender's image shader as 20 and as 120
instances of one quad, on one processor:

| allocations | before | after |
|---|---|---|
| an instance (vertex and pixel stages) | 39.0 | 6.0 |
| a triangle rasterized in a band | 2 | 0 |

The six that are left are the copies of the instance's two triangles'
corners, which the pixel stage takes as `Vertex` values with their own
`Vec` of outputs. The cache, the invocation and the primitive list are
made once per draw now, a shaded vertex's memory is reused from one
instance to the next, and the fragment values live on the stack (128
floats, more than a pixel shader can take in; past that, the heap).

## The system calls

Then the 8 and 16 byte blocks. A test that makes one 64-bit
`GetTickCount` call through the subsystem's dispatch, with the test heap
printing a backtrace for each allocation, found ten of them, and none in
`GetTickCount` itself:

```mermaid
sequenceDiagram
  participant P as program
  participant K as kernel (system_call)
  participant D as subsystem dispatch
  participant F as GetTickCount
  P->>K: call through the import thunk
  K->>K: args: Vec<u64> (8 B a slot)
  K->>D: Args::new: + Vec<u32> (4 B a slot)
  D->>D: api_set_host: dll.to_ascii_lowercase()
  D->>D: audio::arg_count: stem(dll): 2 Strings
  D->>D: d3d11::handles: dll.to_ascii_lowercase()
  D->>D: copy of the name, ImportName of the copy
  D->>D: 32-bit arguments: Vec<u32>
  D->>D: ole::arg_count, cryptapi::serves: lowercase again
  D->>F: GetTickCount
  F-->>P: value
```

Each module that serves some DLL's functions asks "is this my DLL?", and
each one lowered the name to compare it, on the heap. The dispatch goes
through them in order until one says yes, so a call to a function near
the end of the list paid for every one before it. The W functions of
USER32 (`PeekMessageW`, `PostMessageW`, `DispatchMessageW`) are served by
wrapping the A function, which looks the A function up again, so they
went through the chain three times: 30 allocations for one
`PeekMessageW`.

The fixes are small:

- a system call's arguments are read into an array on the stack, and
  `Args` keeps up to 16 of them inline (more spill to the heap);
- `AsciiLower` lowers a DLL name into a 64-byte buffer on the stack, and
  the five places that lowered one per call use it;
- the 64-bit path borrows the function's name instead of copying it,
  passes the import's own `ImportName` on unless the function has an
  alias, and builds the 32-bit arguments in a stack buffer.

`GetTickCount` now makes no allocation of its own, and `PeekMessageW`
four (the wrapped A function's lookups still build an `ImportName` from
its name). A unit test pins both.

## On the VM

Two images, built from the same tree with and without the five changes
(the sampling counted in both), booted side by side on the same host:
4 CPUs, 6 GB, KVM, Firefox with its GPU process and hardware WebRender
on OTW's software Direct3D 11, the WebGL cube page. Medians of the last
30 windows of 10 seconds each, after Firefox had settled:

| per 10 s | before | after |
|---|---|---|
| heap calls (allocations and frees) | 15.75 M | 9.81 M (-38%) |
| allocations (sampled, scaled up) | ~7.7 M | ~4.8 M |
| calls that found the lock taken | 1.41 M (9.0%) | 0.76 M (7.7%) |
| processors idle | 18.2% | 18.3% |
| draws | 2140 | 2184 |
| frames presented | 132 | 124 |

```mermaid
xychart-beta
  title "Heap calls per 10 s while WebRender draws (millions)"
  x-axis ["before", "after"]
  y-axis "millions" 0 --> 18
  bar [15.75, 9.81]
```

The heap now takes 6 million fewer calls every 10 seconds, and the lock
is found taken half as often. The frames did not get faster: draws and
frames per 10 s are the same within the runs' own spread (frames ranged
123-141 before and 114-136 after, both drifting down over the run).
The processors that were idle stay idle: the heap was a cost on every
processor, not the thing they waited for. That is still worth having:
the time each call spent on the lock is now spent on the draw, and the
next profile shows the next problem without this one in front of it.

What is left (#394): the pixel stage sets up about 30 small structures
per band, the Direct3D 11 COM methods still resolve their slot's name
on every call, the W functions wrapped around their A functions look
the A function up by an owned name, and the waits build their lists of
objects on the heap. A per-processor cache of small blocks in the heap
is the answer for whatever of that cannot be avoided.

## What it teaches

- **Ask who, not how much.** The heap's call counter said there was a
  problem. Tagging each allocation with the work it was made for said
  where, and the answer was mostly not the code that was being looked
  at. The draws were the most visible work, but a fifth of the
  allocations.
- **Small costs on a path everybody takes add up.** No single lower-case
  copy of a DLL name matters. Ten of them on every system call, from
  every thread of four processes, were most of the heap's traffic.
- **Check the sampler too.** A table that filled up at start-up and a
  sample that fell in step with an alloc/free pattern both gave
  confident, wrong answers. A sampled count needs its own losses
  reported, and its sampling must not line up with the thing measured.

## Tests

None of these needs a VM:

- `kernel::heap`: the sample table counts by tag and size, gives the
  slots of keys not counted since the last report back, counts a key in
  two slots once, reports what does not fit as lost, and counts from
  several threads at once.
- `kernel::sized`: the test heap counts each thread's allocations.
- `kernel::syscall`: `Args` keeps up to 16 arguments without
  allocating, and more on the heap.
- `win32::raster`: a triangle rasterizes without allocating, up to 128
  values, and with more still draws.
- `win32::d3d11::pipeline::webrender`: an instance of an instanced draw
  allocates its six corners and nothing else, for each of WebRender's
  three shaders; the pixels stay the same, byte for byte.
- `win32`: a DLL's name is lowered without allocating, and
  `api_set_host` and `d3d11::handles` allocate nothing.
- `win32::x64`: `GetTickCount` and `WakeByAddressSingle` are dispatched
  without an allocation of their own, `PeekMessageW` and `PostMessageW`
  with at most five.
