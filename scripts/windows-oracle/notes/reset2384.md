---
program: reset2384.c
issues: [2384]
prints: "MEM_RESET and MEM_RESET_UNDO of offered pages (and what a reclaim, an offer, a VirtualProtect answer after), of views of a file and of the paging file; DiscardVirtualMemory and OfferVirtualMemory of views; which reads and writes end the reset state after a reset and after a discard; every bit of the protection; the order of the checks; addresses below 64 KiB and at the end of the address space"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/reset2384-windows.txt
---

# reset2384: `reset2384.c`

What `reset2340.c` (notes in `reset2340.md`) left open. Built as
`reset2384.yml` says; x64 and x86, the first round without an argument and
round b (`reset2384.exe b`), Windows Server 2025 and 2022, on the throwaway
branch `ci-2384` (deleted). It prints codes, offsets and what the pages
hold; no addresses.

## Runs

- 52466812813 (2026-12-29): the first round.
- 52467402298 (2026-12-29): both rounds, the first as before. Kept: the
  x64 build on Server 2025. Server 2022 answered the same; x86 too but for
  the HIGH lines (487 there, 87 on x64).

## What they showed

- Offered pages count as reset: MEM_RESET_UNDO of them succeeds, once,
  with or without a MEM_RESET before it. They stay PAGE_NOACCESS and
  committed; another offer is 87; a reclaim is then ERROR_BUSY (170) for a
  range with one such page in it, yet makes the whole range read-write,
  offered no longer, with its contents. An undo that fails does the same
  to the offered pages in its range. A MEM_RESET after the undo makes the
  reclaim 0 again; a MEM_RESET alone changes nothing.
- VirtualProtect to PAGE_READWRITE takes offered pages back: a reclaim is
  87 after it, an undo succeeds (if none did before).
- DiscardVirtualMemory of offered pages is 87.
- Views of the paging file: a writable and a copy-on-write one are reset
  and undone, one mapped read-only is 87 (also when made copy-on-write
  since; a writable one made read-only or no access is taken). Views of a
  file of any kind: 1224. The arguments (87) and the range (487) are
  checked before.
- DiscardVirtualMemory of a writable view of a file answers 1224 and
  zeroes the pages all the same: the other views and the file, read with
  ReadFile or after a flush, are zeros. OfferVirtualMemory answers 1224
  and does nothing.
- What ends the state after a reset: a write, of the byte that was there
  too, by the program or by the kernel for it (ReadFile). Not a read, not a
  protection change (PAGE_NOACCESS and back).
- After a discard: a read or a write by either; not a protection change, a
  commit of the committed pages, or a reset. A decommit ends it, an offer
  and reclaim too. Pages of a view of the paging file: only a write (a read
  through either view leaves them).
- Two views of one section: a write through the other view does not end
  the state (the undo succeeds, over what the other view wrote); an undo
  through the other view is 170 and ends it.
- The protection: exactly one of the eight, with at most one of
  PAGE_GUARD, PAGE_NOCACHE and PAGE_WRITECOMBINE (none with
  PAGE_NOACCESS), and 0x40000000 with an executable one only; else 87. Any
  of the bits 0x800 to 0x40000 is 50, whatever else is set.
- The order: the allocation type (87), the protection (50 or 87), the size
  0 (87), NULL (487), below 64 KiB (87), past the end of the address space
  (87 on x64, 487 on x86), no whole page and the range (487), the kind of
  memory (87 or 1224).

Not measured: a discard or an offer of a copy-on-write view all of whose
pages were written; protections of a view of the paging file other than
those above.

What OTW does with it is in `crates/otw-win32-core/src/win32/reset.rs`
and `discard.rs`; the module comments say where it differs.
