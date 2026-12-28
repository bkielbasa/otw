---
program: ntdll2255.c
issues: [2255]
prints: "What NTDLL's UTF-8, OEM and size conversions, string comparisons and hashes, short names, IDN and normalization, ACLs, security descriptors, service SIDs, privileges and token calls, Rtl registry helpers and value, flush and rename calls, seconds since 1970 and 1980, CRC-32C and CRC-64, bit maps, LZNT1 compression, loader, resource and atom queries, file locks, timers, completion ports, virtual memory locks, jobs, thread creation, encoded pointers, image headers and environment strings answer"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/ntdll2255-windows.txt
---

# ntdll2255: `ntdll2255.c`

`cl /nologo /W3 /MT ntdll2255.c` for x86 and for x64, workflow
`ntdll2255.yml`, Server 2025 and Server 2022 in a matrix, from the
throwaway branch `ci-2255` (deleted). `ntdll2255 SECTION` prints one
section (str, sec, key, num, obj), each run as a process of its own.

## Runs

- 52363843290 (2026-12-28): did not link (user32.lib was missing).
- 52364384675 (2026-12-28): whole but for the end of `num` on Server 2025,
  where RtlCompressBuffer with format 7 ends the program with an access
  violation; Server 2022 answers STATUS_UNSUPPORTED_COMPRESSION and goes
  on, so the RtlDecompressBuffer lines kept from there on are its.

## Differences

- RtlOemToUnicodeN and RtlOemStringToUnicodeString read the OEM code page
  (437) on Server 2025 and the ANSI one (1252) on Server 2022.
- RtlUnicodeToOemN, RtlUnicodeStringToOemString and its counted form write
  the ANSI code page on both, the upper-casing ones the OEM code page.
  Both runners have the code pages 1252 and 437; no other pair was tried.
- x86 and x64: pointer sizes, the work space of the Xpress formats, and
  bytes past a REG_MULTI_SZ's end.

## Not to be used

The `RtlEqualString` and `RtlPrefixString` lines: their arguments were set
up in the same printf, which evaluated them from the last to the first.
