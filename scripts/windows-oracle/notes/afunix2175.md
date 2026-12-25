---
program: afunix2175.c
issues: [2175]
prints: "AF_UNIX stream sockets: the catalogue entry, the socket types made or refused, options, bind (lengths, names, the socket file's attributes and reparse tag, DeleteFile), listen, connect to every kind of path, accept, getsockname and getpeername, send and recv, shutdown, closesocket, select, WSAPoll and WSAEventSelect readiness, overlapped WSARecv with an event and a port, AcceptEx, ReadFile and WriteFile, SIO_AF_UNIX_GETPEERPID, two processes; round st2175: a stream's sends, receives and ends case by case"
kept_as:
  - crates/otw-win32-net/src/win32/winsock/testdata/afunix2175-windows.txt
  - crates/otw-win32-net/src/win32/winsock/testdata/afunix2175-st-windows.txt
---

# afunix2175: `afunix2175.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `afunix2175.c` (`cl /nologo /W3 afunix2175.c ws2_32.lib`, x86 and x64; workflow `afunix2175.yml`, branch `ci-2175`, `windows-2025` and `windows-2022`), run in a fresh folder of its own | `LABEL ret=R err=E ...`, addresses as `len=N fam=F path="..."` (the folder as `<T>`) | `crates/otw-win32-net/src/win32/winsock/testdata/afunix2175-windows.txt` (round 1), `afunix2175-st-windows.txt` (`afunix2175.exe st2175`), replayed by `winsock/unix_tests.rs` |

Run 51806004791 (round 1) and run 51806308220 (round 1 again and round 2,
2026-12-25), Windows Server 2025 and 2022, x86 and x64: all four printed
the same, byte for byte. What they showed is in the doc comments of
`winsock/unix.rs` and `winsock/unix/conn.rs`, `unix/notify.rs`; in short:

- The catalogue has one AF_UNIX entry (after TCP's): SOCK_STREAM,
  protocol 0, SOCKADDRs of 2 to 110 bytes, flags 0x20026, provider flags
  PFL_MATCHES_PROTOCOL_ZERO, GUID {A00943D9-9C2E-4633-9B59-0057A3160994},
  "AF_UNIX". Its catalogue entry id was not printed (OTW's is its own).
- `socket(AF_UNIX, SOCK_STREAM or 0, 0)`; a protocol other than 0 is
  WSAEPROTONOSUPPORT, SOCK_DGRAM and SOCK_RAW WSAEAFNOSUPPORT,
  SOCK_SEQPACKET WSAESOCKTNOSUPPORT. No `socketpair` export.
- The socket file: FILE_ATTRIBUTE_REPARSE_POINT | ARCHIVE (0x420), 0
  bytes, reparse tag IO_REPARSE_TAG_AF_UNIX (0x80000023, no data),
  FindFirstFile's dwReserved0 the tag; CreateFile without
  FILE_FLAG_OPEN_REPARSE_POINT fails with ERROR_CANT_ACCESS_FILE (1920).
  It stays after closesocket; DeleteFile deletes it at any time. The
  name is UTF-8.
- getsockname gives the path as bound with its NUL; a connected client
  that was not bound and an accepted socket's peer are all-zero names of
  110 bytes.
- A MSG_OOB send fails with WSAEINVAL and aborts the connection, which
  round 1's stream lines after it measured (`recv-oob`, `send-empty`,
  `send-fill`, the shutdown lines after it: an aborted connection); round
  2 measured each case on a fresh pair.
- Overlapped WSARecv pends (WSA_IO_PENDING) and completes when data
  comes, with an event and through a completion port; WSASend completes
  at once and posts a packet; the peer's close completes a pending
  receive with 0 bytes. AcceptEx works (the remote address all zeros, the
  local the listener's path); ConnectEx of an unbound socket is
  WSAEINVAL. ReadFile and WriteFile work; GetFileType is FILE_TYPE_PIPE.

Not replayed (OTW does not do them yet, follow-up issues): the socket
file's reparse point and attributes (`file-*` lines; OTW's socket file is
a plain empty file), overlapped I/O, completion ports, AcceptEx,
ConnectEx, ReadFile and WriteFile of an AF_UNIX socket. `st recv-timeout`
and `st recv-oob-nothing` (receives that end only by their timeout) are
not replayed either: a unit test does not wait for a clock.
