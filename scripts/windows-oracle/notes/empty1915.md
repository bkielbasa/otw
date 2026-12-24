---
program: empty1915.c
issues: [1915]
prints: "CreateFileW/A of an empty and a NULL name (opening, creating, backup semantics) and of \".\"; CreateFileMappingW of a folder's handle; GetFileAttributesW/A/ExW, FindFirstFileW/A/ExW, GetFullPathNameW/A, GetLongPathNameW, GetModuleHandleExW, LoadLibraryExW/LoadLibraryW, CreateDirectoryW, RemoveDirectoryW, DeleteFileW and SetCurrentDirectoryW of an empty name"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/empty1915-windows.txt
---

# empty1915: `empty1915.c`

`cl /nologo /W3 /MT empty1915.c` (x64 and x86), workflow `empty1915.yml`,
Server 2025 and Server 2022 in a matrix (run from the throwaway branch
`ci-1915`). It runs in a folder of its own under the temporary folder,
made its current one.

## Runs

- 51580423116 (2026-12-24): kept Server 2025's x64 output but `exit=`.
  x86 and Server 2022 (both builds) printed the same.

## What Windows does

- CreateFileW and CreateFileA of "" or NULL, whatever the disposition,
  access or flags: INVALID_HANDLE_VALUE, ERROR_PATH_NOT_FOUND (3). Nothing
  is opened or made.
- CreateFileW of "." (a folder) without FILE_FLAG_BACKUP_SEMANTICS:
  ERROR_ACCESS_DENIED; with it, a handle.
- CreateFileMappingW of a folder's handle, with a size or none: NULL,
  ERROR_BAD_EXE_FORMAT (193).
- GetFileAttributesW/A of "" or NULL: INVALID_FILE_ATTRIBUTES, 3;
  GetFileAttributesExW of "": FALSE, 3.
- FindFirstFileW/A/ExW of "" or NULL: INVALID_HANDLE_VALUE, 3.
- GetFullPathNameW/A of "" or NULL: 0, ERROR_INVALID_NAME (123).
  GetLongPathNameW of "": 0, 3.
- GetModuleHandleExW of "": FALSE, ERROR_MOD_NOT_FOUND (126), the module
  written NULL. LoadLibraryExW and LoadLibraryW of "": NULL,
  ERROR_INVALID_PARAMETER (87).
- CreateDirectoryW, RemoveDirectoryW, DeleteFileW of "": 3;
  SetCurrentDirectoryW of "": 123.

Replayed by `kernel32::empty_path_tests` in a 32-bit and a 64-bit process.
