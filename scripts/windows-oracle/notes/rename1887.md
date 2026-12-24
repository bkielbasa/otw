---
program: rename1887.c rename1887.yml
issues: [1887]
prints: "SetFileInformationByHandle(FileRenameInfo / FileRenameInfoEx) of an open file as Qt's QSaveFile commits: with and without ReplaceIfExists, onto a free, taken, read-only name, a directory, a file open elsewhere with and without FILE_SHARE_DELETE; each Ex flag; the buffer's and FileNameLength's sizes; relative, \\\\?\\, \\??\\ and / names, a root directory handle; no DELETE, a second handle; after the rename; MoveFileExW of the file held open; on NTFS and FAT32"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/rename1887-windows.txt
  - crates/otw-win32-core/src/win32/testdata/rename1887-fat-windows.txt
---

# rename1887: `rename1887.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `rename1887.c` (`cl /nologo /W3 /MT rename1887.c`, x64 and x86; workflow `rename1887.yml` on branch `ci-1887`, Server 2025 and Server 2022 in a matrix; once in a folder under `%TEMP%` on NTFS, once with `R:\rename1887` on a 64 MB FAT32 virtual disk made with diskpart) | One line per case: the call's result (`ok` or `err N`) and what is at the moved name and the new name (`S` the moved file's byte, `T` the old one's, `dir`, `-`, or `?N` when it cannot be opened to read); after the handle's close the same again. Lines in parentheses print a character read in an order the compiler picks: only their `ok` means anything. | `crates/otw-win32-core/src/win32/testdata/rename1887-windows.txt` (Server 2025, x64, NTFS) and `rename1887-fat-windows.txt` (the same on FAT32): the four NTFS runs printed the same but the `ptr=` line, the four FAT runs too; replayed by `ntfile::rename::tests` |

## Runs

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 51546240385 | 2026-12-24 | Server 2025 and 2022, x64 and x86, NTFS and FAT32; kept | `ci-1887` (deleted) |

What it showed:

- FILE_RENAME_INFO is 24 bytes in a 64-bit process (FileName at 20), 16
  in a 32-bit one (FileName at 12). A size below the whole struct is
  ERROR_BAD_LENGTH (24); FileNameLength is not looked at: the name is
  read to its NUL (0, odd, past the buffer, a buffer short of the name
  all rename).
- ReplaceIfExists is a BOOLEAN: 2 replaces, a first DWORD of 0x100 does
  not. A taken name without it: ERROR_ALREADY_EXISTS (183). With it, a
  read-only file or a directory there is ERROR_ACCESS_DENIED (5) on NTFS,
  183 on FAT; a file there open by any handle (sharing everything or not)
  is 5.
- The name is a Win32 path: `\\?\`, `\??\`, `/` all work; a relative
  name is relative to the current folder (not the file's folder), a
  missing folder ERROR_PATH_NOT_FOUND (3). Any RootDirectory is
  ERROR_INVALID_PARAMETER (87), on FAT ERROR_INVALID_NAME (123).
- The renaming handle needs DELETE (else 5); its own lack of sharing does
  not matter (Qt opens with none). MoveFileExW of the same file while the
  handle is open is ERROR_SHARING_VIOLATION (32). Another handle on the
  moved file sharing everything reads on.
- FileRenameInfoEx (22): flags 1 (REPLACE_IF_EXISTS), 2 (POSIX_SEMANTICS),
  0x40 (IGNORE_READONLY_ATTRIBUTE: a read-only file there replaced), and
  4, 8, 0x10, 0x20, 0x80, 0x100 are taken; 0x200 and above
  ERROR_NOT_SUPPORTED (50). POSIX semantics replace a file open by handles
  that share delete (they read the old one on), else 32. On FAT the class
  is ERROR_INVALID_PARAMETER whatever the flags.
- After the rename the handle names the new path (GetFinalPathNameByHandle),
  writes on, renames again and deletes it by FileDispositionInfo.
