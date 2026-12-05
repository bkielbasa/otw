---
title: "DEP switched on mid-run: giving a running emulated CPU a TLB hook it was not born with"
date: 2026-12-05
issue: [132, 116]
tags: [kernel, unicorn, memory, emulation, testing]
description: "An old 32-bit program that calls SetProcessDEPPolicy(PROCESS_DEP_ENABLE) got TRUE back and kept running its stack. In OTW's emulator runner, data is kept from running by a TLB fill hook, and a CPU only got the hook if DEP was on when it was made. The hook turns out to be a function pointer and a list entry: it can be added between two instructions."
---

Data execution prevention on Windows is per process. A 64-bit process
always has it; a 32-bit one has it when the image is marked `NX_COMPAT`, or
when the system policy says so, or when it asks for it itself with
`SetProcessDEPPolicy(PROCESS_DEP_ENABLE)`. That last one is a one-way
switch: once on, the process cannot turn it off again.

OTW runs programs two ways. On bare metal its own kernel builds the page
tables, and DEP is the no-execute bit. In the headless runner (the one the
tests use) each thread runs on a [Unicorn](https://www.unicorn-engine.org/)
CPU, and there is no page table at all: memory is mapped flat into the
emulator. DEP there is done with Unicorn's *virtual TLB*: OTW installs a TLB
fill hook, and every time the emulated CPU misses its TLB it asks the hook
for the page's rights. Pages the subsystem says are code come back
read/write/execute; everything else read/write only, so a fetch from it
stops the CPU and OTW raises an access violation (execute).

## The symptom

#116 implemented `SetProcessDEPPolicy` for 32-bit programs. On bare metal
it worked right away: every page of the process gets the NX bit, and code
then runs page by page as the subsystem allows. In the headless runner, a
program that started without DEP (an old image, not `NX_COMPAT`, under the
default OptIn policy) got `TRUE` back, `GetProcessDEPPolicy` said DEP was
on, and the program went on running its stack. `OTW_TRACE_DEP` said why:

```text
[dep] SetProcessDEPPolicy(0x1): DEP on (recorded only: the CPU back end cannot change it now)
```

The CPU had no TLB hook. `AddressSpace::install_dep`, called while the CPU
is built, only installed it when DEP was on at that moment: a process
without DEP should not pay for a hook call on every TLB miss. So when DEP
came on later there was nothing to tell the CPU about it.

```mermaid
sequenceDiagram
    participant P as program (not NX_COMPAT)
    participant S as subsystem
    participant A as AddressSpace
    participant C as Unicorn CPU
    Note over A,C: build: DEP off, no TLB hook installed
    P->>S: SetProcessDEPPolicy(1)
    S->>A: set_keep_data_from_running(true)
    A-->>S: false: the CPUs have no hook
    S-->>P: TRUE (recorded only)
    P->>C: call esp (code pushed on the stack)
    C-->>P: runs: nothing asks whether the page may run
```

## Can a hook be added to a running CPU?

The comment in `space.rs` said "a hook cannot be added to a CPU mid-run".
Reading OTW's vendored Unicorn says otherwise. Two things make the virtual
TLB work:

1. `uc_ctl(UC_CTL_TLB_TYPE, UC_TLB_VIRTUAL)`, which in
   `qemu/unicorn_common.h` is one assignment:

   ```c
   case UC_TLB_VIRTUAL:
       uc->cpu->cc->tlb_fill = unicorn_fill_tlb;
   ```

   The CPU's `tlb_fill` callback is swapped. Nothing is reset, nothing is
   retranslated. With OTW's flat mapping (no guest paging), the default
   `tlb_fill` and the virtual one with an identity mapping give the same
   addresses, so swapping them in the middle of a run changes nothing but
   who decides the rights.
2. `uc_hook_add(UC_HOOK_TLB_FILL)`, which appends to the hook list that
   `unicorn_fill_tlb` walks on every miss. Unicorn allows hooks to be added
   from inside a hook callback, which is where OTW is when the program
   calls `SetProcessDEPPolicy` (API calls are code hooks on the import
   thunks).

What is left is the cached state: TLB entries filled before, with every
page executable, and the translation-block jump cache, which lets the CPU
re-enter an already translated block without looking at the TLB. A TLB
flush (`uc_ctl_flush_tlb`) drops both: QEMU's `tlb_flush` clears the jump
cache too, so the next time the CPU wants a block on a page it has to go
through `get_page_addr_code`, which misses the TLB and asks the hook. The
DEP on/off switch that already existed for processes that *started* with
DEP relied on exactly that flush.

## The fix

`AddressSpace::hook_data_from_running` does it from the CPU that made the
call: mark DEP on in the record (no executable ranges yet), log the change
for other CPUs, install the hook on this CPU, flush its TLB. The CPU
backend's `set_keep_data_from_running` calls it when DEP comes on and the
CPU has no hook, and keeps the slot the hook reports denied fetches in.
From then on it is the same machinery as a process that started with DEP:
each code page is let run the first time it is fetched, if the subsystem
says it is code (the image's code sections, OTW's thunks, memory the
program made executable).

```mermaid
sequenceDiagram
    participant P as program
    participant S as subsystem
    participant A as AddressSpace
    participant C as Unicorn CPU
    P->>S: SetProcessDEPPolicy(1)
    S->>A: hook_data_from_running
    A->>A: DEP on, no executable ranges
    A->>C: tlb_fill = unicorn_fill_tlb, add TLB hook
    A->>C: flush TLB (and the jump cache)
    S-->>P: TRUE
    C->>A: fetch in .text: hook says data
    A->>S: is it code? yes: let 0x401000..0x402000 run
    P->>C: call esp
    C->>A: fetch on the stack: hook says data
    A->>S: is it code? no
    S-->>P: access violation (execute), 0xC0000005
```

The guest from the tests below, run with `OTW_TRACE_DEP=1`, shows each
step (`denied` is the page the hook refused, `eip` where the block was to
start; the 64-bit RIP column and the targets are left out):

```text
[dep] SetProcessDEPPolicy(0x1): DEP on
[dep] stopped: Err(EXCEPTION), denied Some(401000), eip 0x401008
[dep] code may run in 0x401000..0x501000           <- its own code, right after the call
[dep] stopped: Err(EXCEPTION), denied Some(70000000), eip 0x70000000   <- OTW's import thunks
[dep] stopped: Err(EXCEPTION), denied Some(801000), eip 0x801000
[dep] code may run in 0x801000..0x802000           <- the PAGE_EXECUTE_READWRITE page
[dep] stopped: Err(EXCEPTION), denied Some(1ff000), eip 0x1ffefc
[dep] code was to run in data at 0x1ffefc          <- the stack
guest exited with status 0xc0000005 after 3 API calls
```

The very first refusal is the program's own `.text`, at the instruction
after the `call [SetProcessDEPPolicy]` returned: the flush had dropped the
entry for the page the CPU was running in, so even the caller had to be
let in again. The same program without the call (`DEPOLD.EXE`) prints
nothing and exits with `0x00011234`.

There is one limit. A hook can only be added to the CPU of the thread that
is in the call: OTW cannot reach into another host thread's Unicorn instance
while it runs. 32-bit processes run all their threads on one CPU (only
64-bit ones get a CPU per thread with `OTW_PARALLEL_THREADS`), and
`SetProcessDEPPolicy` is for 32-bit processes only (a 64-bit caller gets
`ERROR_NOT_SUPPORTED`), so in practice the caller's CPU is the only one.
If there ever is another one attached, the call still records the policy
and says so in the trace, as before.

## Tests

- `tests/dep_vm.rs` has a third guest, `DEPSET.EXE`, built by
  `scripts/build-dep-pe.py` like the other two: not `NX_COMPAT`, it calls
  `SetProcessDEPPolicy(1)` first, then runs code in a `PAGE_EXECUTE_READWRITE`
  page (allowed) and then on its stack. It ends with `0xC0000005`; before
  the fix it ran on and exited with `0x11234`, as `DEPOLD.EXE` (which does
  not ask) still does.
- `space::tests` runs a bare Unicorn CPU against the address space: two
  `nop`s on a data page run while DEP is off; `set_keep_data_from_running`
  alone cannot turn it on; after `hook_data_from_running` the same
  `emu_start` stops with `UC_ERR_EXCEPTION` and the denied page in the
  slot; after `allow_execute` it runs again; off and on again goes through
  the hook it now has. A second test pins that nothing changes while
  another CPU is attached.

## What it teaches

- **Check the "cannot" in a comment against the code.** The limit that kept
  this from working was an assumption about the emulator, not a property of
  it. In Unicorn, the virtual TLB is a callback pointer and a hook list,
  both of which can change at any instruction boundary.
- **The flush is the real switch.** Whatever decides rights is only asked
  on a miss. Turning a policy on means forgetting every answer given under
  the old one: TLB entries and the jump cache that bypasses the TLB.
- **Do not pay for what nobody asked for, but keep the door open.** Old
  32-bit programs without DEP still run without a hook call on every TLB
  miss; the hook arrives only when one of them asks for DEP.
