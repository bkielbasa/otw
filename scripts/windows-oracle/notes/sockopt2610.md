---
program: sockopt2610.c
issues: [2610]
prints: "getsockopt and setsockopt across IPv4/IPv6 TCP and UDP and AF_UNIX sockets: invalid handles, SO_SNDTIMEO and SO_RCVTIMEO values and short/NULL buffers and WSADuplicateSocket preservation, unknown levels and unknown optnames on SOL_SOCKET, IPPROTO_IP, IPPROTO_TCP, IPPROTO_UDP and IPPROTO_IPV6, and initial reads and round-trips of standard options"
kept_as:
  - crates/otw-win32-net/src/win32/winsock/testdata/sockopt2610-windows.txt
---

# sockopt2610: `sockopt2610.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `sockopt2610.c` (`cl /nologo /W3 sockopt2610.c ws2_32.lib`, x86 and x64; workflow `sockopt2610.yml`, branch `ci-2610`, `windows-2025` and `windows-2022`) | `LABEL ret=.. wsa=.. [seh=..] [len=.. raw=.. | val=..]` | `crates/otw-win32-net/src/win32/winsock/testdata/sockopt2610-windows.txt`, replayed by `winsock/sockopt_tests.rs` |

Run 53292090267 (2027-01-02, branch `ci-2610`, deleted), Windows Server
2025 and 2022, x86 and x64: all four jobs printed the same 2,111 lines,
byte for byte.

What it settled:

- Invalid handles (`INVALID_SOCKET`, `0xDEAD`) fail with `WSAENOTSOCK`
  (10038) before `optval`, `optlen`, `level` or `optname` is checked.
- On a valid socket, `getsockopt` checks `optval == NULL`,
  `optlen == NULL` and `*optlen <= 0` first, failing with `WSAEFAULT`
  (10014) and leaving `*optlen` and `optval` untouched; `setsockopt`
  checks `optval == NULL && optlen != 0` first (`WSAEFAULT`).
- `SO_SNDTIMEO` (`0x1005`) and `SO_RCVTIMEO` (`0x1006`) start at `0` on
  TCP, UDP and `AF_UNIX`, accept any 4-byte `DWORD` (`setsockopt` with
  `optval == NULL` or unsigned `optlen < 4` fails with `WSAEFAULT` and
  keeps the previous value), and read back as 4 bytes (`getsockopt` with
  signed `*optlen < 4` fails with `WSAEFAULT`, leaving `*optlen` and
  `optval` untouched). `WSADuplicateSocket` copies both timeouts as they
  were at hand-over; later changes on the original do not change the
  duplicate's.
- Unknown options (`0`, `0x7FFF`, `-1`, ...) leave `optval` untouched and
  set `*optlen = 0`:
  - TCP (`AF_INET` and `AF_INET6`): `WSAENOPROTOOPT` (10042) on
    `SOL_SOCKET`, `IPPROTO_TCP`, `IPPROTO_IP` and `IPPROTO_IPV6`;
    `WSAEINVAL` (10022) on `IPPROTO_UDP`, `IPPROTO_ICMP` and any other
    level (`999`, `0x7FFF`, `-1`).
  - UDP (`AF_INET` and `AF_INET6`): `WSAENOPROTOOPT` (10042) on
    `IPPROTO_IP` and `IPPROTO_IPV6` (and for TCP-only `SOL_SOCKET`
    options `SO_ACCEPTCONN`, `SO_KEEPALIVE`, `SO_LINGER`,
    `SO_DONTLINGER`, `SO_OOBINLINE`, leaving `*optlen` as given);
    `WSAEINVAL` (10022) on unknown `SOL_SOCKET` and `IPPROTO_UDP`
    options, `IPPROTO_TCP`, `IPPROTO_ICMP` and any other level.
  - `AF_UNIX`: `WSAENOPROTOOPT` (10042) on every unknown option and every
    unknown level (`*optlen = 0`; `SO_BROADCAST` leaves `*optlen`).
- Standard options (`SO_DEBUG`, `SO_ACCEPTCONN`, `SO_KEEPALIVE`,
  `SO_DONTROUTE`, `SO_BROADCAST`, `SO_OOBINLINE`, `SO_SNDBUF`,
  `SO_RCVBUF`, `SO_GROUP_ID`, `SO_GROUP_PRIORITY`, `SO_MAX_MSG_SIZE`,
  `SO_PROTOCOL_INFOA`/`W`, `SO_CONDITIONAL_ACCEPT`, `TCP_NODELAY`,
  `TCP_KEEPIDLE`, `TCP_KEEPCNT`, `TCP_KEEPINTVL`, `IP_TTL`, `IP_TOS`,
  `IP_DONTFRAGMENT`, `IPV6_V6ONLY`, `IPV6_UNICAST_HOPS`, `UDP_NOCHECKSUM`,
  `UDP_SEND_MSG_SIZE`, `UDP_RECV_MAX_COALESCED_SIZE`, ...) read back their
  defaults and set values with 1-byte or 4-byte lengths as measured.
