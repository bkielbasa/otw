---
title: "DHCP options QEMU's user network cannot send, and the filters that run backwards"
date: 2026-12-17
issue: [528, 637, 638]
tags: [qemu, networking, testing, debugging]
description: "QEMU's slirp DHCP server sends a fixed set of options and ignores DHCPINFORM. Two filter-redirectors per direction let a small script add option 252 and answer INFORM, as long as you know that a netdev's filters run in reverse order for the frames it receives."
---

To test a DHCP client you need a DHCP server that says what you want it to
say. Ours had to hand out option 252, the address of a proxy auto-config
script that WPAD (Windows' "Automatically detect settings") asks DHCP for
before it tries DNS, and later it had to answer a DHCPINFORM, the message a
client whose address was set by hand sends to learn the network's options
without taking a lease. The test VMs run under QEMU with its user-mode
network (`-netdev user`, slirp), because it needs no root, no bridge and no
second machine. Slirp does neither.

## What slirp's DHCP server does

Slirp's built-in BOOTP/DHCP server answers a fixed set of options and
ignores what the client asks for. A capture of a lease in our VM (the client
asks for 1, 3, 6, 15 and 252 in option 55):

```
0.0.0.0:68  -> 255.255.255.255:67  DISCOVER  55=[1, 3, 6, 15, 252]
10.0.2.2:67 -> 255.255.255.255:68  OFFER     53, 54, 1, 3, 6, 51
0.0.0.0:68  -> 255.255.255.255:67  REQUEST   55=[1, 3, 6, 15, 252]
10.0.2.2:67 -> 255.255.255.255:68  ACK       53, 54, 1, 3, 6, 51
```

No 15, no 252, and there is no `-netdev user` property to add them
(`domainname=` exists for 15 in newer QEMUs; nothing exists for an arbitrary
code). DHCPINFORM fares worse: libslirp's `bootp.c` replies only to DISCOVER
and REQUEST (`if (dhcp_msg_type != DHCPDISCOVER && dhcp_msg_type !=
DHCPREQUEST) return;`), so an INFORM gets no answer at all and the client
retries until it gives up.

## Putting a script between the NAT and the guest

QEMU's network filters can take frames off a netdev's queue and hand them to
a chardev, and inject frames from another chardev back into the same place.
`filter-redirector` with `outdev=` takes every frame; one with `indev=` puts
frames in. With a pair on each direction, a small Python script sits
between slirp and the guest:

- `queue=tx` (frames the netdev *sends*, slirp to guest): the script adds
  the options to every DHCP reply (UDP 67 to 68 with the magic cookie),
  fixing the IP length and checksum, and passes everything else unchanged.
- `queue=rx` (frames the netdev *receives*, guest to slirp): the script
  passes everything on, except a DHCPINFORM, which it answers itself with a
  DHCPACK (`yiaddr` 0, no lease time, to the client's `ciaddr`) injected on
  the *tx* side, towards the guest.

The frames on the chardevs are a 4-byte big-endian length followed by the
Ethernet frame. The script connects to four chardev servers QEMU listens on:

```
-chardev socket,id=dhcpout,host=127.0.0.1,port=P1,server=on,wait=off
-chardev socket,id=dhcpin,host=127.0.0.1,port=P2,server=on,wait=off
-chardev socket,id=dhcprxout,host=127.0.0.1,port=P3,server=on,wait=off
-chardev socket,id=dhcprxin,host=127.0.0.1,port=P4,server=on,wait=off
-object filter-redirector,id=r0,netdev=net0,queue=tx,outdev=dhcpout
-object filter-redirector,id=r1,netdev=net0,queue=tx,indev=dhcpin
-object filter-redirector,id=r2,netdev=net0,queue=rx,indev=dhcprxin
-object filter-redirector,id=r3,netdev=net0,queue=rx,outdev=dhcprxout
```

Look at the order of the last two lines: on the rx queue the `indev`
redirector comes *before* the `outdev` one. The first version of this setup
had them the other way round, the same order as the tx pair, and the guest
stopped receiving anything at all.

## The symptom: a link with nothing on it

With the rx pair added in tx order, the kernel's log in the VM said, every
five seconds:

```
OTW kernel: network: no address yet (link up, 0 frames received, 1 sent)
OTW kernel: network: no address yet (link up, 0 frames received, 2 sent)
...
OTW kernel: network: no address yet (link up, 0 frames received, 16 sent)
```

The DISCOVERs went out, and slirp never answered. Yet in the same setup a
VM whose address was set by hand did get its DHCPINFORM answered (the
script's own reply, injected on the tx side), so injecting towards the guest
worked; only the forwarding towards slirp was broken.

## The cause: rx runs the list backwards

QEMU keeps a netdev's filters in one list, in the order they were created,
and walks it front to back for frames the netdev sends (tx) and back to
front for frames it receives (rx) (`filter_receive_iov` in `net/net.c`). A
filter that passes a frame on (`qemu_netfilter_pass_to_next`) hands it to
the next filter *in that direction*. So for the guest's frames:

```mermaid
sequenceDiagram
    participant G as guest NIC
    participant R3 as r3 (rx, indev)
    participant R2 as r2 (rx, outdev)
    participant S as script
    participant N as slirp
    Note over G,N: created r2 (outdev) then r3 (indev): rx visits r3 first
    G->>R3: DISCOVER
    R3->>R2: passed on (no outdev)
    R2->>S: taken off the queue
    S->>R3: put back (indev = r3)
    R3->>R2: "next" in rx order is r2 again
    R2->>S: taken again... and again
    Note over N: slirp never sees a frame
```

The frame the script puts back enters the chain at the injecting filter and
continues in rx order, which leads straight back to the redirector that took
it. Every frame from the guest went round the loop for ever, slirp received
nothing, and so the guest received nothing either. Created the other way
round (indev first), rx order visits the outdev filter first; the frame the
script returns enters at the indev filter, whose "next" in rx order is
whatever was created before it, and then the netdev:

```mermaid
sequenceDiagram
    participant G as guest NIC
    participant R3 as r3 (rx, outdev)
    participant S as script
    participant R2 as r2 (rx, indev)
    participant N as slirp
    G->>R3: DISCOVER
    R3->>S: taken off the queue
    S->>R2: put back (or a DHCPINFORM answered on the tx side)
    R2->>N: passed on in rx order: earlier filters, then the netdev
    N-->>G: OFFER (through the tx pair, which adds 15 and 252)
```

The same rule explains a puzzle in the packet capture: `filter-dump`,
created before all four redirectors, sees the guest's DHCPINFORM never (the
script answers it, so it is not put back, and the dump comes last in rx
order) while it sees every DISCOVER the script forwarded.

With the order fixed the capture shows the lease with the script's options,
and the INFORM from a card set by hand is answered:

```
dhcp-options: DHCPINFORM xid eec3393a from 10.0.2.15 (52:54:00:12:34:56,
  Ethernet to ff:ff:ff:ff:ff:ff, IP to 255.255.255.255): type=08,
  client id=01525400123456, host=OTW, vendor class=MSFT 5.0,
  asks for=[1, 3, 6, 15, 252]
dhcp-options: DHCPACK to it with options [252, 15]
OTW kernel: network: DHCPACK to DHCPINFORM from 10.0.2.2 (options [54, 252, 15];
  domain Some("corp.example"), proxy auto-config script (option 252)
  Some("http://10.0.2.2:8123/wpad.dat"))
```

## What to take from it

- Slirp's DHCP server is fine for getting an address and useless for testing
  anything a DHCP option drives (WPAD, PXE boot options, NTP and domain
  search lists, vendor options) or any message besides DISCOVER and REQUEST.
  Filter-redirectors let you fix that from outside QEMU with a small script,
  without root, a tap device or a second DHCP server on a bridge.
- QEMU's netdev filters are one ordered list walked in opposite directions
  for the two queues. A redirector pair that works on `queue=tx` loops on
  `queue=rx` if you create it in the same order: create the injecting
  (`indev`) filter first there, or place them explicitly with the filters'
  `position`/`insert` properties.
- When frames vanish in one direction only, check whether what you inject
  can reach the filter that took it. A loop like this looks exactly like a
  dead link.
