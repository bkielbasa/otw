---
program: tbird1885.c
issues: [1885]
prints: "_setmaxstdio's result, errno and _getmaxstdio for limits from -1 to 100000, with and without 40 more streams open; MapGenericMask of single bits and whole masks with the files' GENERIC_MAPPING"
kept_as: []
---

# tbird1885: `tbird1885.c`

`cl /nologo /W3 /MD tbird1885.c advapi32.lib` (x64 and x86, the UCRT
DLL), workflow `tbird1885.yml`, Server 2025 and Server 2022 in a matrix
(run from the throwaway branch `ci-tbird`). Thunderbird 162 imports both
functions (#1885); OTW had neither. The answers are inline in the tests
that replay them.

## Runs

- 51564420232 (2026-12-24): all four (2025/2022, x64/x86) printed the
  same but `ptr=`.

## What Windows does

- `_getmaxstdio` starts at 512. `_setmaxstdio` takes any limit from 3 to
  8192 and gives it back; 2, 0, -1, 8193 and 100000 give -1 with errno
  EINVAL (22) and leave the limit (the invalid parameter handler was one
  that returns).
- With 40 streams open besides the standard three, 20 and 30 gave -1
  with errno left at 0; 50 was taken; with them closed, 20 again.
- MapGenericMask: each generic bit set (0x80000000, 0x40000000,
  0x20000000, 0x10000000) becomes its mapping's rights and is cleared;
  every other bit stays, MAXIMUM_ALLOWED, ACCESS_SYSTEM_SECURITY and the
  reserved 0x0C000000 and 0x00E00000 too (0xFFFFFFFF became 0x0FFFFFFF).

## Replayed by

- `crates/otw-win32-core/src/win32/ucrt/io.rs`:
  `setmaxstdio_takes_3_to_8192_as_windows_does`,
  `setmaxstdio_keeps_a_limit_above_the_streams_open`;
  `ucrt/x86.rs`: `setmaxstdio_reaches_32_bit_callers`.
- `crates/otw-win32-core/src/win32/security/api/token_tests.rs`:
  `map_generic_mask_maps_and_clears_only_the_generic_bits`;
  `win32/x86.rs`: `map_generic_mask_reaches_32_bit_callers`.
