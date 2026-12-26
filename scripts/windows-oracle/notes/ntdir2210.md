---
program: ntdir2210.c
issues: [2210]
prints: "(#2210) NtQueryDirectoryObject of an object directory of the program's own holding an event, a mutant, a semaphore, a section, a timer, a symbolic link and a directory: the entries one a call and all at once, where their strings lie, the context and the returned length; an empty directory, buffers too small, other handles, contexts past the end, NtOpenDirectoryObject's handles by access"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/ntdir2210-windows.txt
  - crates/otw-win32-core/src/win32/testdata/ntdir2210-x86-windows.txt
---

# ntdir2210: `ntdir2210.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `ntdir2210.c` (MSVC `/MT`, x64 and x86; workflow `ntdir2210.yml`) | What an object directory lists; the MSYS2 runtime finds its processes so (`ps`, a terminal's Ctrl+C). | `crates/otw-win32-core/src/win32/testdata/ntdir2210-windows.txt` (Server 2025 x64), `ntdir2210-x86-windows.txt` (x86) |

## Runs

- Run 51842381846 (2026-12-25, branch `ci-2210`): Windows Server 2025
  and 2022, x64 and x86. The two systems print the same; x64 and x86
  differ.

## What it showed

- An array of (name, type name) UNICODE_STRINGs, one of zeros after the
  last, then the strings, each with its NUL; the returned length is all
  of it. The context counts the entries given.
- At the end STATUS_NO_MORE_ENTRIES, the context left alone. x64 writes
  the entry of zeros and returns its size; x86 (WOW64) nothing and 0.
- Nothing fits: STATUS_BUFFER_TOO_SMALL, but x64 asked for more than one
  entry gives STATUS_MORE_ENTRIES with none.
- x86 with no returned length pointer does not move the context on.
- An event's handle STATUS_OBJECT_TYPE_MISMATCH, no handle
  STATUS_INVALID_HANDLE, a handle without DIRECTORY_QUERY
  STATUS_ACCESS_DENIED.
- The entries' order is the kernel's hash's: the program sorts them.
