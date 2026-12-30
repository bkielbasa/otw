---
program: scard2954.c
issues: [2954, 2651]
prints: "what WinSCard's functions answer on a computer with no smart card reader: SCardEstablishContext, SCardIsValidContext, SCardReleaseContext, SCardListReadersA, SCardConnectA, SCardStatusA, SCardBeginTransaction, SCardTransmit, SCardEndTransaction, SCardReconnect and SCardDisconnect with the contexts and cards 0 and 0x1234, the three SCARD_IO_REQUEST exports, and the Smart Card service's state before and after"
kept_as:
  - crates/otw-win32-crypto/src/win32/nt6/testdata/scard2954-windows.txt
---

# scard2954: `scard2954.c`

Built with `cl /nologo /W3 /MT scard2954.c winscard.lib advapi32.lib` and
run by `scard2954.yml` on branch `ci-2954`, `windows-2025` and
`windows-2022`, x64 and x86, three times each: the Smart Card service
(`SCardSvr`) as the runner has it, after `Stop-Service`, after
`Start-Service`.

Each line is `NAME(ARGS) = CODE outs`; a context or card written back is
printed as `zero`, `nonzero` or `untouched`, never its value.

Run 52650584457 (2026-12-30). All twelve outputs are the same but for
the pointer size line (x86) and the service's state (4, running, after
`Start-Service`; 1, stopped, otherwise; start type 3, by hand). The
runners have no reader. What it showed:

- SCardEstablishContext gives 0x8010001D (no service) and writes the
  context 0, whether the service runs or not; 0x80100011 for a scope
  that is none, 0x80100004 with no place for the context (the scope is
  looked at first).
- SCardIsValidContext and SCardReleaseContext give 6 (invalid handle) for
  0 and for 0x1234.
- SCardListReadersA with the context 0 succeeds with a length of 1 and
  leaves a buffer it was given as it was; with SCARD_AUTOALLOCATE it
  writes a pointer. 0x80100004 with no place for the length. With the
  context 0x1234: 6, nothing written.
- SCardConnectA gives 6, writes the card 0 and leaves the protocol.
- SCardStatusA, SCardBeginTransaction, SCardTransmit,
  SCardEndTransaction, SCardReconnect and SCardDisconnect give 6 for the
  cards 0 and 0x1234 and write nothing.
- `g_rgSCardT0Pci`, `g_rgSCardT1Pci` and `g_rgSCardRawPci` hold the
  protocols 1, 2 and 0x10000, each with the length 8.

Kept: the Server 2025 x64 output of the first of the three runs, whole,
under two lines of attribution
(`crates/otw-win32-crypto/src/win32/nt6/testdata/scard2954-windows.txt`).
`nt6::scard`'s tests (`scard_tests.rs`) make each of its 32 calls again
as a 32- and a 64-bit program and compare the lines.
