---
program: afunix2290.c
issues: [2290]
prints: "AF_UNIX stream sockets: sends after the peer closed or shut down, with and without unread bytes, by send, WSASend and WriteFile; several AcceptEx under way; getpeername of accepted sockets; CancelIo with nothing under way; TransmitFile; overlapped WSARecv with MSG_WAITALL"
kept_as:
  - crates/otw-win32-net/src/win32/winsock/testdata/afunix2290-windows.txt
---

# afunix2290: `afunix2290.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `afunix2290.c` (`cl /nologo /W3 afunix2290.c ws2_32.lib`, x86 and x64; workflow `afunix2290.yml`, branch `ci-2290`, `windows-2025` and `windows-2022`) | `half` lines: per way of sending, the first and second send as `ret/err` (WriteFile `ok/gle`), then recv, SO_ERROR and what the read before them ended with; `accepts`: each packet as `AcceptEx/ok/gle/bytes`; `peername`, `cancel` | `crates/otw-win32-net/src/win32/winsock/testdata/afunix2290-windows.txt` |

Three runs (2026-12-29), none of which finished the program:

- 52470970064: `half` lines only, up to a `read=before` by a socket
  without overlapped I/O from a peer that shut only its receiving side,
  which waited past SO_RCVTIMEO.
- 52472612304: `accepts`, `peername` (ways 0 to 2), `cancel`, two
  `transmit` lines; a synchronous TransmitFile of a file on a connected
  AF_UNIX socket then did not return.
- 52474255443: the job passed its time limit and left no artifact.

All four jobs of a run printed the same. What it showed:

- A peer's shutdown before its closesocket changes nothing about later
  sends: with nothing unread the first is taken and the next fails with
  10054 (WriteFile 64), with bytes unread the first fails. The line of
  `afunix2199.c` that looked otherwise (`sync-writefile-closed-peer`) had
  bytes unread.
- shutdown(SD_RECEIVE or SD_BOTH) with bytes unread resets the peer at
  once.
- AcceptExes under way take a connection newest first.
- CancelIo with nothing under way is TRUE and leaves the last error;
  CancelIoEx fails with 1168 (on a fresh TCP socket too).
- TransmitFile without a file on an AF_UNIX socket is TRUE (or pends and
  ends with 0 bytes) and sends nothing.

Not measured: overlapped MSG_WAITALL, TransmitFile of a file and its
TF_DISCONNECT and TF_REUSE_SOCKET, the two sides after a shutdown with
unread bytes (the probe's `shuts`), and `peername` way 3 (bytes exchanged
before SO_UPDATE_ACCEPT_CONTEXT).
