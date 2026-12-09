---
title: "Microsoft's qsort, comparison by comparison, and the leaf rule: an exception in strlen that never reached __except"
date: 2026-12-09
issue: [261, 262]
tags: [msvcrt, seh, machine-code, locking, performance]
description: "OTW's qsort merge-sorted copies of the elements with the process's lock held, so programs got a stable sort and comparators saw scratch blocks. It is now Microsoft's own algorithm as x64 code in the program, checked against the UCRT's qsort.cpp over 345 cases. Writing its unwind data showed that OTW's unwinder had never used x64's leaf rule for its own code: an access violation in strlen did not reach the caller's __except."
---

The [previous post](2026-12-09-a-callback-without-the-lock.md) moved
`bsearch` out of OTW's subsystem and into the program, as x64 machine code
that calls the program's comparison function itself, with an
`UNWIND_INFO` so that exceptions can get past it. `qsort` is the other C
runtime function that calls a comparator, and it had three problems of its
own (#261). Doing the same for it turned up a gap in OTW's exception
dispatch that every one of its machine-code leaves had (#262).

## What qsort was

On OTW, `qsort(base, count, width, compare)` was a system call. The
subsystem read every element into a Rust vector, merge-sorted the vector,
and wrote it back. For each comparison it copied the two elements into
two scratch blocks on the program's heap and called the comparator back
with pointers to *those*. Three things were wrong with that:

1. **The lock.** The process lock was held from the first comparison to
   the last, through every comparator call. Any other thread of the
   program that made a Win32 call waited.
2. **The pointers.** Windows passes pointers into the array. A comparator
   that breaks ties by position (`(a - base) / width`), or compares the
   pointers themselves, got scratch-block addresses and nonsense.
3. **The order.** A merge sort is stable. Microsoft's `qsort` is not, and
   which of two equal elements ends first is decided by its exact sequence
   of comparisons and exchanges. A program's output could differ from the
   same program's on Windows.

There was a fourth problem as well. The callback took a 32-bit function
address, so the comparator of an ARM64 program (which gets no x64 machine
code and so still uses the subsystem's `qsort`) would have been called at
the wrong address if it was above 4 GiB.

## What Microsoft's qsort actually is

The issue described Microsoft's algorithm as an introsort with insertion
sort below 8 elements. The source (`ucrt/stdlib/qsort.cpp`, shipped with
the Windows SDK; msvcrt.dll's is the same algorithm) says otherwise:

- It is a plain quicksort with no heapsort fallback. A part of more than 8
  elements is split around the median of its first, middle and last
  elements. Those three are compared and exchanged into order first.
- Parts of 8 or fewer elements go to `shortsort`. That is not an insertion
  sort. It is a *selection* sort that moves the largest element to the end
  on each pass, using `comp(p, max) > 0`, so of several equal maxima the
  **first** one goes last.
- The partition loop has two versions of each scan so that the pivot is
  never compared with itself ("some existing comparison funcs don't work
  when passed the same value for both pointers"). When the pivot moves
  during an exchange, `mid` follows it.
- After partitioning, elements equal to the pivot that sit next to it are
  left out of both halves. The smaller half is sorted next and the larger
  is pushed onto a fixed stack of `8 * sizeof(void*) - 2` entries, which
  the smaller-first order keeps from overflowing.

`shortsort` alone is enough to make the result differ from a stable sort.
Here are five elements keyed by number, with letters to tell them apart:

| | result |
|---|---|
| input | 2a 1b 2c 1d 2e |
| OTW before (merge sort, stable) | 1b 1d **2a 2c 2e** |
| Microsoft (`shortsort`, 10 comparisons) | 1b 1d **2c 2e 2a** |

```mermaid
flowchart LR
    s0["2a 1b 2c 1d 2e"] -->|"max of 0..4 = 2a (first of the equal)<br/>swap with 2e"| s1["2e 1b 2c 1d 2a"]
    s1 -->|"max of 0..3 = 2e<br/>swap with 1d"| s2["1d 1b 2c 2e 2a"]
    s2 -->|"max of 0..2 = 2c<br/>(already last)"| s3["1d 1b 2c 2e 2a"]
    s3 -->|"max of 0..1 = 1d<br/>swap with 1b"| s4["1b 1d 2c 2e 2a"]
```

## Matching it exactly

OTW's version is now `ucrt::qsort_steps`, a line-by-line port of
`qsort.cpp`. It does not touch memory. It reports each step to its
caller, either "compare these two addresses" or "exchange them". The
subsystem's `qsort`, used by 32-bit programs and for arguments the machine
code refuses, runs those steps on the program's array in place.

To check the port against the real thing, the UCRT's `qsort.cpp` was
compiled without changes. A small header stood in for
`corecrt_internal.h` and defined the MSVC-only macros (`_VALIDATE_RETURN_VOID`,
the SAL annotations, the optimisation pragmas) and renamed `qsort` so that
it did not clash with the host's. It was then run on 345 inputs: 0 to 1,000
elements whose keys were all equal, 2, 3, 10 or a million different, in
random, rising and falling order, each element tagged with its original
index. For each input the harness printed the number of comparisons, a
hash of the (i, j) index pairs the comparator received, in order, and the
final order of the tags. `qsort_steps` printed the same 103,365 bytes. A
unit test now recomputes that output and compares its hash.

The x64 machine code is the same algorithm, assembled from about 250 lines of
assembly into 653 bytes. A second test runs it on the build machine's CPU
with comparators written in Rust (`extern "win64"`). The comparators record
the pointers they receive. The test covers 4,230 cases: element widths of
1, 3, 4, 8, 12 and 24 bytes and counts from 0 to 1,000. In every case the
machine code compares the same pairs in the same order as `qsort_steps`,
passes pointers into the array, and leaves the bytes exactly as
`qsort_steps` does.

## The frame, and the part outside it

`qsort` calls the comparator, so it is on the stack while the comparator
runs. An exception raised there (a C++ `throw`, an access violation caught
further up) has to unwind through `qsort` to its caller. Like `bsearch`,
the code therefore carries its own `RUNTIME_FUNCTION` and `UNWIND_INFO`,
and OTW registers them when it places the code, as `RtlAddFunctionTable`
would:

```text
0x000  argument checks                     -> 0x288 if refused (errno EINVAL)
       count < 2: ret
0x027  push rbx, rbp, rsi, rdi, r12, r13, r14, r15
       sub  rsp, 0x408      ; 0x20 home space + 62 (lo, hi) pairs + alignment
       ... partition / shortsort, call r12 (the comparator), call swap ...
       add  rsp, 0x408; pop x8; ret
0x221  swap: exchange `width` bytes, 8 at a time, then 1 at a time   (a leaf)
0x264  UNWIND_INFO  prologue 19 bytes, 10 slots:
         ALLOC_LARGE 0x408, PUSH r15 ... PUSH rbx
0x27C  RUNTIME_FUNCTION  begin 0x027, end 0x221, unwind 0x264
0x288  jmp rel32 -> qsort's system call     (filled in when placed)
```

`swap` is deliberately left out of the function's range. It is called
from inside the body, and that call pushes a return address, so while
`swap` runs RSP is 8 bytes lower than the frame the `UNWIND_INFO`
describes. If `swap` were inside the range, a fault in it (writing to an
array in read-only memory, say) would be unwound with the wrong stack
offset. Outside every range it is unwound as Windows unwinds any code
without a function entry: as a **leaf**. The return address is at
`[RSP]`, popping it lands in the body, and from there the `UNWIND_INFO`
applies. The argument checks before the prologue rely on the same rule,
since at that point the stack is exactly as the caller left it.

## OTW's unwinder did not have the leaf rule for its own code

That rule is where the second issue came from. OTW's `seh64::step` did
implement the leaf rule, but only for addresses inside a module:

```rust
None => {
    // A leaf function (inside a module), or the end of the stack.
    module_of(ctx, memory, control_pc)?;
    ...
```

An address outside every module ended the walk. That made sense when
everything outside the modules was the start of a thread or garbage. But
since OTW began running C runtime leaves (`strlen`, `memcpy`, `strcmp`,
`memset`...) and KERNEL32's small functions as machine code placed after
the import thunks, a lot of a program's ordinary execution happens outside
every module. So in:

```c
__try {
    n = strlen(p);          /* p == NULL */
} __except (EXCEPTION_EXECUTE_HANDLER) {
    n = 0;
}
```

the access violation happened at a pc inside OTW's `strlen`. The
dispatcher found no function entry for it, found no module either, and
stopped walking. The exception was reported as unhandled, and the
program's `__except`, one frame up, was never asked.

```mermaid
sequenceDiagram
    participant P as program (in __try)
    participant S as strlen (OTW's code)
    participant D as exception dispatch
    P->>S: call strlen(NULL)
    S-->>D: access violation at strlen+3
    Note over D: before: no entry, no module:<br/>end of stack, unhandled
    D->>D: after: a leaf, rip = [rsp], rsp += 8
    D->>P: the program's function: its UNWIND_INFO,<br/>its language handler (__C_specific_handler)
    P-->>D: filter says EXECUTE_HANDLER
```

The fix: wherever OTW places machine code (the kernel when it binds
imports, the subsystem for `GetProcAddress`), it now reports the range
through the `SystemCalls::native_placed` hook added for `bsearch`, and
`step` unwinds an address in such a range as a leaf. One piece of code is
excluded. `BaseThreadInitThunk` sets up a frame (`sub rsp, 0x28`), has no
unwind data, and is where every thread's stack begins, so the walk still
ends there, as it would at the bottom of the stack.

A unit test builds an x64 module in memory whose function has a language
handler, places OTW's `strlen` outside it, and dispatches an access
violation at `strlen+3` with the module's return address at RSP. With the
range registered, the module's handler is called with the establisher frame
just above that return address. Without it, nothing is called. That second
case is what happened before.

## A comparator above 4 GiB

`GuestMemory::call_guest_wide` takes the function address as a `u32`. The C
runtime's callbacks now go through a new `call_guest_at(u64)`. The
bare-metal kernel (both architectures) and the x86 emulator use the full
address. A runner that cannot run code above 4 GiB calls nothing rather
than a truncated address. The other callers that still truncate (exception
handlers, APCs, audio and console callbacks) are #271.

## VLC

`qsort` did not appear among the holders of VLC's lock while it played a
1080p clip (#256's measurements). It shows up in the start-up CPU profile
at 0.1%. So for VLC this change is about correctness, not speed, and no
new before/after VM run was made for it.

## What it teaches

- **Read the source, not the summary of it.** "An introsort with insertion
  sort below 8" sounds right for a modern qsort, and it would have been a
  faithful port of the wrong algorithm. The actual code has no introsort,
  and its small-part sort is a selection sort whose handling of equal keys
  determines where they end.
- **Check a port against the original running.** A hash of every
  comparison pair over a few hundred inputs found no difference, and it
  would find any. Comparing only the sorted output could not, because many
  different comparison orders produce sorted arrays.
- **The leaf rule is a contract, and it can be useful.** Code without a
  function entry is unwound as if it had pushed nothing. That is why
  OTW's `strlen` needs no unwind data, and why `qsort`'s `swap` can be a
  small helper outside its function's range. But the unwinder has to apply
  the rule wherever such code runs, not only inside modules.
