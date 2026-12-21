---
program: share1127.c
issues: [1127]
prints: "share modes, byte-range locks and the file's index through the other names of one file (#1127): a hard link and a path through a symbolic link to the file's folder, while a holder has the file open by its own path"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/share1127-windows.txt
---

# share1127: `share1127.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `share1127.c` (`cl /nologo /W3 share1127.c`, x64; a workflow of its own on branch `ci-1127`) | A holder opens `C:\Share1127Dir\target.data` with one access and share mode (read sharing nothing; read and write sharing read; read sharing read and write; read sharing everything; attributes only). Then through the same path, a hard link, a path through a symbolic link to the folder, the hard link through that folder and another file: CreateFile to read, to write, for attributes only and for DELETE access; MoveFile and DeleteFile of a second hard link made for the try, and of the name the holder opened. Then an exclusive lock taken through the file's path and tried through each name, and GetFileInformationByHandle of each name against the file's own (volume, index, links). | `crates/otw-win32-core/src/win32/testdata/share1127-windows.txt` |

## Runs

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 50802597851 | 2026-12-21 | Server 2025 (the program has no manifest, so it prints 6.2.9200) | `ci-1127` (deleted) |

(Run 50802399267, the same day, was the first round, without the DELETE
access column and the holder's own name; its answers are all in the second.)

## What it showed

- Reading and writing are shared, or not, by the file: a hard link and a
  path through a symbolic link to the folder meet the holder's share mode
  exactly as the holder's own path does (ERROR_SHARING_VIOLATION 32).
- Deleting is a matter of the name. While the holder has the file open
  without FILE_SHARE_DELETE (even sharing nothing), a hard link of the
  file is opened for DELETE access, moved and deleted; the name the holder
  opened is not (32), and neither is that name reached through the
  symbolic link to its folder.
- A byte-range lock taken through the file's path is met through the hard
  link and through the symbolic link (ERROR_LOCK_VIOLATION 33, LockFile
  and ReadFile).
- GetFileInformationByHandle gives the same volume serial number and file
  index through every name and for a second handle; another file has
  another index. nNumberOfLinks is 2 with the hard link, 1 once it is
  deleted, 1 for a file with none.

## Replayed by

`crates/otw-win32-core/src/win32/locks.rs`:
`share_modes_are_the_files_and_deleting_is_the_names_as_on_windows`,
`a_lock_meets_a_hard_link_and_a_symlinked_folder_as_on_windows`,
`a_files_index_and_links_are_the_same_by_every_name_as_on_windows`.
