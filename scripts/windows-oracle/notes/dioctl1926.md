---
program: dioctl1926.c
issues: [1926]
prints: "DeviceIoControl(FSCTL_GET_REPARSE_POINT) of a file and a folder that are no reparse points, opened with no access and FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, with a 16 KiB, a 4-byte and no out buffer, and an unknown control code: the result, the last error and *lpBytesReturned"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/dioctl1926-windows.txt
---

# dioctl1926: `dioctl1926.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `dioctl1926.c` (`cl /nologo /W3 dioctl1926.c`, x64 and x86; a trimmed workflow, `dioctl1926.yml`, on branch `ci-1926`, `windows-2025`) | One line per call: what was asked (`file`, `folder`, `file-unknown`), the code, the out buffer's size, the result, the last error and `got` (*lpBytesReturned, 0xCDCDCDCD before) | `crates/otw-win32-core/src/win32/testdata/dioctl1926-windows.txt` (x64's; x86 printed the same), replayed by `win32/device_io_tests.rs` |

Run 51616182374 (2026-12-24, Windows Server 2025). Why: Git for Windows'
`git init` in OTW stopped on "BUG: compat/mingw.c:158: err_win_to_posix()
called without an error!": its readlink opens `.git\config` this way and
asks FSCTL_GET_REPARSE_POINT, and OTW's DeviceIoControl failed without a
last error. What it showed, x64 and x86 alike:

- FSCTL_GET_REPARSE_POINT of a file or a folder that is no reparse
  point: FALSE, ERROR_NOT_A_REPARSE_POINT (4390), with a 16 KiB or a
  4-byte buffer; with no out buffer, ERROR_INVALID_USER_BUFFER (1784).
- An unknown control code (0x00090FFC) on the file: FALSE,
  ERROR_INVALID_FUNCTION (1).
- *lpBytesReturned is never written on these failures.
