---
program: delete1241.c
issues: [1241]
prints: "CreateFile's FILE_FLAG_DELETE_ON_CLOSE: the access and share modes it needs, other opens while the handle is open and once it closed with another still open, a duplicate, a handle a child inherited, a folder, a read-only file, FileDispositionInfo, and FileStandardInfo's DeletePending and NumberOfLinks (#1241)"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/delete1241-windows.txt
---

# delete1241: `delete1241.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `delete1241.c` (`cl /nologo /W3 delete1241.c`, x64 and x86; a workflow of its own on branch `ci-1241`, Server 2025 and Server 2022 in a matrix) | On `C:\Delete1241Dir\target.data` (64 bytes): opens with the flag and each access, share mode and disposition, FileStandardInfo while open, whether the name is there after the close (GetFileAttributesW: `there` or `gone N`); a second open after or before the flagged one, what other opens, FindFirstFile, CREATE_NEW, MoveFile and DeleteFile answer while both are open and once the flagged one closed, CREATE_ALWAYS then and after the last close; a DuplicateHandle copy closed after or before the first; a handle a child inherited (`delete1241 child` closes it, or ends); a folder (empty with and without FILE_FLAG_BACKUP_SEMANTICS, not empty); a read-only file; SetFileInformationByHandle(FileDispositionInfo) FALSE on a flagged handle and TRUE on a plain one; DeleteFile of a file open sharing delete. | `crates/otw-win32-core/src/win32/testdata/delete1241-windows.txt` (round 2; the four builds printed the same), replayed whole by `kernel32::delete_tests` in a 32-bit and a 64-bit process |

What it showed:

- The flag implies delete access: any access (0, FILE_READ_ATTRIBUTES, GENERIC_READ) and any share mode opens, and the file goes when the handle closes. Opens after it must share delete (ERROR_SHARING_VIOLATION, 32, else); an open already there that does not share delete, or that writes when the flagged open does not share writing, refuses it (32). CREATE_NEW on a file that is there: ERROR_FILE_EXISTS (80), the file stays.
- While the flagged handle is open nothing is pending: FileStandardInfo says DeletePending 0, links 1.
- When the last handle of the flagged open (it and its duplicates, inherited ones too) closes while another open of the file is left, the deletion is pending, whatever either shared: the name stays (FindFirstFile finds it), but GetFileAttributes, every open (even for attributes only), CREATE_NEW, CREATE_ALWAYS, MoveFile and DeleteFile fail with ERROR_ACCESS_DENIED (5); the other handle's FileStandardInfo says DeletePending 1, links 0. The file goes with the last handle, and the name is free again.
- A DuplicateHandle copy or a child's inherited copy is the same open: the file stays until the last of them closes (or the child ends); closing one of them leaves no deletion pending.
- DeleteFile of a file open sharing delete removes the name at once (the POSIX way): opens find nothing (2), the name can be made again, the open handles say DeletePending 1, links 0; their closes, the flagged one's too, then delete nothing (the new file stays).
- A folder: with FILE_FLAG_BACKUP_SEMANTICS it opens, files can be made in it meanwhile, and it goes at the close if empty; a folder with a file in it stays (so does the file). Without FILE_FLAG_BACKUP_SEMANTICS: 5.
- A read-only file: every open with the flag is 5 (CREATE_ALWAYS over it too); CREATE_NEW with FILE_ATTRIBUTE_READONLY and the flag is 5 and makes nothing.
- FileDispositionInfo FALSE on the flagged handle succeeds but the file still goes at the close. TRUE on a handle opened with DELETE (no flag): the deletion is pending at once (GetFileAttributes and opens 5, DeletePending 1), the file goes at the close.

## Runs

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 50853139084 | 2026-12-21 | Server 2025 and Server 2022, x64 and x86, the same output | `ci-1241` (deleted) |
| 50851834039 | 2026-12-21 | Server 2025 and Server 2022, x64 and x86; its "both open" step moved and deleted the file before the flagged handle closed, which hid what the flag does when another open is left; not kept | `ci-1241` (deleted) |
