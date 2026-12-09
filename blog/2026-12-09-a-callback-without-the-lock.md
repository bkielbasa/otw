---
title: "A callback without the lock: bsearch as machine code that calls the program, with unwind data of its own"
date: 2026-12-09
issue: [256]
tags: [performance, locking, profiling, msvcrt, kernel32, seh, machine-code, unicode]
description: "VLC's bsearch, strchr, MultiByteToWideChar and OutputDebugStringW each took its process lock thousands of times every 5 seconds. bsearch was the odd one out: it calls back into the program. It now runs as 205 bytes of x64 code in the program that calls the comparator itself, with an UNWIND_INFO so that an exception from the comparator still unwinds through it."
---

This post continues [the previous one](2026-12-09-the-desktop-and-the-thread-stacks.md),
which took the desktop's video frame and a few C runtime calls off VLC's
process lock. Each OTW process has one big lock: a thread holds it while it
runs one of OTW's Win32 functions, and every other thread of the program
that makes a call meanwhile waits. VLC 3.0.24 playing a 1080p clip on
OTW's bare-metal kernel held its lock 11.2% of the time, and four of the
next holders needed nothing of the process's state at all (#256):

| holder | calls / 5 s | lock time / 5 s |
|---|---:|---:|
| `KERNEL32!OutputDebugStringW` | 2,046 | 22 ms |
| `KERNEL32!MultiByteToWideChar` | 3,492 | 21 ms |
| `msvcrt!strchr` | 7,406 | 19 ms |
| `msvcrt!bsearch` | 3,562 | 15 ms |

(Mean over ten steady 5-second periods; the profiler prints the 16
longest holders of each period, and a call is averaged over the periods
it made that list.)

Three of these have a known way off the lock. `strchr` is a leaf: like
`strcmp` and `_stricmp` before it, it can run in the program as a few bytes
of machine code. `MultiByteToWideChar` of UTF-8 is a pure conversion that
reads and writes the program's memory, which the kernel can do from the
calling thread when the pages are there already, as `realloc` does since
#213. `OutputDebugStringW` does nothing at all on OTW unless it is told to
print debug strings. `bsearch` is different.

## bsearch calls back

`bsearch(key, base, count, width, compare)` calls `compare(key, element)`,
a function of the program's, for each element it looks at. As a system
call this meant OTW's subsystem ran the binary search and, for each probe,
called back into the program: it set up a guest frame, ran the comparator
on the thread's CPU, and took the result when it returned to a sentinel
address. The process lock was held across the whole search, comparator
calls included.

```mermaid
sequenceDiagram
    participant V as VLC thread
    participant K as kernel (system call)
    participant L as vlc.exe's lock
    participant S as subsystem bsearch

    V->>K: bsearch(key, base, n, w, cmp)
    K->>L: take
    K->>S: dispatch
    loop log2(n) probes
        S->>V: call cmp(key, mid) (a callback frame)
        V-->>S: returns to the sentinel
    end
    S-->>K: element
    K->>L: give back
    K-->>V: return
```

The comparator is the program's code; it does not need the lock, and
neither does the search around it. What the subsystem added was only the
loop. So `bsearch` is now that loop as x64 machine code, placed in the
program's memory and bound to its import like the other C runtime leaves.
It calls the comparator with an ordinary `call`:

```mermaid
sequenceDiagram
    participant V as VLC thread
    participant B as bsearch (OTW's code, in the program)
    participant C as VLC's compare

    V->>B: call bsearch
    loop log2(n) probes
        B->>C: call cmp(key, mid)
        C-->>B: ret
    end
    B-->>V: ret
    Note over V,C: no system call, no lock
```

Three things had to be right for this to behave as Windows' `bsearch`.

**The order of the probes.** A program can see which elements its
comparator is shown, and when several elements are equal, which one is
returned depends on where the search looked first. OTW's old loop was the
textbook `(low + high) / 2`. Microsoft's `bsearch.cpp` is not: of an even
count it probes the element below the middle, and when one element is left
it compares it once and is done.

```text
while count != 0:
    half = count / 2
    if half == 0: return compare(low) == 0 ? low : NULL
    mid  = low + (count odd ? half : half - 1) * width
    r    = compare(key, mid)
    if r == 0: return mid
    if r < 0:  count = (count odd ? half : half - 1)
    else:      low = mid + width; count = half
```

Searching `1, 2, 2, 3` for `2`, the textbook loop probes index 2 and
returns the second `2`; Microsoft's probes index 1 and returns the first.
The subsystem's version (for 32-bit programs, and for the cases below) is
now this loop too (`ucrt::bsearch_probes`), and the machine code is the
same loop.

**What the C runtime refuses.** With no width, no comparator, or no base
for a non-zero count, Microsoft's `bsearch` sets `errno` to `EINVAL` and
returns NULL. The machine code checks those first, before it touches the
stack, and jumps to its import's system call, which does that. This is
the "slow path" mechanism the kernel already had for KERNEL32's own code:
the last five bytes of the code are a `jmp rel32` whose displacement the
kernel fills in when it places the code.

**Unwinding through it.** This is the part a leaf function never needed.
The comparator is arbitrary code: it can raise an exception (a C++ throw,
an access violation caught by an `__except` in `bsearch`'s caller), and a
profiler or crash reporter can walk the stack from inside it. On x64
Windows both find the caller of each frame through the frame's
`RUNTIME_FUNCTION` and `UNWIND_INFO`: where the function is, and what its
prologue pushed. A frame with no entry is taken to be a leaf, whose return
address is at `[rsp]`. `bsearch` pushes seven registers and reserves 32
bytes of home space for its callee, so a walk that takes it for a leaf
reads one of the saved registers as the return address. On OTW it was
worse: an address outside every module and every function table ended the
walk, so an exception from the comparator would have been unhandled (the
leaves have that problem still, #262).

So the code carries its own unwind data:

```text
0x00  checks (width, compare, base)          -> 0xC8 if refused
0x25  push rbx, rbp, rsi, rdi, r12, r13, r14
      sub  rsp, 0x20
      ... the loop, call r12 ...
      add  rsp, 0x20; pop x7; ret
0xA6  int3 int3                               (to a 4-byte boundary)
0xA8  UNWIND_INFO   version 1, prologue 14 bytes, 8 slots:
        14: ALLOC_SMALL 0x20, 10: PUSH r14, 8: PUSH r13, 6: PUSH r12,
         4: PUSH rdi,  3: PUSH rsi,  2: PUSH rbp,  1: PUSH rbx
0xBC  RUNTIME_FUNCTION  begin 0x25, end 0xA6, unwind 0xA8
0xC8  jmp rel32 -> bsearch's system call      (filled in when placed)
```

The `RUNTIME_FUNCTION`'s addresses are relative to the code's own start, so
wherever the kernel places the code, the code is a one-entry function table
with that address as its base: exactly what `RtlAddFunctionTable` registers
for JIT-compiled code. The kernel tells the subsystem where it placed each
piece of machine code (`SystemCalls::native_placed`, called from both
kernels and from `GetProcAddress`'s placement), and the subsystem adds the
table for the one piece that has unwind data. OTW's exception dispatcher
and `RtlLookupFunctionEntry` already searched added tables.

A unit test runs the bytes on the build machine's CPU with a comparator
written in Rust as an `extern "win64"` function. For every count from 0 to
39, and every key in and around a sorted array full of runs of equal
values, it checks that the machine code returns the same element as the
reference loop and shows the comparator the same elements in the same
order. It also checks the refused arguments reach the slow path without a
single comparator call. Another test places the code, looks up its entry
from an address just after the `call`, and unwinds one frame from a stack
laid out as the prologue leaves it: the return address and all seven
registers come back as the caller had them.

## strchr

`strchr(s, c)` is 24 bytes: compare each byte with the low byte of `c`,
stop at the first match or at the terminator. The order of those two tests
matters: looking for 0 must find the terminator, so the match test comes
first. A byte above 0x7F matches too, because `c` is converted to `char`
(a program passing `-23` finds `0xE9`).

## MultiByteToWideChar without the lock

The kernel answers the call from the calling thread when everything it
needs is there: the code page is `CP_UTF8`, the flags are 0 or
`MB_ERR_INVALID_CHARS`, the string and the output buffer are in pages that
are mapped (and, for the buffer, writable) already, and the call succeeds.
The conversion is one function, `unicode::utf8_to_wide`, used by both
paths, so they cannot drift apart. Anything else goes the usual way, with
the lock and nothing done: every failure, because a failure sets the
thread's last error, and every other code page, because the ANSI code page
is the process's.

Two Windows rules the subsystem's version did not have came up while
listing those cases, and it has them now: UTF-8 takes no flag but
`MB_ERR_INVALID_CHARS` (`MB_PRECOMPOSED` fails with
`ERROR_INVALID_FLAGS`), and with `MB_ERR_INVALID_CHARS` an invalid
sequence fails with `ERROR_NO_UNICODE_TRANSLATION` instead of becoming
U+FFFD. A test runs both paths over UTF-8 that is valid, overlong, a
surrogate, cut short and past U+10FFFF, with each flag and each kind of
buffer, and checks that every answer the lockless path gives is the one the
subsystem gives, with the same units written, and that every successful
call with valid flags is answered without the lock.

`MultiByteToWideChar` takes six arguments; the x64 convention passes four
in registers. The kernel's lockless path only had those four, so it now
reads the other two from the caller's stack, above the return address and
the 32 bytes of home space (`[rsp + 0x28]` and `[rsp + 0x30]`), when the
call is one that needs them.

## OutputDebugStringW

On Windows, `OutputDebugString` with no debugger attached hands the string
to whoever listens on the `DBWIN` buffer, and with nobody listening it is
dropped. OTW has no debugger and no `DBWIN`, and prints debug strings to
its log only when `OTW_DEBUG_STRINGS` is set. VLC calls it about 400 times
a second, and each call took the lock to do nothing: the W function was
wrapped as the A one, which converted the string to ANSI in a temporary
block of the program's heap first. Now, with `OTW_DEBUG_STRINGS` unset, the
kernel returns at once without reading anything. With it set, the string is
read where it is there already and printed as before.

## The desktop, once a frame

The desktop composed each frame in two passes over the running programs,
and each pass took each program's lock: the first to learn where the
windows were, so that the background was copied only where no window
would be, the second to copy the windows. Since nothing a window draws
reaches outside its own rectangle, the background can as well go last,
outside the rectangles the second pass drew. The desktop now takes each
lock once a frame for composing. (One exception: a window washed out as
not responding is washed over its whole rectangle, which for a moment
can be larger than its surface; there the background is copied first, as
before.)

## The numbers

Same VM (QEMU/KVM, 8 virtual CPUs, 3 GB), same clip, the kernel built with
the lock profiler; the "before" and "after" runs one after the other on an
otherwise idle machine, each the mean of periods 4 to 13:

| | before | after |
|---|---:|---:|
| lock held | 11.2% (10-13%) | 10.3% (9-11%) |
| lock taken / 5 s | 165,247 | 119,314 |
| `MultiByteToWideChar` / 5 s | 21 ms (3,492 calls) | below the top 16 |
| `OutputDebugStringW` / 5 s | 22 ms (2,046 calls) | below the top 16 |
| `strchr` / 5 s | 19 ms (7,406 calls) | below the top 16 |
| `bsearch` / 5 s | 15 ms (3,562 calls) | below the top 16 |
| `[fault or callback return]` / 5 s | 40,439, 61 ms | 8,369, 24 ms |
| the desktop / 5 s | 3,047 holds, 43 ms | 2,773 holds, 48 ms |
| frames a second | 29.6 | 30.1 |
| aborts | none | none |

The line that moved most is not one of the four calls. Each time the
comparator returned to the subsystem, the thread came back through the
callback-return trap, and the kernel takes the lock again there: about
32,000 of the 40,000 such returns every 5 seconds were `bsearch`'s
comparator calls. In all, the lock is taken 46,000 times fewer every 5
seconds.

The desktop's change saved fewer holds than expected: about 270 every 5
seconds, one a frame, out of 3,000. Most of the desktop's holds are not
the composition at all but the smaller checks around it (which program
is under the pointer, its cursor shape, the taskbar's list), and the time
it holds the lock is the same within the noise between runs. That is a
follow-up (#270).

## What it teaches

- **A callback is not a reason to hold the lock.** The subsystem held the
  lock across `bsearch` because it ran the loop, and the loop called the
  program. Moving the loop into the program removes the lock from the whole
  thing, comparator included.
- **Code that calls back must be unwindable.** A leaf can be anonymous
  bytes; a function that calls other code is on the stack while that code
  runs, and everything that walks the stack (exceptions, profilers, crash
  reporters) needs to know how to step over it. On x64 that is twelve bytes
  of `RUNTIME_FUNCTION` and twenty of `UNWIND_INFO`, placed next to the
  code.
- **Equivalent results are not the same behaviour.** The textbook binary
  search and Microsoft's find an element whenever one exists, but not
  always the same one, and they show the comparator different elements.
  Matching the probe order is what makes the result the same as on
  Windows.
- **Share the function, not the rules.** The lockless
  `MultiByteToWideChar` answers only what the subsystem would answer the
  same way, and it calls the same conversion to get there; a test that
  runs both over the edge cases keeps it so.
