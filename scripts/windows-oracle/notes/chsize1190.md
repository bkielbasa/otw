---
program: chsize1190.c
issues: [1190]
prints: "the C runtime's _chsize and _chsize_s: growing with zeros, cutting off, the position after, read-only, write-only, text-mode and appending descriptors, bad descriptors and sizes (#1190)"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/chsize1190-windows.txt
---

# chsize1190: `chsize1190.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `chsize1190.c` (`cl /nologo /W3 chsize1190.c`, x64; a workflow of its own on branch `ci-1190`, Server 2025 and Server 2022 in a matrix) | `_chsize` and then `_chsize_s` on `C:\Chsize1190.data`: growing (10 to 100, 3 to 20, 20 to 70000 bytes), the same size, cutting off (with the position inside and past the new end), to 0, sizes -1 and -100; a read-only, a write-only, a text-mode and an appending descriptor; a read-write descriptor of a file made read-only after it was opened; a closed descriptor, -1 and 5000. Each line: the return value, errno, `_doserrno`, the file's size and the descriptor's position after, and whether the grown bytes are all zero. | `crates/otw-win32-core/src/win32/testdata/chsize1190-windows.txt` (Server 2025), replayed by `ucrt::stream_tests::chsize_grows_with_zeros_cuts_and_keeps_the_position_as_on_windows` |

What it showed:

- Both set the size: a grown file's new bytes are zeros (in text mode too), a cut one keeps its first bytes. `_chsize` gives 0 or -1, `_chsize_s` 0 or the errno.
- The descriptor's position stays where it was, also past the new end (50 in a 3-byte file) and on an appending descriptor.
- A negative size: EINVAL, `_doserrno` untouched. A descriptor not open (closed, -1, 5000): EBADF, `_doserrno` untouched (with an invalid-parameter handler that returns).
- A read-only descriptor: EACCES with `_doserrno` ERROR_ACCESS_DENIED (5), the size kept; asked for the size it already has, it succeeds. A write-only one works; so does a read-write one whose file was made read-only after it was opened.

## Runs

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 50810957067 | 2026-12-21 | Server 2025 and Server 2022, the same output (GetVersion says 6.2.9200: no manifest) | `ci-1190` (deleted) |
