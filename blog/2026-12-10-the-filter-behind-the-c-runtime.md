---
title: "The filter behind the C runtime: why a crash reporter never ran, and a function the unwinder could not see"
date: 2026-12-10
issue: [310, 311]
tags: [seh, kernel32, ntdll, msvcrt, testing, debugging]
description: "Programs set their crash reporter with SetUnhandledExceptionFilter, but in OTW it never ran: the C runtime's own __except round main takes every exception first, and both of the functions it asks, _XcptFilter and UnhandledExceptionFilter, answered 'terminate' without asking the program. Testing the fix turned up a 64-bit test function with no unwind data, which Windows could not have walked past either."
---

OTW runs Windows programs on its own kernel. When a program faults, OTW
does what NTDLL's `RtlDispatchException` does on Windows: vectored
handlers, then the frame handlers on the stack, then the program's
**top-level filter**, the function it gave `SetUnhandledExceptionFilter`
(#284 put the 32-bit and 64-bit dispatchers in that order). That filter is
where crash reporters live: Firefox's, VLC's, the .NET runtime's.

On a real program, though, the dispatcher almost never gets to its last
step. Something always takes the exception before it does.

## Who calls the top-level filter

The MSVC C runtime starts a program inside an `__except`:

```c
__try {
    exit(main(argc, argv));
} __except (_XcptFilter(GetExceptionCode(), GetExceptionInformation())) {
    _exit(GetExceptionCode());
}
```

(The Universal CRT's `__scrt_common_main_seh` has the same shape with
`__scrt_unhandled_exception_filter`; each thread's start in KERNEL32 has
one too.) That frame is on every stack, so the frame walk always finds a
handler, and the dispatcher's own call of the top-level filter is never
reached. On Windows that does not matter, because the frame's filter
expression is what calls it:

```mermaid
sequenceDiagram
    participant D as dispatcher
    participant F as CRT __except frame
    participant X as _XcptFilter (MSVCRT)
    participant U as UnhandledExceptionFilter (KERNEL32)
    participant T as program's filter (crash reporter)
    D->>F: frame handler (_except_handler3 / __C_specific_handler)
    F->>X: filter expression
    X->>U: no signal() handler for it
    U->>T: no debugger attached
    T-->>U: EXCEPTION_CONTINUE_EXECUTION / EXECUTE_HANDLER / CONTINUE_SEARCH
    U-->>X: its answer (CONTINUE_SEARCH: report the crash, then EXECUTE_HANDLER)
    X-->>F: the same
    F-->>D: continue at the context, or unwind to _exit(code)
```

OTW had both middle boxes, and both short-circuited:

- `UnhandledExceptionFilter` was `ok(1)`: EXCEPTION_EXECUTE_HANDLER, the
  program's filter never asked.
- OTW's own MSVCRT `_XcptFilter` printed "unhandled exception; terminating"
  and returned 1 as well, without even calling `UnhandledExceptionFilter`.

So in any program built against a C runtime, the crash reporter OTW
carefully registered was dead code. A crash went straight to `_exit`.

## What UnhandledExceptionFilter does

KERNELBASE's function, as Windows (and Wine's reimplementation) behave:

```mermaid
flowchart TD
    A[UnhandledExceptionFilter pointers] --> B{debugger attached?}
    B -- yes --> S[EXCEPTION_CONTINUE_SEARCH<br/>the debugger gets the second chance]
    B -- no --> C{top-level filter set?}
    C -- yes --> D[call it with the same pointers]
    D -- anything but CONTINUE_SEARCH --> R[return its answer]
    D -- CONTINUE_SEARCH --> E
    C -- no --> E{error mode has<br/>SEM_NOGPFAULTERRORBOX?}
    E -- no --> W[report the crash<br/>Windows Error Reporting]
    W --> X[EXCEPTION_EXECUTE_HANDLER]
    E -- yes --> X
```

OTW now does exactly this (`xp::unhandled_exception_filter`, shared by the
32-bit and 64-bit entry points). OTW has no debugger, so the first branch
never answers. The filter is called at its whole 64-bit address with
`call_guest_at`, as #271 requires for code above 4 GiB. The "report" is
the line OTW's dispatcher already writes for an unhandled exception
("this program has performed an illegal operation"). `SetErrorMode` used
to throw its argument away. It now keeps the mode, so
SEM_NOGPFAULTERRORBOX can silence that line and `GetErrorMode` returns
it. `_XcptFilter` now returns `UnhandledExceptionFilter`'s answer, after
naming the type of a C++ exception as before.

The same issue's sibling, #311, was smaller. KERNEL32's
`AddVectoredExceptionHandler` and its three relatives are forwarders to
NTDLL's `RtlAddVectoredExceptionHandler` and friends on Windows, and some
crash reporters and sandboxes import the NTDLL names. OTW now answers
those four names too, on both widths, on the same two lists, so a handle
from one name is removed by the other.

## The test: a CRT frame without a CRT

OTW's DBGSTR test guest (a 32-bit and a 64-bit build of one freestanding C
file, no C library) gained a copy of the CRT's frame:

```c
static int crt_frame(char by, const char *want) {
    volatile int result = 0;
    __try {
        result = fault(by, want);          /* 42 / 0 */
    } __except (UnhandledExceptionFilter(GetExceptionInformation())) {
        result = 2;                         /* the handler ran */
    }
    return result;
}
```

With a top-level filter that mends the divisor and continues, the division
must go on and give 42. With one that searches on, the `__except` block
must run. clang emits the scope tables and imports the C runtime's frame
handlers, `_except_handler3` (32-bit) and `__C_specific_handler` (64-bit),
from msvcrt.dll, which OTW implements. The 32-bit build passed at once:

```
[eh] frame 0x001ffeb0 handler 0x004021ea
[eh] __except filter 0x004021c0 at level 0 -> -1
[eh] continue at 0x004021ba
...
[eh] unhandled exception 0xc0000094 at 0x4021ba; this program has performed an illegal operation and will be shut down
[eh] __except filter 0x004021c0 at level 0 -> 1
[eh] cpu: resume esp=0x1ffea0 at _except_handler3 levels=[1ffd20] -> unwind
```

The 64-bit build did not. Its trace showed the fault, no frame handler at
all, and then the process ending:

```
[eh64] dispatch 0xc0000094 at 0x402276
[eh] unhandled exception 0xc0000094 at 0x402276 (DBGSTR.EXE+0x2276); ...
```

## A function the unwinder could not see

On x64 there is no chain of frames in memory. The dispatcher finds the
caller of each function from the function's **unwind data**, an entry in
the image's `.pdata` table. A function with no entry is taken to be a
leaf: it has not moved the stack pointer, so its return address is at
`[rsp]`. The image's function table had a single entry:

```
vma:        BeginAddress     EndAddress       UnwindData
0x405000:   0x401000         0x401d78         0x4033f0    (start, with __C_specific_handler)
```

`fault()`, at `0x4020c0`, was not in it, but it does move the stack:

```
4020c0: push   %rsi
4020c1: sub    $0x20,%rsp
...
4020ea: call   *%rax          ; divide(42, 0) -> faults at 0x402276
```

```mermaid
flowchart LR
    A["0x402276 divide<br/>(true leaf: rip = [rsp] OK)"] --> B["0x4020ec fault<br/>no .pdata, but pushed rsi and took 0x20"]
    B -- "taken as a leaf: rip = [rsp]<br/>= a saved register, not a return address" --> C["walk ends<br/>start's __try never seen"]
```

So the walk read a saved register as the return address and stopped.
Windows would have done the same: this was the test program's bug, not
OTW's. Building this freestanding file, clang gave a `.pdata` entry only
to `start`, the function that holds the `__try`. Building the guests with
`-funwind-tables` gave every function its entry, and the 64-bit build
passed every check too.

## What it teaches

- A last-resort hook is only reached if nothing earlier claims to be the
  last resort. Windows routes the top-level filter through the C runtime's
  frame. An emulation that answers "terminate" at either step makes a
  correct dispatcher irrelevant.
- On x64, unwind data is not optional decoration. A single non-leaf
  function without `.pdata` between a fault and a `__try` cuts the stack
  in two, on Windows as on OTW. When writing freestanding test programs
  for exception handling, ask the compiler for unwind tables explicitly.
