---
program: mscms2310.c
issues: [2310]
prints: "What mscms.dll answers a program that looks for its display's colour profile, on a display with none of its own: WcsGetUsePerUserProfiles, WcsGetDefaultColorProfileSize, WcsGetDefaultColorProfile, GetStandardColorSpaceProfileW/A and GetColorDirectoryW/A, for the monitor's key, a device there is not, NULL and buffers too short."
kept_as:
  - crates/otw-win32-core/src/win32/smallapi/testdata/mscms2310-windows.txt
---

# mscms2310: `mscms2310.c`

`cl /nologo /W3 /MT mscms2310.c mscms.lib user32.lib` for x64 and x86,
workflow `mscms2310.yml`, Server 2025 and Server 2022 in a matrix, from the
throwaway branch `ci-2310`. An out value starts as 0xCCCCCCCC and a buffer
as 0xCC bytes ("untouched" when it stays so); the last error starts as
0xDEAD (57005).

## Runs

- 52359765812 (2026-12-28): all four programs printed the same lines.

## What it showed

- WcsGetUsePerUserProfiles: TRUE and FALSE written for any device name of
  the classes monitor, printer and scanner, also one there is not, and the
  last error left at ERROR_FILE_NOT_FOUND. No name, no out pointer or
  another class: ERROR_INVALID_PARAMETER, nothing written.
- WcsGetDefaultColorProfileSize and WcsGetDefaultColorProfile: FALSE with
  ERROR_FILE_NOT_FOUND for a device that has no profile (either scope),
  nothing written. ERROR_INVALID_PARAMETER for no device name unless a
  working space (CPST_RGB_WORKING_SPACE, CPST_CUSTOM_WORKING_SPACE) is
  asked for, for no out pointer and for an unknown profile type.
- GetStandardColorSpaceProfile: the whole path of the sRGB profile for
  LCS_sRGB and LCS_WINDOWS_COLOR_SPACE; ERROR_FILE_NOT_FOUND for the
  others. The size is in bytes with the terminator: 138 for W, 69 for A.
  No buffer or one too short: ERROR_INSUFFICIENT_BUFFER and the size
  needed. Another machine's: ERROR_NOT_SUPPORTED.
- GetColorDirectory: the same way with its buffer; 80 and 40 bytes. The
  32-bit program is told `system32` too.
