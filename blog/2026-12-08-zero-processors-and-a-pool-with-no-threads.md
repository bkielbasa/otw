---
title: "Zero processors: how a failing GetLogicalProcessorInformationEx left ANGLE's shader compile waiting forever"
date: 2026-12-08
issue: [64]
tags: [kernel32, concurrency, debugging, firefox, graphics]
description: "A program using Firefox's ANGLE hung in its first glGetShaderiv, with no other thread anywhere. std::thread::hardware_concurrency() had returned 0, because OTW's GetLogicalProcessorInformationEx always failed, and ANGLE's worker pool sized itself to start no thread at all."
---

OTW runs Windows programs on its own kernel. To test its new HLSL
compiler against real input (see *D3DCompile without d3dcompiler_47*),
a small program loads Firefox's ANGLE (`libEGL.dll`, `libGLESv2.dll`)
and draws with OpenGL ES 2. Its first run hung. It made no progress for
five minutes and was then stopped by the test's timeout.

## The symptom: one thread, sleeping on a condition variable

With `OTW_TRACE_API=1`, a two-minute run logged 3,460,375 calls.
All but a few thousand were the same call, from the same place:

```
api KERNEL32.dll!SleepConditionVariableSRW esp=0x001ff9a8 ret=0x400f76ea
    args=[488444f8, 488444a8, ffffffff, 00000000] t=4100
```

The timeout is `INFINITE`. OTW's blocking calls are re-issued each time
the thread is scheduled until they can complete, so this is one wait
that never ends, not a busy loop in the program. The return address
`0x400f76ea` is inside `msvcp140.dll`, so it is
`std::condition_variable::wait`. Every line has `t=4100`. The process
had exactly one thread, and nothing in the trace had ever tried to
create another: no `CreateThread`, no `_beginthreadex`, no thread-pool
work. A single thread waiting on a condition variable that only another
thread could signal is a deadlock by construction.

## Where it waits

`OTW_STACK_AT=SleepConditionVariableSRW` prints a rough backtrace: the
words on the stack that look like return addresses, meaning a `call`
instruction ends just before them. At first it printed nothing. The
helper read 4 KiB from `rsp`, and `rsp` was 0x1ff9a8, less than 4 KiB
below the stack's top at 0x200000. The read failed as a whole and left
only zeros. Reading a page at a time, up to the first page that fails,
fixed the helper, and it also learned to recognise `call [reg+disp8]`,
the shape of a virtual call. Then:

```
[stack] KERNEL32.dll!SleepConditionVariableSRW: 0x400f76ea 0x40526ed5
    0x404a8901 ... 0x4035a82a 0x400f7da2 0x401f160d
```

Mapping those addresses to the nearest export of `libGLESv2.dll` (base
0x401d0000) placed the outermost frame at `GL_GetShaderiv+0xcd`. So the
program had called `glCompileShader`, and the `glGetShaderiv(...,
GL_COMPILE_STATUS, ...)` that followed was waiting for the compile to
finish.

## Why no thread ran the compile

ANGLE compiles shaders on a worker pool. `glCompileShader` posts a task,
and `glGetShaderiv` waits for its event. Which pool it gets depends on
the number of threads asked for. A pool that may have more than one
thread is an `AsyncWorkerPool`, which starts its threads lazily when the
first task arrives, up to a desired count. That count is
`std::thread::hardware_concurrency()` when no number is given.

`libGLESv2.dll` imports `_beginthreadex` (for `std::thread`) and
`_Thrd_hardware_concurrency` from `msvcp140.dll`. The trace showed the
latter's one system call:

```
api KERNEL32.dll!GetLogicalProcessorInformationEx args=[00000003, 001ffa88, 001ffa80, ...]
```

That is relationship 3, `RelationProcessorPackage`. msvcp140 counts
logical processors by adding up the bits of every package record's group
masks. OTW answered every `GetLogicalProcessorInformationEx` with
`FALSE` and `ERROR_NOT_SUPPORTED`. msvcp140 treats a failure as "unknown"
and returns 0, which is what the C++ standard says
`hardware_concurrency()` returns when the value is not computable.

So the pool's desired thread count was 0. The first task was queued, no
thread was started to take it, and the caller waited for it forever.

```mermaid
sequenceDiagram
    participant App as ANGLE.EXE (only thread)
    participant GL as libGLESv2 (ANGLE)
    participant STL as msvcp140
    participant K as OTW kernel32
    GL->>STL: std::thread::hardware_concurrency()
    STL->>K: GetLogicalProcessorInformationEx(RelationProcessorPackage)
    K-->>STL: FALSE, ERROR_NOT_SUPPORTED
    STL-->>GL: 0
    Note over GL: AsyncWorkerPool, desired threads = 0
    App->>GL: glCompileShader
    GL->>GL: queue the compile task (start threads up to 0: none)
    App->>GL: glGetShaderiv(COMPILE_STATUS)
    GL->>STL: condition_variable::wait (task done?)
    STL->>K: SleepConditionVariableSRW(INFINITE)
    Note over App,K: nobody will ever signal it
```

After the fix, the same steps go the other way:

```mermaid
sequenceDiagram
    participant App as ANGLE.EXE
    participant GL as libGLESv2 (ANGLE)
    participant W as worker thread
    participant C as OTW D3DCompile
    App->>GL: glCompileShader
    GL->>W: _beginthreadex (desired threads = 1), task queued
    W->>W: translate GLSL ES to HLSL
    W->>C: D3DCompile(hlsl, "main", "ps_5_0")
    C-->>W: DXBC blob
    W-->>GL: signal the task's event
    App->>GL: glGetShaderiv(COMPILE_STATUS)
    GL-->>App: GL_TRUE
```

## The fix

`GetLogicalProcessorInformationEx` now describes the machine that
`GetSystemInfo` already reported: one processor, with active mask 1. It
returns one record per relationship: processor core (0), NUMA node (1),
a cache (2), processor package (3) and group (4), or all five for
`RelationAll`. Each record uses the SDK's layout for the caller's
bitness. A `GROUP_AFFINITY` holds a pointer-sized mask, so a package
record is 48 bytes for a 64-bit process and 44 for a 32-bit one, and a
group record is 80 or 76. A too-small buffer gets the size it needs and
`ERROR_INSUFFICIENT_BUFFER`, as msvcp140's retry loop expects.

| | before | after |
|---|---|---|
| `GetLogicalProcessorInformationEx(3, ...)` | `FALSE`, error 50 | `TRUE`, one 48-byte package record, mask `0x1` |
| `std::thread::hardware_concurrency()` | 0 | 1 |
| ANGLE worker threads | 0 (none started) | 1 |
| ANGLE.EXE | hangs in its first `glGetShaderiv` | exits 0, all pixel checks pass |

A unit test counts processors the way msvcp140 does (the bits of the
package records' masks) for both layouts. It also checks that the
records' sizes chain through the whole `RelationAll` buffer, and that a
too-small buffer gets the right size back.

## What it teaches

- **A failure means zero, and zero is a valid answer.** `hardware_concurrency()`
  is allowed to return 0, and ANGLE treats 0 as a count. So the failure
  did not surface as an error anywhere. It surfaced as a
  correctly-sized pool of no threads. An emulated API that "safely"
  fails can still do this: the caller's fallback may be wrong.
- **One thread in a condition-variable wait is the whole diagnosis.**
  When `t=` is the same on every line and nothing ever creates a thread,
  stop asking *who should have woken it*. Ask *who should have existed*.
- **Map return addresses to exports even without symbols.** The nearest
  export below an address is often enough. Here, `GL_GetShaderiv+0xcd`
  named the GL call by itself.
