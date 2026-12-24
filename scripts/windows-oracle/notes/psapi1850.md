---
program: psapi1850.c
issues: [1850]
prints: "PSAPI's EnumDeviceDrivers, GetDeviceDriverBaseName/FileName W and A, GetModuleInformation, EmptyWorkingSet and InitializeProcessForWsWatch, which WinSCP's JCL loads by name at start, with good and bogus handles and short buffers, and whether KERNEL32 exports their K32 names"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/psapi1850-windows.txt
---

# psapi1850: `psapi1850.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `psapi1850.c` (`cl /nologo /W3 psapi1850.c psapi.lib`, x86 and x64; a trimmed workflow on branch `ci-1850`, `windows-2025`, run as the runner's administrator) | One line per call: its return value, last error and what it wrote | `crates/otw-win32-core/src/win32/testdata/psapi1850-windows.txt` (the x86 run; x64 printed the same but the driver list's size, 8 bytes a driver), checked by `procs/tests.rs` |

Run 51517863342 (2026-12-24, Windows Server 2025 10.0.26100). What it showed:

- KERNEL32 exports each as K32...
- EnumDeviceDrivers lists 259 drivers to an administrator (ntoskrnl.exe,
  hal.dll, kd.dll first; file names `\SystemRoot\system32\...`); with a
  buffer of one slot it writes one and still answers TRUE with the whole
  size needed. GetDeviceDriverBaseNameW with room for 3 characters writes
  3, no NUL, and answers 3 without an error. Of an address that is no
  driver (NULL too): 0 and ERROR_INVALID_HANDLE. OTW loads no drivers and
  lists none.
- GetModuleInformation: TRUE with the module's base, size and an entry
  point inside it; a buffer one byte short ERROR_INSUFFICIENT_BUFFER; a
  module or process that is not there ERROR_INVALID_HANDLE. A NULL module
  answered TRUE, with a base that is not the program's (OTW gives the
  program's).
- EmptyWorkingSet and InitializeProcessForWsWatch: TRUE of the process,
  ERROR_INVALID_HANDLE of a handle that is none.
