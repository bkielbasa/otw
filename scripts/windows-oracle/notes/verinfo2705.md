---
program: verinfo2705.c
issues: [2705]
prints: "(#2705) which bytes of the caller's structure RtlGetVersion, GetVersionExW and GetVersionExA write, for each size the structure can say it has"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/verinfo2705-windows.txt
---

# verinfo2705: `verinfo2705.c`

`cl /nologo /W3 /MT verinfo2705.c`, x86 and x64, Server 2025 and 2022, run by
`ea2694.yml` (branch `ci-2694`, deleted).

## Runs

- 52469805673 (2026-12-29). The four outputs are alike but for one status:
  RtlGetVersion's for a size of 300, which is 0x8000001a in the x64 program
  and 0xc0000003 in the x86 one. It is not replayed.

## What Windows does

- RtlGetVersion does not look at the size before the string: with any size,
  0 too, it writes the four numbers and the two bytes of the string's end,
  bytes 4 to 22, and succeeds. The other 254 bytes of the string stay as
  they were. With a size of 284 it writes 276 to 283 as well, all but the
  reserved byte.
- GetVersionEx writes the same way (one byte of end in the A form), the
  reserved byte too, but takes only the two sizes of its form (276 and 284,
  148 and 156): any other fails with error 122 and writes nothing, but for
  300, which GetVersionExW fills in and fails without an error. OTW takes
  every size.

Avalonia declares its structure with a string of 128 one-byte characters, so
it hands RtlGetVersion 148 bytes of its stack. Clearing the whole string
overwrote what was above them, and .NET told it as a
NullReferenceException in the call.
