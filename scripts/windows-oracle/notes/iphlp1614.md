---
program: iphlp1614.c
issues: [1614, 1642, 1643, 1644]
prints: "the layouts of MIB_IPFORWARD_ROW2, MIB_IPNET_ROW2 and SOCKADDR_INET, GetIpForwardTable2's rows, GetBestRoute2's answers and errors, GetIpNetTable2, GetIpNetEntry2 and ResolveIpNetEntry2, the thread's compartment id, and the texts and errors of RtlIpv4/6AddressToString(Ex)A/W and RtlIpv4/6StringToAddress(Ex)A/W; round r1642: the protocol statistics (GetIp/Tcp/Udp/IcmpStatistics(Ex)), GetAddrInfoExW with an event, a routine and GetAddrInfoExCancel, and IPv6 routes (the AF_INET6 table, v4-mapped destinations)"
kept_as:
  - crates/otw-win32-net/src/win32/nt6/testdata/iphlp1614-windows.txt
  - crates/otw-win32-net/src/win32/nt6/testdata/iphlp1642-windows.txt
  - crates/otw-win32-net/src/win32/ws2/testdata/addrinfoex1643-windows.txt
---

# iphlp1614: `iphlp1614.c`

The routing, neighbour and compartment calls of IPHLPAPI and NTDLL's address
texts that the .NET runtime imports (#1614). Built 32- and 64-bit (workflow
`iphlp1614.yml`), run on Windows Server 2025 and 2022.

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 51314872899 | 2026-12-23 | Server 2025 and 2022, x86 and x64 | `ci-1614` (deleted) |
| 51315936867 | 2026-12-23 | Server 2025 and 2022, x86 and x64 (kept) | `ci-1614` (deleted) |
| 51329895686 | 2026-12-23 | Server 2025 and 2022, x86 and x64, `r1642` (kept) | `ci-1642` (deleted) |

The kept output has the A lines only (the W forms printed the same), with
the runner's addresses and link-local addresses written by their role.

## Findings

- Layouts: MIB_IPFORWARD_ROW2 104 bytes, MIB_IPNET_ROW2 88, SOCKADDR_INET
  28, the same for 32- and 64-bit; a table's rows start at offset 8.
- Routes of an interface with an address: the default route (protocol
  NETMGMT, immortal; metric 0 on Server 2022, 1 on 2025), its subnet, its
  own address /32, the subnet's broadcast /32, 224/4 and 255.255.255.255.
  The loopback interface: 127/8, 127.0.0.1, 127.255.255.255, 224/4 and
  255.255.255.255. Sorted by destination, then interface.
- GetBestRoute2: bad arguments 87 with both outputs untouched; an unknown
  index 2; an unknown LUID or a source address no interface has 1168; no
  route 1231; 127.0.0.1 asked through the card 87; a multicast destination
  0 with an empty row and the card's address as the source.
- ResolveIpNetEntry2: 67 for an address that does not answer, after a few
  seconds; the card's own address and the broadcasts answer with the card's
  MAC; an address on the loopback interface is permanent with no MAC.
- The compartment id is 1; setting 0 or 1 succeeds, another id gives 1168;
  both calls leave the last error 0.
- The address texts: zero compression and the dotted tail, the port and
  scope forms, and STATUS_INVALID_PARAMETER with the length needed for a
  short buffer. A string that fails partway leaves part of the address
  written on Windows; OTW writes none.

Not measured: an unknown LUID in GetIpNetEntry2/ResolveIpNetEntry2, a source
address on another interface than the one named, what GetIpNetTable2 leaves
in its out pointer for a bad family.

## Round r1642 (#1642, #1643, #1644)

`iphlp1614.exe r1642`, workflow copy with that argument on `ci-1642`.

- Statistics: MIB_IPSTATS 92 bytes, MIB_TCPSTATS 60, MIB_UDPSTATS 20,
  MIB_ICMP 104, MIB_ICMP_EX 2064, 32- and 64-bit alike. NULL is 87; a
  family other than AF_INET/AF_INET6 is 87 for the IP and ICMP calls and
  50 for TCP and UDP; failures leave the structure and the last error
  alone, success sets the last error to 0. GetIcmpStatistics(NULL) faults.
  Settings: forwarding 2, TTL 128, reassembly timeout 60; TCP RTO algorithm
  4, RtoMin 5, RtoMax and MaxConn 0xFFFFFFFF, for both families.
  dwNumIf was GetIpInterfaceTable's count; dwNumAddr (15 IPv4, 13 IPv6 with
  3 unicast addresses each) and dwNumRoutes (14 of 18 IPv4 rows, 5 of 8
  IPv6 rows: the IPv6 rows but the 3 ff00::/8 ones) did not follow a table
  that was settled.
- GetAddrInfoExW: ADDRINFOEX 44/72 bytes. The result pointer is set NULL
  first, an OVERLAPPED's Internal WSAEINPROGRESS, the handle NULL. Answers
  keep the hints' socket type and protocol, have no blob or provider,
  AI_NUMERICHOST for an address given as text; an unknown service is port
  0; NS other than ALL/DNS 10108; family 99 10047 on 2022 and 8 on 2025.
  An address as text answers in the call even with an OVERLAPPED (no event,
  no routine, Internal left WSAEINPROGRESS); a name is 997, then the event
  or the routine, which runs on another thread without an alertable wait,
  with (error, 0, OVERLAPPED). An OVERLAPPED with neither an event nor a
  routine, or with both, and a timeout, handle or routine without one, are
  WSAEINVAL. A NULL result pointer faults.
- GetAddrInfoExCancel: 0 with last error 10111 for a lookup under way (its
  routine then ran on the cancelling thread with 10111, or its event was
  set; the result stayed NULL); 6 for NULL, a NULL handle, a bogus handle
  and a lookup that ended, the last error left alone. Whether the routine
  ran inside GetAddrInfoExCancel or at the next alertable wait was not told
  apart. GetAddrInfoExOverlappedResult answers Internal as it is.
- IPv6 routes: the AF_INET6 table had ::1/128 and ff00::/8 on the loopback
  interface, fe80::/64, the link-local address /128 and ff00::/8 on each
  card. A v4-mapped destination takes the IPv4 route made IPv6 (::ffff:d,
  prefix + 96, next hop and source mapped), whichever interface index is
  given; a v4-mapped or IPv4 source is taken, ::1 is 87; `::` 1168;
  `::8.8.8.8` 1231; a scope id on ::1 or a bad one on fe80::1 87.
