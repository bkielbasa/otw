---
title: "One page, two addresses: W^X double mapping and an emulator that kept running old code"
date: 2026-12-15
issue: [171]
tags: [emulation, unicorn, qemu, dotnet, memory, debugging]
description: "CoreCLR writes code through a read-write view and runs it through a read-execute one. A dynamic-translation emulator that maps the two views as separate RAM never notices the write, and the .NET runtime spins forever in its own pre-stub."
---

OTW runs Windows programs on its own kernel; for tests it also has a
headless runner on Linux that executes them on an emulated x86-64 CPU
built on Unicorn (QEMU's TCG as a library). A .NET 8 WinForms program
started there, printed that `Main` had begun, and then sat at 100% CPU
for fifteen minutes without showing a window.

The lesson is not about .NET or OTW: **any JIT-style emulator or binary
translator that caches translations by physical page must know when two
virtual mappings share a page.** Runtimes that follow W^X (write XOR
execute) by mapping the same memory twice are exactly the case it is
easy to get wrong.

## The symptom

The API trace showed the main thread doing one thing:

```
FlushInstructionCache(-1, 0x40733020, 0x20)
FlushInstructionCache(-1, 0x40733020, 0x20)
FlushInstructionCache(-1, 0x40733020, 0x20)
... (forever)
```

Always the same 32 bytes. Between the calls the thread ran a few hundred
guest instructions in `coreclr.dll`. No exception, no wait: a busy loop
that called the operating system each turn.

## What lives at that address

CoreCLR writes machine code at run time: compiled method bodies, and
many small stubs that route a call to the runtime until the real target
is known and are then rewritten to go straight there. The loop was the
second kind: a 32-byte stub that sent the call into the runtime's
*pre-stub*, which prepares the method, rewrites the stub to point at it,
calls `FlushInstructionCache` for the rewritten bytes and dispatches the
call again through the stub.

Since .NET 7 CoreCLR enables W^X by default. Its executable memory is a
shared-memory section mapped twice: once read-execute (where code runs)
and once read-write (where the runtime writes). The rewrite goes through
the RW view; the CPU executes the RX view.

```mermaid
flowchart LR
    subgraph section["one shared-memory section"]
        P["stub bytes<br/>(one physical page)"]
    end
    RX["RX view 0x40733020<br/>(the CPU runs this)"] --> P
    RW["RW alias<br/>(the runtime writes this)"] --> P
```

On real hardware that is fine: the instruction cache is coherent with
physical memory, and `FlushInstructionCache` is little more than a
serialising instruction on x86.

## Why the emulator kept running the old code

TCG translates guest code into host code in *translation blocks* and
keeps them in a cache keyed by the guest page they came from. To stay
correct with self-modifying code, QEMU write-protects (in its soft TLB)
every page that has translations; a guest store to such a page
invalidates the blocks made from it.

That bookkeeping is per **RAM address** (QEMU's `ram_addr_t`), not per
virtual address, so in a full QEMU system two virtual mappings of one
physical page do invalidate each other. But OTW's runner maps guest
memory with Unicorn's `uc_mem_map_ptr`: each call registers the host
pointer as a *new RAM block* with its own RAM addresses. Map the same
host memory twice and QEMU sees two unrelated pieces of RAM that happen
to hold the same bytes. A store through the RW view dirties RAM block B;
the translations were made from RAM block A; nothing is invalidated.

```mermaid
sequenceDiagram
    participant M as managed caller
    participant PC as stub (RX view)
    participant PS as pre-stub (coreclr)
    participant TB as TCG cache
    M->>PC: call method
    PC->>TB: translate "jmp pre-stub" (block from RAM block A)
    TB->>PS: run it
    PS->>PS: prepare the method
    PS->>PS: rewrite the stub through the RW view (RAM block B)
    PS->>PS: FlushInstructionCache(RX, 32): no-op
    PS->>PC: re-dispatch the call
    PC->>TB: cached block still says "jmp pre-stub"
    TB->>PS: run it again ... forever
```

The pre-stub finds the method already prepared, rewrites the stub
again (the same bytes), flushes, dispatches, and lands in itself. The
runtime is not wrong; the program told the system exactly which bytes
changed, and the system ignored it.

## The fix

The runtime's `FlushInstructionCache` call is the contract: it names the
range that was written. OTW's handler now removes the emulator's
translations of that range (`uc_ctl_remove_cache(start, end)`, or a full
`uc_ctl_flush_tb` for a NULL or huge range). When a process has several
emulated CPUs (one Unicorn engine per guest thread), each engine has its
own cache, so the range is also put in the address space's change log;
the other CPUs drop their translations when they next synchronise with
it, the same way they learn about new mappings.

With that, the WinForms program's first window appeared after about
10 seconds of JIT work under emulation, and its tests pass in 13 seconds.

A unit test pins the behaviour without .NET: it maps one buffer at an
RX and an RW address, runs `mov eax, 1` from the RX view, writes
`mov eax, 2` through the RW view, and checks that the CPU still returns
1 (the stale translation, proving the test reproduces the problem) until
`flush_code` is called, and 2 after it; a second test does the same with
the write on another emulated CPU. One detail mattered for reproducing
it: Unicorn's `emu_start` stop address also forces the block containing
it to be retranslated, so the test code jumps to the next page before
stopping, or the stale block is never used.

## What to take away

- If your emulator, DBT or JIT cache maps guest memory through an API
  that does not know about aliasing (one RAM region per mapping), W^X
  double mapping will run stale code. Either map aliases onto the same
  backing region so the existing self-modifying-code detection covers
  them, or honour explicit cache-flush requests.
- `FlushInstructionCache` (and `__builtin___clear_cache`, `sys_icache_invalidate`,
  `membarrier(MEMBARRIER_CMD_PRIVATE_EXPEDITED_SYNC_CORE)`) is cheap on
  x86 hardware, which is why it is easy to implement as a no-op. Code
  that writes code calls it precisely because some machines need it; an
  emulator is one of them.
- A loop that keeps calling the same system function with the same
  arguments is a hint that the system call is not doing what the caller
  relies on, not that the caller is broken.
