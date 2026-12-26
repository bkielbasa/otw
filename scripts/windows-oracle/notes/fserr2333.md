---
program: fserr2333.c
issues: [2333]
prints: "(#2333) The error of a file call given the wrong kind of thing: RemoveDirectory of a folder that is not empty, a file, a read-only, open or current folder; DeleteFile of a folder; MoveFile and MoveFileEx onto folders and files; CreateDirectory, CreateFile and CopyFile over the other kind; FileDispositionInfo and FileRenameInfo by handle; NtOpenFile, NtCreateFile, NtDeleteFile and NtSetInformationFile for the same"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/fserr2333-windows.txt
---

# fserr2333: `fserr2333.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `fserr2333.c` (MSVC `/MT`, x64 and x86; workflow `fserr2333.yml`) | One line a step, "OP ARGS = RESULT", each on a tree made anew in `C:\Fs2333` (a file, a read-only file, an empty folder, folders holding a file and a folder, read-only folders). | `crates/otw-win32-core/src/win32/testdata/fserr2333-windows.txt` (Server 2025; x64 and x86 the same), replayed line by line by `kernel32::errors_tests` in a 32-bit and a 64-bit process |

## Runs

- Run 51914897042 (2026-12-26, branch `ci-2332`, deleted): Windows
  Server 2025 and 2022, x64 and x86. x64 and x86 print the same. Server
  2022 differs from 2025 in five lines, all about a file's name with a
  trailing backslash or a folder moved into itself (2025 is kept):

  | Step | Server 2025 | Server 2022 |
  | --- | --- | --- |
  | `del file.txt\` | 267 | 123 |
  | `open file.txt\ 80000000 3 0` | 267 | 123 |
  | `attr file.txt\` | 267 | 123 |
  | `ntopen file.txt\ 100080 20` | 0xc0000103 | 0xc0000033 |
  | `move full full\below` | 87 | 32 |

## What it showed

- RemoveDirectory: a folder holding anything is ERROR_DIR_NOT_EMPTY
  (145), a file ERROR_DIRECTORY (267), a read-only folder
  ERROR_ACCESS_DENIED (5) whatever it holds, the current folder and a
  drive's root ERROR_SHARING_VIOLATION (32); a folder another handle has
  open goes, whatever that handle shares. Not empty comes before open,
  and after current and read-only.
- DeleteFile: a folder (and a drive's root) is ERROR_ACCESS_DENIED, a
  read-only file too; a name below a file ERROR_PATH_NOT_FOUND (3).
- MoveFile onto a name that is taken is ERROR_ALREADY_EXISTS (183) for
  files and folders alike; with MOVEFILE_REPLACE_EXISTING a folder
  replaces a file, and anything onto a folder or a read-only file is
  ERROR_ACCESS_DENIED. A name below a file as the target is
  ERROR_ACCESS_DENIED, below a missing folder ERROR_PATH_NOT_FOUND. A
  read-only folder moves; the current folder is 32.
- CreateDirectory over a file or a folder is 183, below a file 3; a
  folder is made in a read-only folder.
- CreateFile of a folder without FILE_FLAG_BACKUP_SEMANTICS is 5 for
  every access and disposition; with it CREATE_ALWAYS is
  ERROR_FILE_EXISTS (80). DELETE with FILE_FLAG_DELETE_ON_CLOSE opens a
  folder that is not empty, and is 5 for a read-only one.
- CopyFile from or onto a folder is 5; onto a read-only file 5, or 80
  when it must not be there; onto itself 32.
- FileDispositionInfo: a folder that is not empty 145, read-only 5.
  FileRenameInfo as MoveFileEx.
- The NT statuses: STATUS_FILE_IS_A_DIRECTORY (FILE_NON_DIRECTORY_FILE
  on a folder, also FILE_CREATE with it over a folder),
  STATUS_NOT_A_DIRECTORY (FILE_DIRECTORY_FILE on a file),
  STATUS_OBJECT_NAME_COLLISION (FILE_CREATE over the same kind or a file
  as a folder), STATUS_OBJECT_PATH_NOT_FOUND below a file or a missing
  folder, STATUS_CANNOT_DELETE (FILE_DELETE_ON_CLOSE, NtDeleteFile and
  FileDispositionInformation on anything read-only),
  STATUS_DIRECTORY_NOT_EMPTY (FileDispositionInformation). NtDeleteFile
  of a folder that is not empty is STATUS_SUCCESS and the folder stays.
  The current folder does not open for DELETE:
  STATUS_SHARING_VIOLATION.
