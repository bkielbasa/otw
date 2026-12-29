---
program: watch2571.c
issues: [2571]
prints: "Memory whose writes are watched (MEM_WRITE_WATCH), beyond kern2260's section watch: which pages GetWriteWatch reports after MEM_RESET, a discard, an offer, a decommit, a commit, a first read, writes that fault, VirtualLock, a failed compare exchange, ReadFile (across pages, short, at the end), ReadProcessMemory, VirtualQuery, with its own array in the watched memory; which of two wrong arguments is reported; ranges over two reservations or past the address space; the kinds VirtualAlloc takes inside a reservation; 8 GiB of it"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/watch2571-windows.txt
---

# watch2571: `watch2571.c`

Built `cl /nologo /W3 /MT watch2571.c`, x64 and x86, by the workflow
`watch2571.yml` on the throwaway branch `ci-2571` (deleted), Windows Server
2025 and Server 2022 in a matrix. The last error is set to 48879 (0xBEEF)
before each call; `NAME: V error E count N pages ...` numbers the pages
from the start of the allocation.

## Runs

- 52416710401 (2026-12-29): all of it. The kept file has a selection of its
  lines and of section `watch` of `kern2260.c`'s run 52394652215 (the lines
  that begin `watch `).

The two versions and widths agree but for one line: a write that takes a
guard page's exception leaves the page written on Server 2025 and not on
Server 2022.

## What it showed

- A page counts as written when it is first touched after a commit, read or
  written (VirtualLock too): it is made then. After that, when written.
- What gives a page's contents up (MEM_RESET, DiscardVirtualMemory,
  OfferVirtualMemory, a decommit) takes the mark with it. `kern2260.c` saw
  a mark outlive a decommit: there the page's protection had been changed
  after it was written, which keeps the mark until a reset.
- A write that faults on a read-only page does not count; a compare exchange
  that fails does.
- The system writes to every page of a buffer it is handed to see that it
  can: all of ReadFile's buffer counts, also when the file ends before it,
  and so does GetWriteWatch's own array, which is reported if it is in the
  range asked about.
- GetWriteWatch looks at the flags, the count (NULL is ERROR_NOACCESS, 0
  ERROR_INVALID_PARAMETER), the three pointers (ERROR_NOACCESS), the range
  (ERROR_INVALID_PARAMETER), in that order. A range has to lie in one
  watched reservation; one page more, or the reservation beside it, watched
  too, is wrong.
- MEM_COMMIT with MEM_WRITE_WATCH inside a reservation, watched or not, is
  ERROR_INVALID_PARAMETER, in a 32-bit process too (where it makes a new
  reservation at no address).
