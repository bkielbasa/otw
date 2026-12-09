---
title: "A callback thread that was still a callback, and a stack that ended inside a page"
date: 2026-12-09
issue: [231, 225]
tags: [scheduling, concurrency, firefox, emulation, unicorn, debugging, testing, memory]
description: "Firefox's background task still hung now and then on OTW's headless runner after #225. A per-thread stall dump showed two causes: the new thread for IP Helper's first notification still made the callback from OTW's own code, and a stack whose top region ended 256 bytes short of a page sent Firefox's region walk round one page for good."
---

OTW runs unmodified Windows programs. Its headless runner, `otw-vm --run`,
runs the same Win32 code under the Unicorn CPU emulator, and a 64-bit
process's threads there take turns on one emulated CPU. The [previous
post](2026-12-08-on-top-of-the-thread-it-waits-for.md) found two ways
that runner could put a thread on top of the thread it waited for. With
both fixed, Firefox's background task (`default-browser-agent.exe
register-task`, which starts `firefox.exe --backgroundtask defaultagent`)
still hung about once in 40 runs on a loaded machine (#231). In two
different ways, it turned out:

- sometimes Firefox had already printed `*** You are running in
  background task mode. ***` and then stopped;
- sometimes it printed nothing at all.

The real-program test suite saw the same thing as a test binary that
ended with "error: test failed" and no summary. That is not a crash and
not the out-of-memory killer (the exit status was 1, not SIGKILL, and
mini2's kernel log has no OOM kill since the 8th): the Firefox tests
carry a watchdog thread that calls `std::process::exit(1)` after 30 or
40 minutes, which ends the binary before the test harness can print
anything.

## A dump of every thread, while it hangs

The last post ended with a wish: the per-thread call log
(`OTW_LAST_CALLS=N`, the last N calls of each thread, numbered across the
process) was printed only when a process faulted, and a hang does not
fault. So the runner now has `OTW_STALL_DUMP=S`: a host thread that,
every S seconds (three times), prints each process's call log, and asks
the CPU to print, at its next API call, its own view of the threads: the
ones nested on the host stack (`running`), the callback levels, and the
return addresses on the guest stack.

The reproduction runs the agent directly, 40 times, with a 150 s limit
(passing runs take 6 to 9 s), pinned to three of mini2's CPUs next to
four busy loops, as in #225:

```
OTW_LAST_CALLS=40 OTW_STALL_DUMP=60 OTW_TRACE_WAITS=1 \
  taskset -c 0-2 otw-vm --run ".../default-browser-agent.exe" --args "register-task ..."
```

## Hang one: the callback thread

One run of 40 hung after the background-task line. Firefox's process,
trimmed to the threads that matter:

```
[waits] process 0x1008 thread 4160 has waited 20 s for []
        (address 0x4821bf30 = Some([2]) waiting while [2], ...)
[calls] thread 4108 (first thread):
[calls]   #81953 api-ms-win-core-synch-l1-2-0.dll!WakeByAddressSingle([4821bf40]) from 0x62e0634b under way
[calls] thread 4160:
[calls]   #81962 KERNEL32.dll!OTW_IpChangeCallbacks([249]) from 0x7001278c under way
[calls]   #81965 IPHLPAPI.DLL!GetAdaptersAddresses([0, 6, 0, 4fe7b000]) from 0x6157c952 = 0x0
[calls]   ...
[calls]   #81974 api-ms-win-core-synch-l1-2-0.dll!WaitOnAddress([4821bf30, 4ffefb9f, 1, ffffffff]) from 0x10057eda under way
```

Thread 4160 is the thread #225 added. Firefox registers for IP interface
changes with `InitialNotification = TRUE`; OTW used to make that first
callback inside `NotifyIpInterfaceChange`, on the registering thread, and
the callback waited there for a lock. #225 moved it to a thread of its
own, started at a built-in entry, `OTW_IpChangeCallbacks`, "an ordinary
thread: when it waits for the lock it comes off the CPU".

The dump says otherwise. `OTW_IpChangeCallbacks` is **under way**: it is
still running, and the callback's `GetAdaptersAddresses`, registry reads
and finally `WaitOnAddress` were all made from inside it. The entry was
written as Rust that calls the program's callback (`call_guest_wide`),
and a callback OTW makes from Rust is a callback level of that thread:
when it returns, it returns into OTW's code. A thread at a callback level
cannot come off the CPU, because there is nowhere to put the host frame
under it. So the callback's `WaitOnAddress` could only wait in place.

And the lock's holder was under it. Thread 4108, the first thread, held
the Rust mutex (word 2: locked, with waiters), and its time slice was up
at a `WakeByAddressSingle`; the runner then lets the other threads run
nested inside that call, and 4160 was one of them.

```mermaid
sequenceDiagram
    participant T1 as thread 4108 (first thread)
    participant S as preempt / run_ready_threads
    participant E as OTW_IpChangeCallbacks (Rust)
    participant CB as Firefox's callback (thread 4160)

    T1->>T1: takes the lock (word = 1)
    T1->>S: WakeByAddressSingle: slice is up
    S->>E: run thread 4160, nested in T1's call
    E->>CB: call_guest_wide(callback, context, 0, MibInitialNotification)
    CB->>CB: lock held: word = 2, WaitOnAddress
    Note over CB: a callback level: cannot come off the CPU
    Note over T1: under way below it, holds the lock
    CB->>CB: parks, wakes every second, word still 2, forever
```

The #225 fix had moved the callback to another thread, but not off a
host frame. It worked most of the time because the new thread usually
ran at a moment when nobody held the lock.

### The fix

The thread now *becomes* the callback. `OTW_IpChangeCallbacks` looks the
registration up and, instead of calling the callback, sets the thread's
registers so that it goes on in the callback as its own code, the way
`OTW_ThreadStart` hands a new thread to `BaseThreadInitThunk`: RIP at the
callback, RCX = context, RDX = no row, R8 = `MibInitialNotification`,
RSP at the return address the kernel put on the new stack (the thread's
end). A 32-bit callback gets its three stdcall arguments on the stack
above that return address. Nothing of OTW's is under the callback any
more, so a wait in it takes the thread off the CPU like any other, the
first thread goes on and releases the lock.

```mermaid
sequenceDiagram
    participant T1 as thread 4108 (first thread)
    participant S as preempt / run_ready_threads
    participant CB as thread 4160 = Firefox's callback

    T1->>S: WakeByAddressSingle: slice is up
    S->>CB: run thread 4160 (its entry sets RIP = callback)
    CB->>CB: lock held: WaitOnAddress
    CB-->>S: comes off the CPU (call made again later)
    S-->>T1: WakeByAddressSingle returns
    T1->>T1: releases the lock
    T1->>S: next slice: 4160 runs, takes the lock, returns to the thread's end
```

## Hang two: a region that ended inside a page

The other kind printed nothing. Its dump, Firefox's first thread:

```
[calls] thread 4108:
[calls]   #4884501 ntdll.dll!NtQueryVirtualMemory([201, 1fff00, 0, 1fecd0]) from 0x444f14 = 0x0
[calls]   #4884502 ntdll.dll!NtQueryVirtualMemory([201, 1fff00, 0, 1fecd0]) from 0x444f14 = 0x0
[calls]   #4884503 ntdll.dll!NtQueryVirtualMemory([201, 1fff00, 0, 1fecd0]) from 0x444f14 under way
[stall] cpu at ntdll.dll!NtQueryVirtualMemory: running [4108] levels [] ...
```

Nothing is waiting here: one thread asks the same question, 4.9 million
times in the first minute, and always gets the same answer. The code at
`firefox.exe+0x44f0f` is a region walk, the kind Firefox's DLL-interception
code (`MMPolicy`) uses to find free address space near a module for its
trampolines:

```
loop:
    NtQueryVirtualMemory(process, address, MemoryBasicInformation, &mbi, 0x30, &len)
    if mbi.State == MEM_FREE: ... found
    address = mbi.BaseAddress + mbi.RegionSize
    if address <= limit: goto loop
```

It starts at a random place in the range it searches (that is why the
hang was rare and load had nothing to do with it), and it trusts that
`BaseAddress + RegionSize` is past the address it asked about. At
0x1fff00 it was not.

0x1fff00 is the 64-bit first thread's `NT_TIB.StackBase`. OTW maps the
first thread's stack up to 0x200000, but sets StackBase to the thread's
first RSP, `STACK_TOP` = 0x200000 - 0x100. (#172 had already given a
32-bit process's first thread the stack's page-aligned end, because
32-bit Firefox sizes its stack from it.) `VirtualQuery` describes a stack
from its TEB bounds, and a stack region ran up to StackBase:

| query | page | BaseAddress | RegionSize | BaseAddress + RegionSize |
|---|---|---|---|---|
| 0x1fef00 | 0x1fe000 | 0x1fe000 | 0x1f00 | 0x1fff00 |
| 0x1fff00 | 0x1ff000 | 0x1ff000 | 0xf00 | **0x1fff00** |

The walk asks for 0x1fff00, is told the region ends at 0x1fff00, and asks
for 0x1fff00 again. On Windows, a region is always a whole number of
pages, so the next address is always on another page.

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Ask: random start in the stack's top pages
    Ask --> Ask: base 0x1ff000 + size 0xf00 = 0x1fff00 (same page)
    Ask --> Next: fixed: base 0x1ff000 + size 0x1000 = 0x200000
    Next --> [*]: on to the next region
```

### The fix

A stack region now ends on a page boundary: `stack_region` rounds the
stack's base up to a page before it cuts the stack into its reserved,
guard and committed parts. The top page's region is 0x1ff000 + 0x1000,
and the walk goes on to 0x200000.

(The handle in those calls, 0x201, is not the caller: it is the child
process Firefox had just started, and OTW's `NtQueryVirtualMemory`
answers about the caller whatever the handle says. That is filed as
#247; it did not cause the loop, since the child's first thread has the
same stack layout.)

## Pinning it down

Unit tests, with no emulator and no Firefox:

- `the_callback_thread_runs_the_callback_as_its_own_code` (`nt6::net`):
  the thread's entry makes **no** call into the program; it asks the
  runner to go on at the callback with RCX/RDX/R8 = (context, 0,
  `MibInitialNotification`) and RSP at the thread's return address. With
  the old entry it fails: the callback is a `call_guest_wide`.
- `a_32_bit_callback_thread_finds_its_arguments_on_the_stack`: the same
  for stdcall.
- `the_initial_change_notification_is_made_in_the_call_where_no_thread_can_start`
  keeps the fallbacks: a runner with no threads, or one that cannot say
  where a new thread is, still gets the callback made directly.
- `a_stack_whose_base_is_not_page_aligned_ends_its_regions_on_a_page`
  and `a_walk_of_the_regions_always_goes_on` (`vmem`): with StackBase at
  0x1fff00, every walk from base + size, started anywhere in the stack,
  leaves each page and ends past the stack. Before the fix, the walk from
  0x1ff000 stays at 0x1fff00.

## The numbers

Each run: `default-browser-agent.exe register-task` on the headless
runner, hung if it has not ended after 150 s; mini2 pinned to three CPUs
with four busy loops, 15 ms time slices, `before` and `after` binaries
alternating in one job so both see the same load.

| batch | binary | runs | hung | which |
|---|---|---:|---:|---|
| 1 | master (#225's fixes) | 40 | 1 | callback thread |
| 2 | master | 40 | 1 | region walk |
| 2 | callback fix | 40 | 0 | |
| 3 | master | 54 | 5 | callback thread (all 5) |
| 3 | both fixes | 54 | 0 | |

Before: 7 hangs in 134 runs, both kinds. After: none in 94 (the third
batch ended when its 28-minute load window ran out). The region walk is
the rarer one, one hang in 134 runs here; its loop is pinned by the unit
tests rather than by these numbers.

## What it teaches

- **"On a thread of its own" is not enough; it has to be the thread's
  own code.** A callback OTW makes from Rust is a callback level wherever
  it runs. The test for #225 checked that the callback was not made in
  the registering call; it did not check how it was made on the new
  thread. The new test checks that no call into the program is made at
  all.
- **A memory region is a whole number of pages.** Code that walks
  `VirtualQuery` results relies on `BaseAddress + RegionSize` landing on
  the next region. Any bound OTW takes from somewhere else (a TEB, a
  first stack pointer) has to be rounded before it becomes a region's
  end.
- **A hang seen under load is not always about load.** The callback
  thread needed the first thread's slice to end while it held the lock,
  which load makes likelier. The region walk needed only an unlucky
  random start address; load just happened to be on when it was seen.
- **Dump every thread while it hangs, not when it dies.** The call log
  had been there since #124, but printed only on a fault. Printed on a
  timer, two hangs that looked alike ("Firefox never ended") told two
  different stories in one look: a call under way at a callback level,
  and one call made five million times.
- **An exit with status 1 and no summary is a watchdog, not the OOM
  killer.** The killer's signal is SIGKILL (exit "signal: 9"), and the
  kernel log names the process. Check both before chasing memory.
