---
program: stack2935.c
issues: [2935]
prints: "(#2935) HotSpot-style stack guard pages on the first thread's stack, CreateThread stacks, another live thread's stack and a stack above 4 GiB: VirtualAlloc(MEM_COMMIT), VirtualProtect(PAGE_GUARD), VirtualQuery, VirtualFree(MEM_DECOMMIT), recommit, unaligned ranges, NtAllocate/NtProtect/NtFreeVirtualMemory and VirtualFree's refusals"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/stack2935-windows.txt
---

# stack2935: `stack2935.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `stack2935.c` (`cl /nologo /W3 /GS- /MT stack2935.c`, x86 and x64; `stack2935.exe`, and `stack2935.exe high` on x64; workflow `stack2935.yml` on branch `ci-2935`, `windows-2025` and `windows-2022`) | (#2935) `SECTION CASE: ...` lines and `VirtualQuery` walks relative to `dealloc` (`TEB.DeallocationStack`) or `limit` (`TEB.StackLimit`): creating and removing HotSpot-style stack guard pages on the first thread's stack, `CreateThread` stacks (`0x40000` reservation and `0x20000` commit), another live thread's stack, and (x64) a stack above 4 GiB; unaligned `VirtualAlloc` / `VirtualProtect` / `VirtualFree` and `Nt*VirtualMemory`; `VirtualFree` and `NtFreeVirtualMemory` refusals | `crates/otw-win32-core/src/win32/testdata/stack2935-windows.txt` (Server 2025 x64: `stack2935.txt` followed by `stack2935-high.txt`) |

## Runs

- Run 53280807653 (2027-01-02, branch `ci-2935`): Windows Server 2025
  and Server 2022, x86 and x64. Server 2025 and Server 2022 agree line
  for line on both architectures; x86 and x64 agree on every line except
  the initial `StackLimit` of the `0x40000` worker before touching its
  guard page (`dealloc+0x3d000` on x64 vs `dealloc+0x3e000` on x86) and
  whether decommitting inside `[StackLimit, StackBase)` updates the
  32-bit WOW64 TEB's `StackLimit` (`limit_unchanged=0` on native x64 vs
  `1` on WOW64 x86).

## What Windows does

- A thread's stack `[DeallocationStack, StackBase)` is an ordinary
  `MEM_PRIVATE` reservation with `AllocationBase = DeallocationStack`
  (64 KiB aligned) and `AllocationProtect = PAGE_READWRITE (0x4)`.
- Uncommitted pages in the stack (`MEM_RESERVE`, `Protect = 0`) refuse
  `VirtualProtect` with `ERROR_INVALID_ADDRESS` (487).
- OpenJDK HotSpot's stack guard page sequence at `[dealloc, dealloc+0x4000)`:
  `VirtualAlloc(dealloc, 0x4000, MEM_COMMIT, PAGE_READWRITE)` returns
  `dealloc` (`State = MEM_COMMIT`, `Protect = 0x4`); `VirtualProtect` to
  `PAGE_READWRITE | PAGE_GUARD` returns `1` with `old = 0x4` (`Protect =
  0x104`); `VirtualFree(dealloc, 0x4000, MEM_DECOMMIT)` returns `1` and
  coalesces the range back into the surrounding `MEM_RESERVE` region
  (`Protect = 0`). Reading a decommitted page raises
  `STATUS_ACCESS_VIOLATION` (`0xC0000005`, not `STATUS_GUARD_PAGE_VIOLATION`),
  `VirtualProtect` refuses it with 487 again, and a subsequent
  `VirtualAlloc(..., MEM_COMMIT, PAGE_READWRITE)` succeeds and reads back
  as zeros.
- Partial protection changes and partial `MEM_DECOMMIT` inside the
  stack split `VirtualQuery` regions on page boundaries; decommitting
  across a mix of committed guard pages and already-reserved pages, or
  already-reserved pages alone, succeeds and coalesces into `MEM_RESERVE`.
  Decommitting after stack growth moved `StackLimit` down to
  `dealloc+0x7000` succeeds as well, as does operating on another live
  thread's stack (`CROSS`) or decommitting inside `[StackLimit, StackBase)`
  (`COMMITTED`) or on a stack reservation above 4 GiB (`HIGH64`).
- Unaligned `address` and `size` (`dealloc+0x800`, `0x1000`) round the
  start down to `dealloc` and the end `(address + size)` up to
  `dealloc+0x2000` in `VirtualAlloc(MEM_COMMIT)`, `VirtualProtect`,
  `VirtualFree(MEM_DECOMMIT)`, and `NtAllocate` / `NtProtect` /
  `NtFreeVirtualMemory` (which write back `base = dealloc` and
  `size = 0x2000`).
- `VirtualFree(dealloc, 0, MEM_DECOMMIT)` (`size == 0` at `AllocationBase`)
  succeeds and decommits the whole stack reservation; at an interior
  address (`dealloc+0x1000`) `size == 0` fails with 487
  (`NtFreeVirtualMemory`: `0xC000009F`, `STATUS_FREE_VM_NOT_AT_BASE`),
  both for `MEM_DECOMMIT` and `MEM_RELEASE`.
- `VirtualFree` with `MEM_RELEASE` and non-zero `size` fails in user mode
  with `ERROR_INVALID_PARAMETER` (87); `MEM_DECOMMIT | MEM_RELEASE` or
  `dwFreeType == 0` fails with 87 (`0xC00000F2`); `NULL` fails with 487
  (`0xC00000A0`); `MEM_DECOMMIT` running past the end of the stack into
  `MEM_FREE` or an adjacent reservation fails with 87 (`0xC000001A`,
  `STATUS_UNABLE_TO_FREE_VM`).

## Tests

`crates/otw-win32-core/src/win32/vmem/stack_tests.rs` replays
`stack2935-windows.txt` on 32-bit, 64-bit, cross-thread and >4 GiB
stacks.
