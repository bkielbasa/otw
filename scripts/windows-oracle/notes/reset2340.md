---
program: reset2340.c
issues: [2340, 2341]
prints: "VirtualAlloc's MEM_RESET and MEM_RESET_UNDO: what each returns for every argument (protections, unaligned ranges, other allocation types) and kind of memory (reserved, decommitted, freed, two allocations, views, an image, the heap, the stack); the pages' contents and working set after a reset, a trim, a read, a write; what an undo answers after each, after a partial undo, a discard, an offer, and once the system took the pages (round p); the process's commit charge, the system's commit left and the working set through a block's life (commit, touch, reset, discard, offer, decommit, recommit, release)"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/reset2340-windows.txt
---

# reset2340: `reset2340.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `reset2340.c` (`cl /nologo /W3 /MT reset2340.c`, x86 and x64, no manifest; `reset2340.exe > reset2340.txt`, round b `reset2340.exe b`, round p (x64 only) `reset2340.exe p`; workflow `reset2340.yml` on branch `ci-2340`, `windows-2025` and `windows-2022`) | `SECTION CASE: ...` lines: `ret base+OFFSET err E` or `ret NULL err E` per VirtualAlloc (the last error set to 0 before it), `pages same/zero/other/fault` per page of a block of four, `working set in/out` per page, `query size state protect type`; the COUNT lines give the process's commit charge and the system's commit left as changes in eighths of a 256 MiB block, and how much of the block is in the working set | `crates/otw-win32-core/src/win32/testdata/reset2340-windows.txt` (Server 2025, x64: the first round, then PART and PRESSURE), replayed by `reset_tests.rs` and `commitcharge_tests.rs` (otw-win32-core); the COUNT lines are also what `demand_zero/tests/charge.rs` (otw-kernel) and `vmem/charge_tests.rs` follow |

OTW answered success to MEM_RESET and kept every page (#2340), and its
kernel's commit charge treated a decommit and a discard alike (#2341).
Runs 51922154454 (the first round; its `pages` lines compared against a
wrong pattern and are not kept) and 51922485213 (all three rounds, kept),
2026-12-26, Windows Server 2025 10.0.26100 and Server 2022 10.0.20348.
x86 and x64 and the two Windows versions answered the same (the size of
the free range after a release, an address-space size, is left out).
Round p takes as much memory as the machine has, so it runs last, in a
step of its own that may fail. What they showed:

- Arguments: MEM_RESET and MEM_RESET_UNDO are taken alone; with
  MEM_COMMIT, MEM_RESERVE, MEM_TOP_DOWN, MEM_WRITE_WATCH, MEM_LARGE_PAGES
  or each other ERROR_INVALID_PARAMETER (87). Size 0 is 87. The
  protection is checked and not used: 0 is 87, 0x12345
  ERROR_NOT_SUPPORTED (50), PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
  PAGE_EXECUTE_READWRITE and PAGE_READWRITE|PAGE_GUARD are taken and the
  pages keep the protection they had.
- The range: the whole pages inside it (address rounded up, end rounded
  down), the first of them returned. A page and a half from a page
  boundary is one page; 0x1000 bytes from the middle of a page, 16 bytes
  in a page, 100 bytes from its start: ERROR_INVALID_ADDRESS (487). NULL
  is 487. Past the allocation, freed memory, or across two allocations:
  487.
- Kinds of memory: committed private pages of any protection (read-only,
  no access, execute-read-write, guard, mixed) are reset and undone, and
  keep their protection. Reserved and decommitted pages: the reset
  succeeds and changes nothing (still reserved), the undo is ERROR_BUSY
  (170). A view of the paging file and the heap's pages are taken; a
  view of a file and an image (data and headers) are
  ERROR_USER_MAPPED_FILE (1224) for both. The page of the stack in use:
  reset taken, undo 170 (it was written meanwhile).
- Contents: after a reset the pages read as before, also after the
  working set was emptied (SetProcessWorkingSetSize(-1, -1)) on a
  machine with memory to spare, whether read first or not; the working
  set shows them out and a read brings them in.
- MEM_RESET_UNDO: succeeds when every page of the range is reset (the
  contents are whole), once: a second undo is 170, as is an undo of
  pages never reset. An undo that fails takes the whole range out of the
  reset state (middle pages reset, undo of all four 170, undo of the
  middle then 170; the same with the first two). Parts of a reset range
  can be undone one by one. A page written after the reset is reset no
  longer (undo 170, the new contents kept); a page read stays reset. A
  protection change and a commit of the committed pages leave the
  state; a decommit and commit end it (pages zero). Never-touched pages
  can be reset and undone.
- Under memory pressure (round p: a 256 MiB block reset and out of the
  working set, then as much memory committed and touched as the machine
  has): the undo is NULL with ERROR_BUSY (170), the block reads as
  zeros, and a block beside it that was not reset kept its contents. A
  second undo is 170 again.
- With the other calls: DiscardVirtualMemory leaves the pages reset
  (an undo right after succeeds, over zeros; once written or read they
  are not: 170). Offered pages are reset no longer (reset, offer,
  reclaim: contents kept, undo 170). A reset and undo of offered pages
  succeed and end the offer in a way ReclaimVirtualMemory answers 170
  to; a reclaim of reset pages that were not offered is 87.
- The charge (COUNT): the process's commit charge (PagefileUsage, the
  same as PrivateUsage) rises by the block's size when it is committed,
  before any page is touched, and the system's commit left
  (GlobalMemoryStatusEx's ullAvailPageFile) falls by as much. Touching,
  resetting, emptying the working set, discarding, offering and
  reclaiming change neither. Half the block decommitted takes half off
  both, all of it all; committed again it is charged whole at once with
  nothing in the working set, and reads as zeros; a release leaves
  nothing. The working set: in after a touch, out after a trim, a
  discard or an offer, in again after a read or a reclaim.

Not measured: which of 0x12345's bits makes the protection
ERROR_NOT_SUPPORTED (OTW answers 50 for any bit beyond the page
protections); addresses below 64 KiB; the commit that fails at the
commit limit (its error code).

What OTW does with it is in `crates/otw-win32-core/src/win32/reset.rs`
(the module comment lists where it differs: a write does not end the
reset state, a view of a file is taken, a discard leaves no reset
state, and the pages are given back at the reset rather than under
pressure).
