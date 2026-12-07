---
title: "A heap that could not grow: 346 MiB for one patched DLL in Firefox's updater"
date: 2026-12-07
issue: [157]
tags: [firefox, memory, kernel32, debugging, testing]
description: "Firefox's updater gave up on xul.dll with BSPATCH_MEM_ERROR. It holds the old file and the uncompressed patch in memory at once, 172 and 174 MiB, and OTW's process heap had a fixed size. A 64-bit process's heap now grows from the address space as a Windows heap does, and the real 161.0 to 161.0.1 update stages byte for byte."
---

Firefox updates itself by downloading a MAR (Mozilla ARchive) and starting
`updater.exe` to *stage* it: the updater copies the program folder to
`Program Files\Mozilla Firefox\updated` and patches that copy while the
browser keeps running. At the next start the staged folder replaces the old
one. Since the signature check before this step works under OTW (see
[A signature read backwards](2026-12-07-a-signature-read-backwards.md)),
Firefox 161.0 downloaded Mozilla's partial update to 161.0.1 (12,566,848
bytes) and started the updater. All 44 patches were prepared, and then:

```
EXECUTE PATCH AccessibleMarshal.dll
EXECUTE PATCH xul.dll
### execution failed
...
Writing status to file: failed: 12
```

Error 12 is `BSPATCH_MEM_ERROR`: a `malloc` inside bspatch returned NULL.
Nothing was staged, and Firefox would try again later with the complete
update (about 100 MB).

## Reproducing it without Firefox

Waiting for Firefox to find and download an update takes minutes and needs
the network. The updater can also be started the way Firefox starts it,
with a patch folder that holds `update.mar` and an `update.status` that
says `pending`:

```
updater.exe 3 C:\updates\0 "C:\Program Files\Mozilla Firefox"
            "C:\Program Files\Mozilla Firefox\updated" first -1
```

The arguments are the argument version (3), the patch folder, the
installation, the folder to apply to, which invocation this is (`first`,
not the elevated `second`), and the process to wait for. `-1` means no
process, and it is also what makes the updater stage rather than apply. A
first try without `first` ended at once, with no log: the updater checks
its arguments before it opens `update.log`, and it reports bad ones only on
stderr.

With that command line in OTW's headless runner (`otw-vm --run`), the
failure came back in 40 seconds, the same `failed: 12`. With
`OTW_TRACE_API=HeapAlloc` on, the updater's CRT (linked statically, so its
`malloc` is a `HeapAlloc` on the process heap) asked for these large blocks
while it worked through the files:

| HeapAlloc size | bytes | what |
|---|---|---|
| `0x0171a280` | 24,224,384 | dxcompiler.dll, the old file |
| `0x0171a28c` | 24,224,396 | its patch's blocks |
| `0x0ac32480` | 180,561,024 | xul.dll, the old file |
| `0x0ae4b68c` | 182,761,100 | its patch's blocks: **NULL** |

The updater reads the old file whole (so it can check its CRC before it
changes anything) and keeps that buffer while bspatch runs. bspatch then
allocates one buffer for the patch's control, diff and extra blocks:
`malloc(header->cblen + header->difflen + header->extralen)`. Mozilla's
bspatch format stores those blocks uncompressed (the MAR compresses the
whole patch file with xz), and the diff block is as long as the new file.
So patching a 172 MiB DLL needs 172 MiB plus 174 MiB of heap at the same
time. The new file is written straight to disk and needs none.

## Where OTW's heap ended

OTW keeps a process's heap bookkeeping on the host side (a free list of
address ranges), and the memory behind it is guest memory at fixed places:
a 120 MiB range low in the address space, and for a 64-bit process a second
range of 256 MiB at `0x5000_0000`. That was all. Neither block fits in
the 120 MiB range, so both had to come from the 256 MiB range, and two
blocks of 172 and 174 MiB do not fit in 256 MiB.

```mermaid
flowchart LR
    subgraph before["Before: fixed ranges"]
        A["0x0080_0000<br/>120 MiB<br/>small blocks"]
        B["0x5000_0000<br/>256 MiB<br/>old xul.dll 172 MiB<br/>84 MiB free"]
        C["pool 0x4000_0000 .. NTDLL<br/>about 3 GiB, VirtualAlloc only"]
        R1["HeapAlloc 174 MiB"] -->|"no free range fits"| X["NULL -> BSPATCH_MEM_ERROR"]
    end
    subgraph after["After: the heap grows"]
        A2["0x0080_0000<br/>120 MiB"]
        B2["0x5000_0000<br/>256 MiB<br/>old xul.dll"]
        G["0x4013_0000<br/>174 MiB reservation<br/>MEM_COMMIT, PAGE_READWRITE<br/>given to the heap"]
        R2["HeapAlloc 174 MiB"] -->|"heap full: reserve from the pool"| G
    end
```

The rest of the 4 GiB OTW gives a 64-bit process was free: the pool
VirtualAlloc takes reservations from runs from `0x4000_0000` up to the
system DLLs, about 3 GiB. The heap just had no way to ask for it.

A Windows heap is not a fixed range. `HeapCreate` reserves a segment and
commits it as it fills, adds segments when one runs out, and hands large
blocks (from about half a megabyte up) straight to `VirtualAlloc`. A process
heap only fails when the address space or the commit limit runs out, and
neither is close at 350 MiB in a 64-bit process.

## The fix

The process heap of a 64-bit program now grows. When `HeapAlloc`,
`HeapReAlloc` or the UCRT's `malloc`, `calloc` and `realloc` find no free
range big enough, OTW reserves and commits a new region from the pool,
exactly as `VirtualAlloc(NULL, size, MEM_RESERVE | MEM_COMMIT,
PAGE_READWRITE)` would, and adds it to the heap's free list. The region is
at least 16 MiB (so a heap that fills with small blocks grows in steps,
not one call at a time), or the block's size rounded up to 64 KiB. Because
it is an ordinary reservation, `VirtualQuery` reports it as committed
private read-write memory, as Windows reports a heap segment. If the
process made an executable heap (`HEAP_CREATE_ENABLE_EXECUTE`), the region
is `PAGE_EXECUTE_READWRITE` instead.

On the bare-metal kernel this costs nothing up front: a reservation is a
range the page-fault handler may fill, so only the pages bspatch touches
get physical memory. 32-bit processes keep the old behaviour. Their
`VirtualAlloc` is still served from the heap, so the heap cannot be grown
from it.

With the fix, the trace shows one growth, for exactly the block that had
failed:

```
[vmem] heap full for 0xae4b68c bytes: grown by 0xae50000 at 0x40130000
```

and `update.log` ends:

```
FINISH PATCH xul.dll
...
FINISH PATCH firefox.exe
succeeded
Writing status to file: applied
```

## Checking the result byte for byte

`applied` means the updater thinks the copy is right. To check it, I
unpacked Mozilla's *complete* 161.0.1 update (a MAR of 76 xz-compressed
files, read with a 20-line Python script) and compared SHA-256 sums with the
staged folder. All 75 installed files were identical, xul.dll
(180,624,512 bytes) included. The 76th entry, `updatev3.manifest`, is the
update's own instruction list and is not installed. Then Firefox was started
from the staged folder with a fresh profile, and the `compatibility.ini` it
wrote says
`LastVersion=161.0.1_20261130185826/20261130185826`: Firefox 161.0.1,
running under OTW, patched by its own updater under OTW.

The same check on the bare-metal kernel, in a QEMU VM with 3 GiB: drive C:
held Firefox 161.0 and the update, and an elevated Command Prompt ran the
same command line. The updater finished in under a minute, and its log ends
with `FINISH PATCH xul.dll`, `succeeded` and `Writing status to file:
applied`. (From an unelevated Command Prompt it stopped at once with
`failed: 44`. That is a different bug: removing a lock file that does not
exist in Program Files said "access denied" where Windows says "not found",
#162.)

```mermaid
sequenceDiagram
    participant U as updater.exe (CRT)
    participant H as OTW HeapAlloc
    participant V as OTW virtual memory
    U->>H: HeapAlloc(180,561,024) old xul.dll
    H-->>U: 0x5000_xxxx (256 MiB range)
    U->>H: HeapAlloc(182,761,100) bspatch blocks
    H->>H: no free range fits
    H->>V: reserve + commit 0xae50000 from the pool
    V-->>H: 0x4013_0000
    H-->>U: 0x4013_0000
    U->>U: bspatch writes the new xul.dll to disk
    U->>U: status "applied"
```

## Tests

Unit tests of OTW alone pin it down with the sizes the updater asked for:

- a 64-bit heap that already holds the old xul.dll grows for the 174 MiB
  block, the two blocks don't overlap, the new memory is committed
  `PAGE_READWRITE` to `VirtualQuery`, and a freed block is reused without
  growing again;
- a heap grows by at least 16 MiB, and the next small blocks come from that
  growth;
- a 32-bit heap does not grow;
- `HeapAlloc` and `HeapReAlloc` through the kernel32 dispatcher succeed for
  these sizes, and the reallocated block's old copy is freed.

A real-program test (`tests/firefox_update.rs`, run with `make test-real`)
stages the real partial update in the headless runner and checks that
`update.status` says `applied`, that every prepared patch was executed and
finished, and that the staged `application.ini` says `Version=161.0.1`. It
takes about 45 seconds. It needs Firefox 161.0's program folder and
Mozilla's MAR, neither of which ships with OTW (`OTW_FIREFOX_DIR`,
`OTW_FIREFOX_UPDATE`).

## What it teaches

- A fixed-size heap is a limit no Windows program expects. Programs treat
  `malloc` returning NULL for 174 MiB in a 64-bit process as impossible, and
  the failure looks like a bug in the program (here, error 12 deep in an
  update log) rather than in the OS.
- Trace sizes, not just failures. The list of large `HeapAlloc` calls showed
  at once that the updater holds two buffers, and the sum explained the
  limit it hit.
- Mozilla's bspatch keeps the whole uncompressed patch in memory. A
  "small" 12 MB update needs about 350 MiB of heap to patch one DLL.
