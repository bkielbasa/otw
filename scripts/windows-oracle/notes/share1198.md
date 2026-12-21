---
program: share1198.c
issues: [1198]
prints: "Share modes of a file handle a child process holds once its parent closed its own: inherited (with and without a handle list, bInheritHandles FALSE), passed as its standard error (inheritable or not), duplicated into it; and after the child closes it or ends (#1198)"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/share1198-windows.txt
---

# share1198: `share1198.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `share1198.c` (`cl /nologo /W3 share1198.c`, x64; a workflow of its own on branch `ci-1198`, Server 2025 and Server 2022 in a matrix) | The parent opens `C:\Share1198Dir\target.data` (read and write sharing nothing, or read sharing read and write), starts itself as a child (`share1198 child`, talking through pipes) and closes its handle. After each step it tries an open for reading sharing everything, one sharing read and write, one for attributes only sharing nothing, MoveFile (and back) and DeleteFile (`ok` or `err N`). Cases: an inherited handle (closed by the child, or the child ends); an inheritable handle with bInheritHandles FALSE; a PROC_THREAD_ATTRIBUTE_HANDLE_LIST naming only another file; the file as the child's standard error, inheritable or not; a handle DuplicateHandle put in the child. The child answers GetFileSizeEx and CloseHandle of the handle. | `crates/otw-win32-core/src/win32/testdata/share1198-windows.txt` (Server 2025; the GetVersionEx line says 6.2.9200, the program has no manifest), replayed by the `locks::tests` that start with `an_inherited_handle_keeps_its_share_mode`, `only_the_listed_handles`, `a_standard_handle_keeps_its_share_mode` and `a_handle_duplicated_into_the_child` |

What it showed:

- A handle the child inherited is the same open file with the same share mode: after the parent closes its own, opens that conflict with it fail with ERROR_SHARING_VIOLATION (32), and so do MoveFile and DeleteFile without FILE_SHARE_DELETE, until the child closes it or ends. An open for attributes only always succeeds.
- With bInheritHandles FALSE, or a handle list that does not name it, the child holds nothing: the parent's close frees the file. The child's GetFileSizeEx of the value fails with ERROR_INVALID_HANDLE (6).
- An inheritable handle passed as the standard error is the inherited handle itself (closing it in the child frees the file). A handle that is not inheritable, passed so, is no handle in the child (6), and holds nothing once the parent closed its own.
- A handle DuplicateHandle put in the child holds the file as an inherited one does.

## Runs

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 50818983678 | 2026-12-21 | Server 2025 and Server 2022, the same output | `ci-1198` (deleted) |
| 50818780100 | 2026-12-21 | Server 2025 and Server 2022; the probe asked "close" before "size" (arguments evaluated right to left), not kept | `ci-1198` (deleted) |
