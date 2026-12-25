---
program: stack2073.c
issues: [2073]
prints: "(#2073) the TEB's StackBase, StackLimit, DeallocationStack and GuaranteedStackBytes of the first thread and of CreateThread threads with the regions VirtualQuery shows of their stacks; what reading a stack's guard pages does (StackLimit after, the regions), above StackLimit and near the bottom too; a PAGE_GUARD page outside any stack; a stack the program reserved and wrote into the TEB, run on or not, DeallocationStack the old one's, above 4 GiB; reading to the end of a stack, with and without SetThreadStackGuarantee"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/stack2073-x64-windows.txt
  - crates/otw-win32-core/src/win32/testdata/stack2073-x86-windows.txt
---

# stack2073: `stack2073.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `stack2073.c` (x86 and x64, MSVC, no C runtime: `/ENTRY:start /NODEFAULTLIB`; workflow `stack2073.yml`, one run of the program per round: none, `made1`..`made6`, `overflow`, `guarantee`) | (#2073) Stack fields and regions of the first thread and of new threads; reads of guard pages (a three-byte read thunk, a vectored handler that logs the exception and skips the read); stacks the program made (a 1 MiB reservation, its top 64 KiB committed, one PAGE_GUARD page under it, the TEB's fields written, the stack switched to by a small thunk); reading page by page to the end of a stack. Addresses relative to the stack's StackBase. | `crates/otw-win32-core/src/win32/testdata/stack2073-x64-windows.txt` (Server 2025 x64), `stack2073-x86-windows.txt` (Server 2025 x86, without the rounds `made5`/`made6`, which are x64 only) |

## Runs

- Run 51705631348 (2026-12-25, branch `ci-2073`): Windows Server 2025
  and Server 2022, x86 and x64; the rounds were not told apart (the
  command line's trailing space), so only the first round is from it.
- Run 51705871704 (2026-12-25, branch `ci-2073`): all rounds. The four
  outputs agree but for how far the first thread's stack (and a new
  thread's) had grown before the program looked.

## What Windows does

- Every thread's TEB has DeallocationStack, the stack's allocation base
  (what VirtualQuery says of the stack pointer); GuaranteedStackBytes is
  0. StackLimit is where the committed part starts; under it are guard
  pages, committed PAGE_READWRITE | PAGE_GUARD: three in a 64-bit
  process, two in a 32-bit one (WOW64); the rest down to
  DeallocationStack is reserved.
- A read of a guard page whose address is in [DeallocationStack,
  StackBase) of the current TEB is not seen by the program: that page
  loses its guard bit, StackLimit becomes that page (moving up too, for
  a guard page above StackLimit), and the guard-page count of pages
  under it become guard pages (committed first; a committed page loses
  nothing but becomes a guard page). Guard pages between are left as they
  were. The stack pointer plays no part: a stack the program reserved
  itself and described in the TEB grows the same whether it runs on it
  or not, above 4 GiB too, and with DeallocationStack still the old
  stack's when that lies below the new one. With DeallocationStack above
  the page, or a TEB that does not describe the stack, the read is
  STATUS_GUARD_PAGE_VIOLATION (0x80000001, parameters [0, address]).
- A PAGE_GUARD page anywhere else (VirtualProtect, or VirtualAlloc
  MEM_COMMIT with PAGE_GUARD): STATUS_GUARD_PAGE_VIOLATION once, then
  the page is an ordinary committed one. A read of reserved memory below
  it: an access violation.
- At the end of a stack: when the guard pages under the page read would
  reach the stack's bottom page, the read is STATUS_STACK_OVERFLOW
  (0xC00000FD, parameters [0, address]), StackLimit is the page above
  the bottom one, everything from there up is committed without guard
  pages. A read below is then an access violation (0x3A growths of a
  0x40000 stack from StackLimit base-0x2000 on x64; 0x3C from base-0x1000
  on x86).
- SetThreadStackGuarantee(&size) returns TRUE and writes the previous
  size back; a larger size goes into GuaranteedStackBytes and the guard
  pages under StackLimit become that size and one page more (0x5000: six
  pages, both bitnesses) at once and at each growth; a smaller one is
  ignored (0x5000 stays).

## Tests

`crates/otw-win32-core/src/win32/vmem/guard_tests.rs` replays the rounds
of both files through `vmem::guard` (a 64-bit stack in a reservation
above 4 GiB, a 32-bit one low: reserved low memory is readable in OTW,
so the access violations below the guard pages are replayed for 64-bit
only); `crates/otw-kernel/src/cpu/guard_page_tests.rs` the runner's part
(`SystemCalls::guard_page`), `crates/otw-kernel/src/layout.rs` a 32-bit
thread's DeallocationStack.
