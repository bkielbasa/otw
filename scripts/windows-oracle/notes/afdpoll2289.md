---
program: afdpoll2289.c
issues: [2289]
prints: "The poll of \\Device\\Afd (IOCTL_AFD_POLL through NtDeviceIoControlFile, as mio, wepoll and libuv wait for sockets): how the device opens and binds to a completion port, the base-handle WSAIoctls, what a poll says of a TCP and a UDP socket in each state, several sockets in one poll, what it refuses, polls that pend and end through a port, an event, the handle itself or an APC routine, the timeout, cancelling, the Exclusive flag, a socket as the device, and which of several polls of one socket an event ends"
kept_as:
  - crates/otw-win32-net/src/win32/winsock/testdata/afdpoll2289-windows.txt
  - crates/otw-win32-net/src/win32/winsock/testdata/afdpoll2289-x86-windows.txt
---

# afdpoll2289: `afdpoll2289.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `afdpoll2289.c` (`cl /nologo /W3 afdpoll2289.c ws2_32.lib ntdll.lib`, x86 and x64; workflow `afdpoll2289.yml`, branch `ci-2289`, `windows-2025` and `windows-2022`) | a poll through a handle that waits as `LABEL st=<NTSTATUS> io=<Status> info=<Information> handles=N [which=<place in the input> events=.. status=..] waited=<0 or 1: 30 ms or more>`; one that may pend as `LABEL st=.. io=untouched` or the same; a packet as `ok= gle= got= key= ov=<r0..r7, none or the value>` and the request's block and output after it; GetQueuedCompletionStatusEx's entries as `[key= ov= internal= got=]`; NtCancelIoFileEx as `st= cio= cinfo=` | `crates/otw-win32-net/src/win32/winsock/testdata/afdpoll2289-windows.txt` (x64), `afdpoll2289-x86-windows.txt` (x86: the lines that differ) |

Runs 51850228063, 51850615011 and 51850896604 (2026-12-25; the last is
the one kept), Windows Server 2025 and 2022: the two x64 jobs printed
the same, byte for byte, and so did the two x86 jobs. x86 differs from
x64 in the sizes only: an entry of AFD_POLL_INFO is 12 bytes, not 16
(`info=28`, `info=40`, `got=28`), and the base-handle ioctls give 4
bytes. What it showed is in the doc comment of `winsock/afd.rs`; in
short:

- The device opens under `\Device\Afd` with any name after it, in any
  case, with any disposition, through NtCreateFile and NtOpenFile:
  status 0, Information 0, GetFileType 3. `\Device\Afdx`:
  STATUS_OBJECT_NAME_NOT_FOUND. A handle opened without
  FILE_SYNCHRONOUS_IO_* binds to a port once (again: 87) and takes
  SetFileCompletionNotificationModes; one opened with it refuses both.
- SIO_BASE_HANDLE and SIO_BSP_HANDLE, _SELECT and _POLL give the socket
  itself; with no or a short output WSAEFAULT, the count untouched.
- What a socket has: an idle listener, a fresh, a bound and a
  connecting TCP socket nothing; a listener with a connection 0x80
  (again at the next poll); a connected one 0x44, with data 0x45, with
  an urgent byte 0x46, after the peer's FIN 0x4c (read or not, the peer
  closed or not), a FIN behind data 0x4d, after its own shutdown 0x44,
  reset 0x54 (also after recv failed), a connect that failed 0x100 with
  the status 0xC0000236 beside it, a full send buffer 0x40; UDP 0x04,
  0x05 with a datagram, 0x44 connected. A poll says what the socket has
  of the events asked; with none of them it waits. AFD_POLL_RECEIVE is
  not said at a FIN, AFD_POLL_SEND not after a failed connect.
- Several sockets: those that have something, in the order given.
  Either buffer shorter than 16 + N entries, no sockets, Exclusive
  through a handle that waits: 0xC000000D, the block untouched. A
  handle that is none 0xC0000008, an event's 0xC0000024.
- Through a handle bound to a port: nothing to say gives 0x103, the
  block untouched; something to say gives 0, the block untouched until
  the packet is taken. The packet: Information, the handle's key, the
  ApcContext. No ApcContext: no packet. A timeout: a packet of 16
  bytes, 0x102 in the block. FILE_SKIP_COMPLETION_PORT_ON_SUCCESS: one
  done in the call posts none and writes the block in the call. A
  routine on a bound handle: 0xC000000D.
- A poll that waits ends with only the events that came, of those
  asked; closesocket of a socket it names ends it with 0x20, asked for
  or not.
- NtCancelIoFileEx: 0 and {0, 0}, the poll's block 0xC0000120 with
  Information 16 and the buffer as given, its packet failing with 995;
  nothing to cancel: 0xC0000225 in both. A NULL block cancels all, the
  newest first. CancelIoEx and CancelIo the same (1168). CloseHandle of
  the device cancels its polls.
- Exclusive: a second exclusive poll of a socket ends the first with
  status 0 and no sockets, through whatever handle and whatever the
  events; not between an exclusive and a plain one, nor for other
  sockets.
- Several plain polls of one socket: an event ends the oldest only,
  saying the event if the newest one's mask has it (`o-newer`, `o-fin`,
  `t-masks`); the others end by cancelling only (`o-next`, `t-three`).
  A poll made while the event is there ends at once.
- With no port: the event given is unset as a poll pends and set as it
  ends; with none the handle itself is signalled; a routine is called
  in an alertable wait with the ApcContext, the block and 0, also for a
  poll done in the call, a cancelled one and a timeout.
- A socket is a device too (libuv): the same, with that socket's key; a
  socket may poll itself.
