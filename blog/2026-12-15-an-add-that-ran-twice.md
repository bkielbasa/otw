---
title: "An add that ran twice: leaving a JIT-compiled block after a store, not before it"
date: 2026-12-15
issue: [455]
tags: [emulation, unicorn, qemu, concurrency, firefox, debugging]
description: "32-bit Firefox's Snappy compressor read a match candidate at an address twice too large. The base had been added to it twice: the emulator, asked to stop by another thread, left the translated code right after an instruction's store and put the PC back to that instruction, which then ran again."
---

OTW runs Windows programs on its own kernel; for tests it also has a
headless runner on Linux that executes them on Unicorn (QEMU's TCG as a
library), with one Unicorn engine per guest thread over shared memory.
With that mode on, 32-bit Firefox's browser process died in about one start
in ten, always at the same instruction in `xul.dll`:

```
[eh] access violation reading 0x95bf0763 at 0x12cb29ea (thread 4208)
[eh] eax=00000000 ebx=00000000 ecx=95bf075f edx=4adf8008 esi=4adf8dff ...
```

The lesson turned out to be about emulators, not Firefox: a dynamic
translator may give up a block of translated code in the middle of a guest
instruction only at a point where the instruction can be run again from
the start. Before a memory access is such a point. After a store is not.

## What the code was doing

The instruction is `mov ebx, [ecx+eax+4]` in Snappy's compressor: ECX is a
match candidate, a pointer into the input found through a hash table, and
the loop compares four bytes at a time. Snappy's table holds 16-bit
offsets from the start of the input fragment, and the compiled code builds
the candidate in a stack slot:

```
movzx esi, word [eax+edx]      ; offset from the hash table
mov   [ebp-0x38], esi          ; candidate = offset
...
add   [ebp-0x38], edx          ; candidate += base of the input
mov   ecx, [ebp-0x38]
mov   ebx, [ecx+eax+4]         ; <- faults
```

A candidate is always base plus at most 0xffff, so 0x95bf075f looked like a
garbage table. The first guess was memory the allocator should have
zeroed. A diagnostic run that dumped the frame and the whole hash table on
the fault said otherwise: the table was clean (no entry at or past the
current position), and the input's base sat in the frame at `[ebp-0x58]`:

| run | base (EDX) | candidate (ECX) | ECX - 2 × base |
|---|---|---|---|
| 16 | 0x4adf8008 | 0x95bf075f | 0x74f |
| 18 | 0x4b63b008 | 0x96c769bf | 0x9af |
| 4  | 0x1bc47a70 | 0x3788f975 | 0x495 |

Each time the candidate was exactly twice the base plus a small, valid
offset (below the position the compressor had reached). The table was
fine; `add [ebp-0x38], edx` had run twice.

## Why an instruction runs twice

QEMU's translated code reaches memory through an inline TLB lookup; on a
miss, or for a page that also holds translated code, it calls a C helper
(the slow path). QEMU only leaves a translated block between blocks, at a
check at each block's start. Unicorn wants to stop right after an access
whose memory hook asked for a stop, so it checks after every access. OTW
had moved that check into the slow path for speed, where it did what
Unicorn's helper does:

```c
store_helper(env, addr, val, oi, retaddr, MO_LEUL);
if (cpu_loop_exit_requested(cpu))
    cpu_loop_exit_restore(cpu, retaddr);   /* PC := start of this instruction */
```

`cpu_loop_exit_restore` is the function QEMU uses to raise a fault from an
access: it longjmps out of the block and rebuilds the guest state for the
instruction that made the access, so that the instruction runs again from
the start. QEMU's front ends are written to make that safe at every
access: no register or flag is written before the last access that can
fault. But that is safe only *before* an access. After a store, the store
has already happened, and running the instruction again repeats it:

```mermaid
sequenceDiagram
    participant A as CPU A (Snappy)
    participant M as stack slot [ebp-0x38]
    participant B as CPU B (another thread)
    A->>M: load 0x74f (add [ebp-0x38], edx)
    B-->>A: uc_emu_stop (an unmap's barrier)
    A->>M: store 0x74f + base (slow path)
    Note over A: exit requested: leave, PC := add
    A->>M: load 0x74f + base (the add again)
    A->>M: store 0x74f + 2 × base
    A->>A: mov ebx, [0x95bf075f + 4]: access violation
```

With one CPU this almost never happens: the only stops are the run's own.
With a CPU per thread, OTW stops every other CPU whenever memory is
unmapped, so they apply the change before they touch memory again. Such a
stop lands in the few nanoseconds between an instruction's load and its
store now and then; if the store then takes the slow path (every unmap
flushes the TLBs, so the next access to each page misses), the instruction
runs twice.
Firefox's browser process unmaps memory all the time.

The same holds for every read-modify-write: `inc [m]`, `or [m], r`, `bts`,
`xadd` and, on a CPU without parallel atomics, `lock add`. Snappy was just
the one whose doubled value was a pointer.

## The fix

A store's slow path now looks for the exit before it stores, and leaves as
a fault on the store would; a load's slow path still looks after the load,
which is the same thing (nothing visible has changed yet). One exception kept
the look after the store too: Unicorn refuses a store to unmapped memory
by asking for an exit and returning without storing, and counts on that
look to turn it into a fault at the instruction. With the look moved, the
rest of the block ran on past the faulting store (an SEH test whose filter
repairs a faulting write caught it). A refused store still leaves right
after it; nothing was stored, so that is a fault. The bytes of a
store split across two pages are stored with no look in between, or a stop
after the first page's bytes would run the instruction again over its own
half-done store.

A unit test makes the window deterministic. An `out` instruction's hook asks
for a stop (I/O hooks do not look for exits after them), and the `add` right
after it keeps its data on a page that holds translated code, so its load
takes the fast path and its store the slow one:

```
out 0x80, al                ; hook: uc_emu_stop()
add dword [0x1800], 5       ; [0x1800] on the code's page
mov esi, 1
```

Started again where it stopped until it reaches the end, as OTW runs its
CPUs, the old engine left `[0x1800]` at 10 and the fixed one at 5.

On Firefox, 150-second starts two at a time on the same machine and
build: 4 of 20 starts faulted before (3 of them in Snappy), none of 40
after.

## What it teaches

- When a dynamic translator leaves a block in the middle of an instruction,
  it is the same thing as a fault there, and it is only correct where a fault
  would be: before the first side effect that is not repeated when the
  instruction runs again from the start. "After the access" sounds like
  the precise place to stop, but after a store it is too late.
- A value that is exactly twice what it should be (`2 × base + offset`) is
  worth a look before blaming the data: here it pointed straight at an
  instruction executed twice. Dumping the faulting frame, and the data
  structure the bad value supposedly came from, ruled out the first guess
  (an allocator handing out memory that was not zeroed) in one run.
- Rare stops are where these bugs hide. Upstream Unicorn has the same
  check after every access; with one CPU and no stops from other threads,
  the window almost never opens.
