---
title: "One processor said, eight ran: how .NET's uniprocessor allocator corrupted its own heap"
date: 2026-12-16
issue: [468]
tags: [dotnet, concurrency, kernel32, kernel, debugging]
description: "ILSpy crashed in coreclr.dll on one launch in three, and a boxed bool turned into another object. The OS told the runtime it had one processor while running its threads on eight. On one processor, CoreCLR allocates from a single global context guarded by an `inc` with no lock prefix."
---

A program can trust what the operating system says about the machine more
than you would expect. If the OS says "one processor", a runtime may pick
code that is only correct on one processor, and when that turns out to be
false, it fails a long way from the place the decision was made.

## The symptom

ILSpy 9.1, a .NET 8 WPF program, ran on OTW's bare-metal kernel with eight
CPUs. On about one launch in three it died at start-up with an access
violation inside `coreclr.dll`. When it did start, searching could fail in
odd ways: in one run a boxed `bool` became an unrelated object, and the
runtime then reported an invalid cast that could never happen. These are
classic signs of GC heap corruption: an object's first word, its
`MethodTable` pointer, holding something else.

ILSpy is a big program, so the first step was a small program that fails
the same way. `OtwGcStress` starts N threads. Each thread builds objects
that hold a value three ways (as a `long`, as a boxed `long` and as its
complement), plus a string. Old objects are made to point at young ones, so
the GC's card marking has work to do. Every few allocations each thread
calls into native code (`GetTickCount` through P/Invoke), which switches it
to preemptive mode and back. Every thread checks all of its objects over
and over.

| setup | result |
|---|---|
| bare metal, 1 CPU | clean: about 590 million checks, 8,500 gen-0 GCs |
| OTW's Unicorn-based runner (one guest thread runs at a time) | clean |
| bare metal, 8 CPUs | crash within a second, or a hang |

The 8-CPU crashes all looked the same: an access violation at
`coreclr+0x2b11c` on five threads at once, then the runtime's
"internal error" FailFast. With the matching PDB, that address is
`MethodTable::CanCastTo+0x1c`, called from `ObjIsInstanceOfCore` with
`this == nullptr`. In other words, an object whose `MethodTable` pointer was
zero. The hang was just as telling: seven threads spinning on their CPUs
without making a single system call, and one thread (the one that started
a GC) looping on `SwitchToThread`.

## The clue was one line of output

The stress program prints a header when it starts:

```
gcstress: start threads=8 seconds=60 processors=1 server=False
```

`processors=1` is `Environment.ProcessorCount`. On eight CPUs. OTW reported
one processor everywhere a program could ask: `GetSystemInfo`,
`GetActiveProcessorCount`, the affinity masks,
`GetLogicalProcessorInformation(Ex)`. That had been true when each process's
threads took turns on one CPU. It stopped being true when the kernel began
running a process's threads on all CPUs at once, and nothing that
reported the processor count changed with it.

## What CoreCLR does with "one processor"

When the GC starts, `GCHeapUtilities::LoadAndInitialize` decides how to
allocate:

```cpp
s_useThreadAllocationContexts = !useGlobalAllocationContext &&
    (IsServerHeap() || ::g_SystemInfo.dwNumberOfProcessors != 1 ||
     CPUGroupInfo::CanEnableGCCPUGroups());
```

With more than one processor, each thread gets its own allocation context:
a private range of memory it carves objects from with no locking at all.
With exactly one processor (and workstation GC), every thread shares one
global context, `g_global_alloc_context`, protected by
`g_global_alloc_lock`. `InitJITHelpers1` then installs the uniprocessor
("UP"/"SP") allocation helpers: `JIT_TrialAllocSFastSP` for `new`,
`JIT_BoxFastUP` for boxing, `AllocateStringFastUP` for strings. Here is
the start of the first one (`JitHelpers_Slow.asm`):

```asm
LEAF_ENTRY JIT_TrialAllocSFastSP, _TEXT
        mov     r8d, [rcx + OFFSET__MethodTable__m_BaseSize]
        inc     [g_global_alloc_lock]          ; no lock prefix
        jnz     JIT_NEW                        ; "taken": slow path
        mov     rax, [g_global_alloc_context + alloc_ptr]
        mov     r10, [g_global_alloc_context + alloc_limit]
        add     r8, rax
        cmp     r8, r10
        ja      AllocFailed
        mov     qword ptr [g_global_alloc_context + alloc_ptr], r8
        mov     [rax], rcx                     ; the object's MethodTable
        mov     [g_global_alloc_lock], -1      ; release
        ret
```

The lock starts at -1. `inc` makes it 0 for the thread that gets it, and
any other value sends a thread to the slow path. On one processor, this is
a correct and cheap lock: a single instruction cannot be split by an
interrupt, so the read-modify-write of `inc` is atomic with respect to
every other thread that can run. On several processors it is not.
Without `lock`, `inc [mem]` is a load, an add and a store, and two cores
can both load -1 and both store 0:

```mermaid
sequenceDiagram
    participant A as Thread A (CPU 0)
    participant L as g_global_alloc_lock
    participant C as g_global_alloc_context
    participant B as Thread B (CPU 1)
    A->>L: inc: load -1
    B->>L: inc: load -1
    A->>L: store 0 (ZF=1: "acquired")
    B->>L: store 0 (ZF=1: "acquired")
    A->>C: read alloc_ptr = P
    B->>C: read alloc_ptr = P
    A->>C: alloc_ptr = P + 24
    B->>C: alloc_ptr = P + 32
    A->>A: [P] = MethodTable of Node
    B->>B: [P] = MethodTable of Boolean (boxed)
    Note over A,B: both objects live at P:<br/>A's Node is now a boxed bool, or the other way round
    A->>L: store -1
    B->>L: store -1
```

That is the boxed `bool` that became another object. The other outcomes
follow from the same race:

* Two threads take the same memory, and one object's fields overwrite the
  other's header. A `MethodTable` of null or of a small integer led to the
  `CanCastTo` crash.
* A lost increment leaves the lock at 0 with no owner. From then on every
  `inc` fails, and every thread goes to the slow path, where
  `GlobalAllocLock::Acquire` loops on `InterlockedExchange(&m_lock, 0) != -1`
  with `SwitchToThread`, forever. Meanwhile the GC cannot finish suspending
  threads that are spinning in cooperative mode. That was the hang.

A test confirmed it before any fix: the same build, the same 8 CPUs, but
with `DOTNET_gcServer=1`. Server GC also forces per-thread allocation
contexts (`IsServerHeap()` in the condition above), so it should avoid the
race. It did not get the chance: the program still printed
`processors=1 server=False`, because CoreCLR asks for server GC only when
it sees more than one processor:

```cpp
g_heap_type = ((flags & STARTUP_SERVER_GC) && GetCurrentProcessCpuCount() > 1)
    ? GC_HEAP_SVR : GC_HEAP_WKS;
```

It crashed (`c0000005`) or hung like the baseline. That fits: every way into
per-thread contexts depends on the processor count. It also explains why
ILSpy was hit so hard. Its `runtimeconfig.json` sets
`"System.GC.Server": true`, so on real Windows it never runs the
uniprocessor allocator. Told of one processor, it got workstation GC and
the single global allocation context.

## The fix

OTW now tells a process how many processors really run its threads: as
many as the machine has (up to 64, or 32 for a 32-bit process) when its
threads run in parallel, and one when they take turns (a single CPU, a
kernel switch that serializes them, or the runner). The same number shows
up everywhere a program can ask: `GetSystemInfo`'s count and active mask,
the process and system affinity masks, `GetActiveProcessorCount` and
`GetMaximumProcessorCount`, the NUMA node mask, the thread's group
affinity, one core record per processor from
`GetLogicalProcessorInformation(Ex)`, and one CPU-set entry per processor.

The OS's answers have to agree with each other, and not only with the
hardware. CoreCLR reads the count from `GetSystemInfo`, but it builds its
view of CPU groups and affinity from the other calls, so a count of 8 with
an affinity mask of `0x1` would just move the inconsistency somewhere else.

One more function changed meaning once .NET knew it was on a
multiprocessor. CoreCLR suspends threads for a GC with a Dekker-style
handshake: it sets `g_TrapReturningThreads`, calls
`FlushProcessWriteBuffers`, then reads each thread's "in cooperative mode"
flag, while a thread returning from native code stores that flag and then
reads the trap flag without a fence. The handshake is correct only because
`FlushProcessWriteBuffers` interrupts every other processor and so drains
its store buffer. OTW had implemented it as a no-op, which is fine when
threads take turns. Now it sends an IPI to every other CPU and waits for
each to acknowledge. Writing that exposed a bug in the kernel's TLB
shootdown, which used the same interrupt: completions were counted in one
shared counter, and a CPU that saw it reach zero reset it while another
shootdown was still waiting for its own answers. Acknowledgements are now
counted per CPU, and each sender waits until every target's count has
moved past the value it saw before sending.

## Results

With the processor count fixed, on the same 8-CPU VM:

```
gcstress: start threads=8 seconds=60 processors=8 server=False latency=Interactive
gcstress: done errors=0 checks=319485409 calls=9991552 gc=5550/1678/560
gcstress: done errors=0 checks=321320417 calls=10048896 gc=5576/1663/555
gcstress: done errors=0 checks=321668577 calls=10059776 gc=5583/1670/557
```

Three runs of 60 seconds each: no corruption, no hang, and about 5,500
gen-0 collections per run. Before the fix, the same program crashed within
a second. ILSpy now gets the server GC it asks for (eight `.NET Server GC`
threads). In five launches, each one decompiling and searching, there was
no fault.

## What it teaches

* **Information about the machine is a contract.** Runtimes do not just
  size thread pools from the processor count. They choose different code,
  and that code can be correct only under the stated condition.
  `inc` without `lock` is a legitimate lock on a uniprocessor. An emulator,
  hypervisor, container or sandbox that under-reports CPUs while running
  threads in parallel breaks that contract, and the failures look like
  memory corruption, not like a configuration problem. Linux containers hit
  a milder form of this with cgroup CPU quotas versus
  `sysconf(_SC_NPROCESSORS_ONLN)`. In that case the mismatch only wastes
  threads, because the reported number is too high, not too low.
* **When a heap is corrupted only on SMP, ask what the program believes
  about SMP.** The stress program's one line of start-up output
  (`processors=1`) did more than the crash dumps. Print the environment the
  program sees, not only the environment you set up.
* **Answer the same question the same way everywhere.** There were more
  than ten APIs that report processors, affinity or topology. A fix in only
  one of them would have left a different inconsistency for the runtime to
  find.
* **Barrier APIs that "do nothing" on a uniprocessor are traps.**
  `FlushProcessWriteBuffers` is a no-op only if no other processor can be
  running the process's threads. Once that changes, it is a correctness
  requirement for any runtime that uses asymmetric Dekker synchronization:
  CoreCLR, and several garbage collectors and RCU-like schemes.
