---
program: afunix2199.c
issues: [2199]
prints: "AF_UNIX stream sockets with overlapped I/O: the extension functions handed out, AcceptEx (pending, first data, the address blocks, room too short, cancelled, the wrong sockets, SO_UPDATE_ACCEPT_CONTEXT), ConnectEx and SO_UPDATE_CONNECT_CONTEXT, DisconnectEx, overlapped WSARecv and WSASend with a completion port, an event and a completion routine (order, zero bytes, cancelled, the peer's shutdown, close and reset, the socket's own shutdown and close, a full peer), FILE_SKIP_COMPLETION_PORT_ON_SUCCESS, sockets without overlapped I/O, ReadFile and WriteFile and the handle calls on the socket, and the poll of \\Device\\Afd"
kept_as:
  - crates/otw-win32-net/src/win32/winsock/testdata/afunix2199-windows.txt
  - crates/otw-win32-net/src/win32/winsock/testdata/afunix2199-x86-windows.txt
---

# afunix2199: `afunix2199.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `afunix2199.c` (`cl /nologo /W3 afunix2199.c ws2_32.lib ntdll.lib`, x86 and x64; workflow `afunix2199.yml`, branch `ci-2199`, `windows-2025` and `windows-2022`), run in a fresh folder of its own | `LABEL ok=.. err=..`, an OVERLAPPED as `st=<Internal> n=<InternalHigh>`, a packet as `ok= gle= got= key= ov=<A..F or none>` (asked for with 300 ms; `got` and `key` 57005 when none came), addresses as `len=N fam=F path="..."` | `crates/otw-win32-net/src/win32/winsock/testdata/afunix2199-windows.txt` (x64), `afunix2199-x86-windows.txt` (x86) |

Run 51837351843 (2026-12-25), Windows Server 2025 and 2022: the two x64
jobs printed the same, byte for byte, and so did the two x86 jobs. x86
differs from x64 in three places only: `ext-acceptex got=4`, the layout
of AcceptEx's address blocks, and the poll's `info=28`. What it showed
is in the doc comment of `winsock/unix/transport.rs`; in short:

- All eight extension functions are handed out for an AF_UNIX socket.
- AcceptEx pends (997, Internal 0x103), also with a connection waiting
  already (then it has ended at once: Internal 0, the event set). Its
  packet has the listener's key and the first data's length; with data
  asked for it waits for the data, and ends with 0 bytes when the client
  closes. Room for an address under 126 bytes: it pends, and ends with
  STATUS_BUFFER_TOO_SMALL (GetLastError 122) when a connection comes,
  which stays for the next accept.
- The address blocks, x64: the SOCKADDR_UN at the block's start, and
  the u16 110 in its last two bytes. x86: the local block has four zero
  bytes, then a count of 1, the u16 108 and the address; the remote one
  the same without the four zero bytes. Local is the listener's name,
  remote the client's (zeros when not bound).
- Before SO_UPDATE_ACCEPT_CONTEXT getsockname fails with 10022 and
  getpeername with 10057; send and recv work. A short or NULL option
  value is 10014. An accept socket that is bound, a listener that does
  not listen, a TCP accept socket: 10022.
- CancelIoEx on the listener ends it with 995 (STATUS_CANCELLED); on the
  accept socket it finds nothing (1168); closing the accept socket ends
  it with 995.
- ConnectEx needs a bound socket (10022 else); a bind to the family
  alone (2 bytes) is enough. It pends, and its packet has 0 bytes, or
  the length of the data sent first. getpeername fails with 10057 until
  SO_UPDATE_CONNECT_CONTEXT. To a path nobody listens on it fails in the
  call with 10061 and no packet, and the socket connects fine after.
- DisconnectEx pends and has ended at once; the peer reads 0 bytes, and
  a send after it fails with 10058.
- Overlapped receives end in the order made; one done in the call posts
  its packet all the same, unless FILE_SKIP_COMPLETION_PORT_ON_SUCCESS;
  one of no bytes ends when data comes and leaves it. The peer's
  shutdown or graceful close ends one with 0 bytes; a reset with
  GetLastError 64 (WSAGetOverlappedResult 10054, STATUS_CONNECTION_RESET
  0xC000020D), and calls after it fail at once with 10054, the
  OVERLAPPED untouched and no packet. The socket's own closesocket ends
  one with 1236 (STATUS_LOCAL_DISCONNECT 0xC0000241); its own
  shutdown(SD_RECEIVE) leaves one pending, fails the next with 10058,
  and closesocket then ends the pending one with 995.
- Two sends of 64 KiB to a peer that does not read are done in the call;
  the third and fourth pend, and end once the peer has read everything.
  A cancelled one ends with 995; closesocket ends one with 64.
- A completion routine gets error 0 and the bytes; 10054 after a reset.
- A socket made without WSA_FLAG_OVERLAPPED does WSARecv with an
  OVERLAPPED in the call; a completion port refuses it (87).
- ReadFile and WriteFile on an AF_UNIX socket with overlapped I/O work
  without an OVERLAPPED (a TCP socket's fail with 87), and with one as
  WSARecv and WSASend do (997, 996 while incomplete, 0 bytes at the end).
  GetFileType 3; GetFileSize fails with 1, FlushFileBuffers with 1;
  DuplicateHandle gives a second handle of the socket; CloseHandle
  closes it.
- The poll of `\Device\Afd` (IOCTL 0x12024): AFD_POLL_ACCEPT 0x80 for a
  listener with a connection waiting, 0x44 connected, 0x45 with data,
  0x4c after the peer's shutdown or close, 0x54 after a reset, 0x100
  with STATUS_CONNECTION_REFUSED for a connect that failed.

Not replayed by OTW's tests (see `unix/transport_tests.rs`): the two
AcceptEx under way at once (`ax-two-*`, `ax-listener-closed*`), the
family of getpeername after AcceptEx of a client that was not bound
(0 here, 1 in `afunix2175.c`'s run), `sync-writefile-closed-peer` and
the two lines after it, and the `afd-*` lines (OTW has no poll of
`\Device\Afd` yet).
