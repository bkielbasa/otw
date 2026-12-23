---
program: iphlp1614.c
issues: [1614]
prints: "the layouts of MIB_IPFORWARD_ROW2, MIB_IPNET_ROW2 and SOCKADDR_INET, GetIpForwardTable2's rows, GetBestRoute2's answers and errors, GetIpNetTable2, GetIpNetEntry2 and ResolveIpNetEntry2, the thread's compartment id, and the texts and errors of RtlIpv4/6AddressToString(Ex)A/W and RtlIpv4/6StringToAddress(Ex)A/W"
kept_as:
  - crates/otw-win32-net/src/win32/nt6/testdata/iphlp1614-windows.txt
---

# iphlp1614: `iphlp1614.c`

The routing, neighbour and compartment calls of IPHLPAPI and NTDLL's address
texts that the .NET runtime imports (#1614). Built 32- and 64-bit (workflow
`iphlp1614.yml`), run on Windows Server 2025 and 2022.

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 51314872899 | 2026-12-23 | Server 2025 and 2022, x86 and x64 | `ci-1614` (deleted) |
| 51315936867 | 2026-12-23 | Server 2025 and 2022, x86 and x64 (kept) | `ci-1614` (deleted) |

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
