---
program: stack2587.c
issues: [2587]
prints: "(#2587) the stacks of programs whose PE headers ask for other reserves and commits: the first thread's, CreateThread's and _beginthreadex's by size and STACK_SIZE_PARAM_IS_A_RESERVATION, CreateFiber(Ex)'s, RtlCreateUserThread's and NtCreateThreadEx's, the thread pool's, timers' and registered waits'; the TEB's bounds against VirtualQuery and GetCurrentThreadStackLimits; StackLimit as a stack grows; the stack overflow, what is left for its handler, SetThreadStackGuarantee, _resetstkoflw; a 3 MB frame; the memory of 64 and 1000 threads; CreateProcess's error for a reserve that does not fit"
kept_as:
  - crates/otw-kernel/src/testdata/stack2587-windows.txt
---

# stack2587: `stack2587.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `stack2587.c` (x86, x64 and ARM64, MSVC; workflow `stack2587.yml`: copies of the program with other values in its header, each started by CreateProcess, a round each) | (#2587) The stack's size (StackBase less DeallocationStack), StackLimit and VirtualQuery's regions relative to StackBase, whether the three sources of bounds agree; for the overflow the exception, its parameters and the stack pointer relative to the stack's bottom | `crates/otw-kernel/src/testdata/stack2587-windows.txt` (the sizes, a selection of the last run's lines) |

## Runs

Windows Server 2025 and 2022 (x86, x64), Windows 11 on ARM64, branch
`ci-2587`, 2026-12-29.

- Run 52405610076: the first thread, threads, fibers, growth, overflow.
- Run 52406205277: more headers for threads and fibers: the least of
  256 KiB is the first thread's only.
- Run 52406687978: all rounds, with the pool's threads and the native
  calls. The kept lines are its. All five machines agree on every size
  a 32-bit process has room for.

## What Windows does

- A new thread or fiber: the commit is the caller's, or the header's, or
  0x4000; the reserve the caller's, or the header's, or 1 MiB (each the
  first that is not 0). The commit less than the reserve (as given, not
  rounded): the reserve in whole 64 KiB. Else: the commit in whole
  megabytes.
- CreateThread's and _beginthreadex's size is the commit, or with
  STACK_SIZE_PARAM_IS_A_RESERVATION the reserve (the commit then the
  header's). CreateFiberEx, RtlCreateUserThread and NtCreateThreadEx
  take both. The threads of work items, timers and registered waits are
  made with neither. (A header of 0, 0 gave those 64 KiB.)
- The first thread: the same from the header, its reserve raised to
  0x40000 first.
- The TEB's DeallocationStack and StackBase, GetCurrentThreadStackLimits
  and VirtualQuery's AllocationBase agree for every stack, which starts
  on 64 KiB.
- Under StackLimit are three guard pages (x64, ARM64) or two (x86);
  StackLimit goes down a page at a time as the stack is used.
- The end: STATUS_STACK_OVERFLOW (0xC00000FD, parameters [1, address]),
  StackLimit one page above the bottom, the stack committed whole. The
  stack pointer is then about 0x2E80 (x86) or 0x3E90 (x64) bytes above
  the bottom, with SetThreadStackGuarantee(0x10000) 0x11BE0; on Server
  2025 x64 some runs without the guarantee ended with 0xC0000005 before
  their handler. _resetstkoflw returns 1 and the guard pages are back.
- A 3 MB frame ends the program with 0xC00000FD at a reserve of 1 MiB
  and runs at 8 MiB.
- A reserve costs addresses only: 1000 threads take the commit from 0.6
  to 31.7 MB at 8 MiB each and to 33.1 MB at 256 MiB each (x64). A
  32-bit program gets 6 threads of 256 MiB or about 244 of 8 MiB, then
  error 8; CreateThread of 0x7FFF0000 as a reservation is error 487.
- CreateProcess of a program whose reserve does not fit: 0x7FF00000 in a
  32-bit one is error 8, 0xC0000000 error 87; 0x800000000000 in a 64-bit
  one error 87 (0x400000000000 runs).

## Tests

`crates/otw-kernel/src/stack_tests.rs` replays the sizes, and places
first stacks; `crates/otw-kernel/src/cpu/stack_tests.rs` and
`cpu_arm64/stack_tests.rs` run programs down to the bottom of such
stacks and make and end threads;
`crates/otw-win32-core/src/win32/sync/stack_size_tests.rs` replays
CreateThread and the native calls, the errors and the bounds;
`crates/otw-win32-core/src/win32/nt6/fiber_tests.rs` CreateFiberEx.
