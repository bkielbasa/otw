---
program: faccess1400.c
issues: [1400]
prints: "What access a file handle has: CreateFile's grant for a desired access, what ReadFile and WriteFile do through it, and what DuplicateHandle grants a copy asked for another mask (#1400)"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/faccess1400-windows.txt
---

# faccess1400: `faccess1400.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `faccess1400.c` (`cl /nologo /W3 /MT faccess1400.c`, x64 and x86; workflow `faccess1400.yml` on branch `ci-1400`, Server 2025 and Server 2022 in a matrix) | For a file opened with each of 19 desired accesses (with and without FILE_FLAG_OVERLAPPED): NtQueryObject's GrantedAccess, and whether ReadFile and WriteFile of a byte work. For handles opened with GENERIC_READ, GENERIC_WRITE, both, FILE_READ_DATA, GENERIC_ALL, and a read/write handle's FILE_GENERIC_READ and SYNCHRONIZE copies: a DuplicateHandle copy within the process asked for each of 22 masks, its grant (or the error) and what it reads and writes. | `crates/otw-win32-core/src/win32/testdata/faccess1400-windows.txt` (every line but the exit code; the four runs printed the same), replayed by `sync::file_access_tests` for 64-bit and 32-bit programs |

What it showed (64-bit and 32-bit alike, Server 2025 and 2022 alike):

- CreateFile grants the rights asked for, the generic ones mapped (GENERIC_READ 0x120089, GENERIC_WRITE 0x120116, GENERIC_EXECUTE 0x1200A0, GENERIC_ALL 0x1F01FF), with SYNCHRONIZE and FILE_READ_ATTRIBUTES added (0 gives 0x100080, GENERIC_WRITE 0x120196), whether FILE_FLAG_OVERLAPPED is given or not; MAXIMUM_ALLOWED gives 0x1F01FF.
- ReadFile needs FILE_READ_DATA, WriteFile FILE_WRITE_DATA or FILE_APPEND_DATA (FILE_APPEND_DATA alone writes); without, ERROR_ACCESS_DENIED.
- DuplicateHandle without DUPLICATE_SAME_ACCESS grants the mask asked for, generic rights mapped; 0 and MAXIMUM_ALLOWED give nothing (a handle that neither reads nor writes). Asking for any right the source handle has not fails with ERROR_ACCESS_DENIED, even one the file was opened with: a FILE_GENERIC_READ copy of a read/write handle cannot be copied with FILE_WRITE_DATA, a SYNCHRONIZE copy not even with FILE_READ_ATTRIBUTES. (Process, thread, section and event copies may get more than their source: `xproc1380.c`.)

## Runs

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 51118944132 | 2026-12-22 | Server 2025 and Server 2022, x64 and x86, the same output for each | `ci-1400` (deleted) |
