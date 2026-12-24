---
program: ntkey1955.c
issues: [1955]
prints: "NTDLL's NtQueryValueKey and NtEnumerateValueKey for every KEY_VALUE_* class, NtQueryKey and NtEnumerateKey for the KEY_* classes, at every buffer size around the answer: status, ResultLength and the bytes written"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/ntkey1955-windows.txt
---

# ntkey1955: `ntkey1955.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `ntkey1955.c` (`cl /nologo /W3 ntkey1955.c advapi32.lib`, x86 and x64; a trimmed workflow, `ntkey1955.yml`, on branch `ci-1955`, `windows-2025` and `windows-2022`) | `qv|ev|qk|ek CLASS NAME-or-#INDEX len=L -> st=0xSTATUS res=R out=HEX`, HEX the buffer's first L+4 bytes (filled with CC first, `|` after byte L), a key's LastWriteTime as `T`; a few `qv 2 'sz' WHAT` lines for a NULL ResultLength or buffer, a bad handle and HKEY_CURRENT_USER | `crates/otw-win32-core/src/win32/testdata/ntkey1955-windows.txt` (Server 2025 x64 without its `qk 3` lines, which spell the runner's user's SID), replayed by `win32/ntkey_tests.rs` in a 64-bit and a 32-bit process |

Run 51626964178 (2026-12-24; Windows Server 2025 10.0.26100 and Server
2022, x86 and x64). The four outputs are the same but for the `ptr=`
line, the SID in KeyNameInformation (one per runner) and
KeyHandleTagsInformation (0 for a 64-bit process's handle, 0x400 for a
32-bit one's). What it showed:

- A buffer smaller than the class's fixed part: STATUS_BUFFER_TOO_SMALL,
  nothing written. At least that, less than the whole answer:
  STATUS_BUFFER_OVERFLOW and the answer's first bytes; a name (a value's,
  a key's in Basic and Node) whole characters only (half of one written
  as 0), data and KeyNameInformation's name cut at any byte. Either way,
  and on success, ResultLength is the whole answer's size.
- Fixed parts: value Basic 12, Full and FullAlign64 20, Partial 12,
  PartialAlign64 8 (no TitleIndex); key Basic 16, Node 24, Full 44, Name 4,
  Cached 40, Flags 12, Virtualization and HandleTags 4.
- KEY_VALUE_FULL_INFORMATION: the data at the next multiple of 8 after
  the name, the gap zeros; no data: DataOffset -1 and no gap.
- Keys have no class: ClassOffset -1, ClassLength 0. KeyFullInformation's
  maxima are bytes (MaxNameLen of subkey names, MaxValueNameLen,
  MaxValueDataLen); KeyCachedInformation is NameLength without the name.
- Value names match in any case and are given as made; values enumerate
  in the order they were made, subkeys in name order.
- A missing value STATUS_OBJECT_NAME_NOT_FOUND, an index past the last
  STATUS_NO_MORE_ENTRIES, a bad handle or a predefined key
  (HKEY_CURRENT_USER) STATUS_INVALID_HANDLE, a class past 4 (values),
  past 2 (enumerating values: no Align64 ones) or 3 (enumerating keys)
  STATUS_INVALID_PARAMETER; ResultLength untouched for each.
- NULL ResultLength: STATUS_ACCESS_VIOLATION (returned, no exception). A
  NULL buffer of length 0 STATUS_BUFFER_TOO_SMALL with ResultLength, of
  length 100 STATUS_ACCESS_VIOLATION with ResultLength set.
- Not settled: the Align64 classes' alignment against an unaligned
  buffer (the probe's buffer is 16-byte aligned, where they answer as
  Full and Partial without the TitleIndex), classes past 7 of NtQueryKey.
