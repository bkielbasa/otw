---
title: "The allocator inlined fifty thousand times: what -Zshare-generics was really saving on ARM64"
date: 2026-12-15
issue: [422, 411, 407]
tags: [build, rust, performance, kernel, arm64, debugging]
description: "A Rust kernel built with fat LTO was 18.4 MB on ARM64 without -Zshare-generics and 13.2 MB with it, while on x86_64 the flag made no such difference. The 5.2 MB were the global allocator, lock and all, inlined at every allocation and free; #[inline(never)] on two functions made it 12.0 MB on the stable toolchain."
---

A Rust binary built for the smallest code Cargo offers without size
optimisation (`lto = true`, `codegen-units = 1`, `opt-level = 2`) came
out 40% larger on one architecture when an unstable compiler flag was
turned off, and not on the other. The flag looked like the fix; it was
only hiding the cause, and the cause was one `#[global_allocator]`.

## The symptom

OTW's kernel is one `no_std` UEFI binary built from a workspace of
crates. After a crate split it had used `-Zshare-generics=y` (a crate
reuses the generic instances its dependencies already compiled instead
of making its own; see [Every crate its own copy](2026-12-14-every-crate-its-own-copy.md)).
Once the split no longer needed it, the x86_64 kernel built without it
at its old size. The ARM64 one did not:

| `otw-kernel.efi` | without sharing | with sharing |
|---|---|---|
| x86_64 | 14,462,464 | 1-7% larger |
| aarch64-unknown-uefi | **18,437,120** | 13,206,528 |

That was so before any split too, so it was not about the crates. The
question was what 5.2 MB of ARM64 code sharing removed.

## Looking: counts, not names

The first idea was the usual one: per-symbol sizes from a linker map
(`-C link-arg=/lldmap:out.map` for `lld-link`; one `.text` chunk per
LTO module, so a symbol's size is the distance to the next), diffed
between the two builds. It ruled out the expected cause: the two
builds have nearly the same symbols (34,700 against 34,609) and nothing
appears more often in one than the other. Instead, the functions both
have are bigger: 9,533 of them, 4.7 MB in all. One shell function was
24.9 KB against 9.5 KB. No copies; something was inlined into
everything.

A histogram of the instructions said what. `llvm-objdump -d` of both
files, then `awk '{print $2}' | sort | uniq -c`:

| instruction | plain | shared | after the fix |
|---|---|---|---|
| all | 4,309,451 | 3,002,716 | 2,709,114 |
| `mrs xN, TPIDR_EL1` | 74,989 | 15,687 | 384 |
| `ldaxrb` | 69,032 | 17,130 | 2,056 |
| `bl` to the heap's `dealloc` | 17,314 | | 22,159 |

`ldaxrb`/`stxrb` is a spin lock's compare-and-swap on ARMv8.0 without
LSE atomics; `mrs TPIDR_EL1` is the kernel reading which CPU it is on.
Tens of thousands of both, in functions that have nothing to do with
locking. Disassembled, the shell function's body was the same sequence
again and again (abridged):

```
ldaxrb w9, [x20]          ; the heap's spin lock
cbnz   w9, slow_path
stxrb  w9, w8, [x20]
...
mrs    x8, TPIDR_EL1      ; this CPU, for the lock count of the running task
ldr    x8, [x9, x8, lsl #3]
ldr    w9, [x8, #0x7c]
add    w9, w9, #0x1
str    w9, [x8, #0x7c]
ldxr   x9, [x8]           ; the allocation counter
add    x9, x9, #0x1
stxr   w10, x9, [x8]
bl     heap_alloc_inner   ; the allocator itself
stlrb  wzr, [x20]         ; unlock
... and the lock count again
```

That is the kernel's `GlobalAlloc::alloc`: take the heap's lock, count
the call, allocate, unlock. It had been inlined at every place that
makes or drops a `Box`, `Vec` or `String`.

## Why sharing hid it

```mermaid
flowchart LR
  subgraph shared["-Zshare-generics=y"]
    A1[caller 1] --> D1["drop_in_place of String<br/>(one copy, 14,796 calls)"]
    A2[caller 2] --> D1
    A3[caller N] --> D1
    D1 --> H1["heap lock + alloc<br/>(inlined here, once)"]
  end
  subgraph plain["no sharing"]
    B1[caller 1] --> I1["String drop, inlined<br/>+ heap lock + alloc, inlined"]
    B2[caller 2] --> I2["String drop, inlined<br/>+ heap lock + alloc, inlined"]
    B3[caller N] --> I3["String drop, inlined<br/>+ heap lock + alloc, inlined"]
  end
```

Every allocation goes `Vec`/`String` code, then `__rust_alloc` or
`__rust_dealloc`, then the `#[global_allocator]`'s methods. Under fat
LTO all of that is one module, and LLVM inlines bottom-up: a callee
under the inline threshold goes into each caller.

With sharing, the standard library's small generic glue
(`drop_in_place::<String>`, `RawVecInner::deallocate`, `allocate_in`)
is one exported instance per type, called from everywhere: the top
three call targets of the shared build, with 14,796, 7,859 and 4,227
calls. The allocator was inlined into those few functions and nowhere
else.

Without sharing, each crate compiles its own instance of that glue,
optimises it before LTO, and (as far as the result shows) inlines it
into its callers there, since it is local and tiny. By the time LTO sees the whole program, every
allocation site calls `__rust_alloc`/`__rust_dealloc` directly, and the
allocator, still under the threshold, is inlined into each of them:
tens of thousands of copies of a lock, two counters and an unlock.

## Why only ARM64

The allocator's inline cost includes what it inlines itself. The lock
guard counts the locks the running task holds, which needs this CPU's
index:

- ARM64: `mrs x, TPIDR_EL1`, one instruction (the index is kept there).
- x86_64: `rdpid` if the CPU has it, else `rdtscp`, else a search of
  the APIC ids: two branches, inline assembly and a loop.

On x86_64 that made the allocator too expensive to inline, so it stayed
a call in both builds (and adding the fix below changed the x86_64
kernels by zero bytes). On ARM64 the whole path fit under the threshold.
The same Rust source, the same flags; one architecture's cheaper
primitive flipped an inlining decision at fifty thousand call sites.

## The fix

```rust
unsafe impl GlobalAlloc for Heap {
    #[inline(never)]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 { ... }

    #[inline(never)]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) { ... }
}
```

| aarch64-unknown-uefi | bytes |
|---|---|
| no sharing | 18,437,120 |
| `-Zshare-generics=y` | 13,206,528 |
| **no sharing, allocator not inlined** | **12,014,080** |

Smaller than the shared build (which still inlined the allocator into
its few glue functions), and no unstable flag: the kernels build on the
stable toolchain. A call per allocation costs nothing next to the
atomic lock it takes.

## What it teaches

- A custom `#[global_allocator]` that does more than forward (a lock,
  statistics) can be inlined at every allocation site under LTO. Mark
  its `alloc` and `dealloc` `#[inline(never)]`; the call is cheap
  compared with what they do.
- A compiler flag that "makes the binary smaller" may be moving an
  inlining decision, not removing duplication. Before keeping it, find
  what it saved.
- When per-symbol size diffs show every function grew and nothing was
  duplicated, count instructions by mnemonic. Unusual ones (an atomic,
  a system register read) point straight at what was inlined.
- Inline decisions are per target: a primitive that is one instruction
  on one architecture and a loop on another can make the same function
  inlinable on one and not the other. Measure each target you ship.
