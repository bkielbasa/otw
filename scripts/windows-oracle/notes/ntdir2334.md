---
program: ntdir2334.c
issues: [2334]
prints: "(#2334) Object directories and symbolic link objects by their handles: NtCreateDirectoryObject of a name that is there, with OBJ_OPENIF, below a missing one, with no name and with a relative name; NtOpenDirectoryObject with each access, by path and by root, in another case, of names that are missing, of other objects and of the system's directories; whether an empty directory is listed in its parent; how long a link and a directory are there (a second handle, a duplicate, an object inside, OBJ_PERMANENT), and a child process's link while it runs and after it ended"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/ntdir2334-windows.txt
---

# ntdir2334: `ntdir2334.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `ntdir2334.c` (MSVC `/MT`, x64 and x86; workflow `ntdir2334.yml`) | `LABEL 0xSTATUS`, `LABEL status=0x… granted=0x…` for an open, `LABEL list status=0x…: name:Type …` for a listing. | `crates/otw-win32-core/src/win32/testdata/ntdir2334-windows.txt`, replayed by `ntnames::tests` in a 32-bit and a 64-bit process |

## Runs

- Run 51914897093 (2026-12-26, branch `ci-2332`, deleted): Windows
  Server 2025 and 2022, x64 and x86, the same lines (the session's
  number written as `N`).

## What it showed

- NtCreateDirectoryObject of a name that is there:
  STATUS_OBJECT_NAME_COLLISION, with OBJ_OPENIF
  STATUS_OBJECT_NAME_EXISTS; below a missing directory
  STATUS_OBJECT_PATH_NOT_FOUND; no name: made; a relative name and no
  root STATUS_OBJECT_PATH_SYNTAX_BAD.
- NtOpenDirectoryObject's access: the rights are 0xF000F. GENERIC_READ
  and GENERIC_EXECUTE give 0x20003, GENERIC_WRITE 0x2000C, GENERIC_ALL
  and MAXIMUM_ALLOWED 0xF000F (`\BaseNamedObjects`, MAXIMUM_ALLOWED:
  0x6000F). Asked for nothing, SYNCHRONIZE or 0x10:
  STATUS_ACCESS_DENIED.
- Its names: compared without case with and without
  OBJ_CASE_INSENSITIVE; by a root and a relative name; a root and a name
  from the root STATUS_OBJECT_PATH_SYNTAX_BAD; a root and no name
  STATUS_OBJECT_NAME_INVALID; a root and an empty name opens the root;
  a trailing backslash STATUS_OBJECT_NAME_INVALID; missing
  STATUS_OBJECT_NAME_NOT_FOUND; below a missing name
  STATUS_OBJECT_PATH_NOT_FOUND; an event, a name below one and an event
  as the root STATUS_OBJECT_TYPE_MISMATCH; a root that is no handle
  STATUS_INVALID_HANDLE; no name, an empty or a relative one and no root
  STATUS_OBJECT_PATH_SYNTAX_BAD; no attributes STATUS_INVALID_PARAMETER.
- The system's: `\`, `\BaseNamedObjects`, `\BaseNamedObjects\Restricted`,
  `\Sessions`, `\Sessions\N`, `\Sessions\N\BaseNamedObjects`,
  `\Sessions\BNOLINKS`, `\Device`, `\??`, `\GLOBAL??`, `\DosDevices`,
  `\KnownDlls`, `\Windows`, `\RPC Control`, `\ObjectTypes` and `\Driver`
  open; `\Device\Null`, `\Device\NamedPipe`, `\??\C:` and `\SystemRoot`
  are STATUS_OBJECT_TYPE_MISMATCH; `\Device\None` and `\None`
  STATUS_OBJECT_NAME_NOT_FOUND.
- An empty directory is listed in its parent.
- A link: made twice STATUS_OBJECT_NAME_COLLISION, with OBJ_OPENIF
  STATUS_SUCCESS; there while a handle is open (a second one, a
  duplicate), gone and not listed after the last; OBJ_PERMANENT
  STATUS_PRIVILEGE_NOT_HELD; one with no name is made.
- A directory goes with its last handle too, also with an object in it:
  the object is then not found by its path
  (STATUS_OBJECT_PATH_NOT_FOUND), and a directory made anew by the name
  is empty.
- A named object is gone when its handle closed.
- A child process's link is there while it runs, stays while another
  process holds a handle to it after the child ended, and is gone after.
