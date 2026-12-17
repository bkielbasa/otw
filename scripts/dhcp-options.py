#!/usr/bin/env python3
"""Add DHCP options to the replies QEMU's user network sends a VM, and
answer the VM's DHCPINFORM with them.

QEMU's user network (slirp) answers DHCP with a fixed set of options and
cannot be told to send others, such as option 252 (the proxy auto-config
script's address that WPAD asks for first, #528); it does not answer a
DHCPINFORM at all (what a card with an address set by hand sends to learn
the options, #638). run-os.sh (VM_DHCP_OPTIONS) puts this program between
the NAT and the guest with QEMU filter-redirectors on the netdev: every
frame the NAT sends the guest comes here (TX-OUT) and goes on to the guest
from here (TX-IN), DHCP replies getting the options on the way; every frame
the guest sends comes here (RX-OUT) and goes on to the NAT (RX-IN), except
a DHCPINFORM, which is answered here with a DHCPACK carrying the options.

    dhcp-options.py TX-OUT TX-IN RX-OUT RX-IN 'CODE=TEXT[;CODE=TEXT...]'
    dhcp-options.py --self-test

e.g. '252=http://10.0.2.2:8123/wpad.dat;15=corp.example'. QEMU listens on
the ports (chardev server); the frames there are a 4-byte big-endian length
and the Ethernet frame. Ends when QEMU closes them. Each DHCPINFORM and the
answer are described on stderr.
"""

import socket
import struct
import sys
import threading
import time

COOKIE = b"\x63\x82\x53\x63"
# slirp's own addresses: its MAC (until a frame from it says otherwise) and
# the DHCP server's address it gives.
NAT_MAC = bytes.fromhex("52550a000202")
SERVER_IP = bytes([10, 0, 2, 2])


def parse_options(text):
    options = []
    for part in text.split(";"):
        if not part.strip():
            continue
        code, value = part.split("=", 1)
        options.append((int(code), value.encode()))
    return options


def checksum(data):
    if len(data) % 2:
        data += b"\0"
    total = sum(struct.unpack(f"!{len(data) // 2}H", data))
    while total >> 16:
        total = (total & 0xFFFF) + (total >> 16)
    return ~total & 0xFFFF


def bootp_of(frame, ports):
    """Where the BOOTP message of a DHCP frame between `ports` (UDP source,
    destination) starts, or None."""
    if len(frame) < 14 + 20 + 8 + 240 or frame[12:14] != b"\x08\x00":
        return None
    ip = 14
    ihl = (frame[ip] & 0x0F) * 4
    if frame[ip + 9] != 17:
        return None
    udp = ip + ihl
    if struct.unpack("!HH", frame[udp:udp + 4]) != ports:
        return None
    bootp = udp + 8
    if frame[bootp + 236:bootp + 240] != COOKIE:
        return None
    return bootp


def read_options(message):
    """A BOOTP message's options as (code, data) pairs, in order."""
    found = []
    at = 240
    while at < len(message):
        code = message[at]
        if code == 255:
            break
        if code == 0:
            at += 1
            continue
        length = message[at + 1]
        found.append((code, bytes(message[at + 2:at + 2 + length])))
        at += 2 + length
    return found


def udp_frame(destination_mac, source_mac, source_ip, destination_ip, payload):
    """An Ethernet frame with an IPv4 UDP datagram from port 67 to 68 (no
    UDP checksum, allowed over IPv4)."""
    udp = struct.pack("!HHHH", 67, 68, 8 + len(payload), 0) + payload
    ip = bytearray(struct.pack("!BBHHHBBH4s4s", 0x45, 0, 20 + len(udp), 0, 0, 64, 17, 0, source_ip, destination_ip))
    struct.pack_into("!H", ip, 10, checksum(bytes(ip)))
    return destination_mac + source_mac + b"\x08\x00" + bytes(ip) + udp


def add_options(frame, options):
    """The frame with `options` added if it is a DHCP reply (UDP 67 to
    68 with the magic cookie), else the frame unchanged."""
    bootp = bootp_of(frame, (67, 68))
    if bootp is None:
        return frame
    ip = 14
    udp = bootp - 8
    codes = {code for code, _ in options}
    # The options as they are (without the ones replaced), up to END.
    kept = bytearray()
    at = bootp + 240
    while at < len(frame):
        code = frame[at]
        if code == 255:
            break
        if code == 0:
            at += 1
            continue
        length = frame[at + 1]
        if code not in codes:
            kept += frame[at:at + 2 + length]
        at += 2 + length
    for code, value in options:
        kept += bytes([code, len(value)]) + value
    kept += b"\xff"
    # Keep the reply at least as long as it was (slirp pads it).
    old_length = len(frame) - (bootp + 240)
    if len(kept) < old_length:
        kept += b"\0" * (old_length - len(kept))
    payload = bytearray(frame[bootp:bootp + 240]) + kept
    udp_length = 8 + len(payload)
    udp_header = struct.pack("!HHHH", 67, 68, udp_length, 0)  # no UDP checksum (allowed over IPv4)
    ip_header = bytearray(frame[ip:udp])
    struct.pack_into("!H", ip_header, 2, (udp - ip) + udp_length)
    struct.pack_into("!H", ip_header, 10, 0)
    struct.pack_into("!H", ip_header, 10, checksum(bytes(ip_header)))
    return bytes(frame[:ip]) + bytes(ip_header) + udp_header + bytes(payload)


def inform_ack(frame, options, nat_mac=NAT_MAC, server_ip=SERVER_IP):
    """For a DHCPINFORM from the guest (UDP 68 to 67, option 53 = 8): the
    frame of the DHCPACK a server sends (RFC 2131 4.3.5): to the client's
    address (ciaddr) and hardware address, no address given (yiaddr 0), no
    lease time, the server's identifier and `options`. And a description
    of the INFORM. (None, None) for any other frame."""
    bootp = bootp_of(frame, (68, 67))
    if bootp is None:
        return None, None
    message = frame[bootp:]
    asked = read_options(message)
    if (53, b"\x08") not in asked:
        return None, None
    xid, ciaddr, chaddr = message[4:8], message[12:16], message[28:34]
    names = {53: "type", 61: "client id", 12: "host", 60: "vendor class", 55: "asks for"}
    described = []
    for code, data in asked:
        if code == 55:
            value = list(data)
        elif code in (12, 60):
            value = data.decode(errors="replace")
        else:
            value = data.hex()
        described.append(f"{names.get(code, code)}={value}")
    description = (f"DHCPINFORM xid {xid.hex()} from {'.'.join(map(str, ciaddr))} ({chaddr.hex(':')}, "
                   f"Ethernet to {frame[0:6].hex(':')}, IP to {'.'.join(map(str, frame[30:34]))}): {', '.join(described)}")
    reply = bytearray(236)
    reply[0:4] = b"\x02\x01\x06\x00"
    reply[4:8] = xid
    reply[12:16] = ciaddr
    reply[28:44] = message[28:44]
    reply += COOKIE
    reply += bytes([53, 1, 5, 54, 4]) + server_ip
    for code, value in options:
        reply += bytes([code, len(value)]) + value
    reply += b"\xff"
    if len(reply) < 300:
        reply += b"\0" * (300 - len(reply))
    return udp_frame(frame[6:12], nat_mac, server_ip, bytes(ciaddr), bytes(reply)), description


def connect(port):
    for _ in range(600):
        try:
            return socket.create_connection(("127.0.0.1", port))
        except OSError:
            time.sleep(0.1)
    sys.exit(f"dhcp-options: nothing listens on {port}")


def read_exact(conn, count):
    data = b""
    while len(data) < count:
        piece = conn.recv(count - len(data))
        if not piece:
            return None
        data += piece
    return data


def frames(conn):
    while True:
        head = read_exact(conn, 4)
        if head is None:
            return
        (length,) = struct.unpack("!I", head)
        frame = read_exact(conn, length)
        if frame is None:
            return
        yield frame


def self_test():
    options = parse_options("252=http://10.0.2.2:8123/wpad.dat;15=corp.example")
    mac = bytes.fromhex("525400123456")
    message = bytearray(236)
    message[0:4] = b"\x01\x01\x06\x00"
    message[4:8] = b"\x12\x34\x56\x78"
    message[12:16] = bytes([10, 0, 2, 15])
    message[28:34] = mac
    message += COOKIE + bytes([53, 1, 8, 61, 7, 1]) + mac + bytes([55, 5, 1, 3, 6, 15, 252, 255])
    inform = b"\xff" * 6 + mac + b"\x08\x00"
    udp = struct.pack("!HHHH", 68, 67, 8 + len(message), 0) + bytes(message)
    ip = bytearray(struct.pack("!BBHHHBBH4s4s", 0x45, 0, 20 + len(udp), 0, 0, 64, 17, 0, bytes([10, 0, 2, 15]), b"\xff" * 4))
    inform += bytes(ip) + udp
    ack, description = inform_ack(inform, options)
    assert description and "xid 12345678 from 10.0.2.15" in description and "asks for=[1, 3, 6, 15, 252]" in description, description
    assert ack[0:6] == mac and ack[6:12] == NAT_MAC
    assert ack[26:30] == SERVER_IP and ack[30:34] == bytes([10, 0, 2, 15]), "to ciaddr"
    assert checksum(ack[14:34]) == 0, "IP checksum"
    reply = ack[42:]
    assert reply[0] == 2 and reply[4:8] == b"\x12\x34\x56\x78" and reply[12:16] == bytes([10, 0, 2, 15]) and reply[16:20] == b"\0" * 4
    assert reply[28:34] == mac
    got = read_options(reply)
    assert got[0] == (53, b"\x05") and got[1] == (54, SERVER_IP), got
    assert (252, b"http://10.0.2.2:8123/wpad.dat") in got and (15, b"corp.example") in got and not any(c == 51 for c, _ in got)
    # Not an INFORM: a DISCOVER, a frame from the server, ARP.
    discover = inform.replace(bytes([53, 1, 8]), bytes([53, 1, 1]))
    assert inform_ack(discover, options) == (None, None)
    assert inform_ack(ack, options) == (None, None)
    assert inform_ack(b"\xff" * 12 + b"\x08\x06" + b"\0" * 28, options) == (None, None)
    # A reply from the NAT gets the options; others pass unchanged.
    assert add_options(ack, [(252, b"x")]) != ack
    assert add_options(inform, options) is inform
    print("dhcp-options: self-test passed")


def main():
    if sys.argv[1:] == ["--self-test"]:
        self_test()
        return
    tx_out, tx_in, rx_out, rx_in = (int(port) for port in sys.argv[1:5])
    options = parse_options(sys.argv[5])
    tx_out_conn, tx_in_conn = connect(tx_out), connect(tx_in)
    rx_out_conn, rx_in_conn = connect(rx_out), connect(rx_in)
    to_guest = threading.Lock()
    nat_mac = [NAT_MAC]
    codes = [code for code, _ in options]
    print(f"dhcp-options: adding {codes} to DHCP replies and answering DHCPINFORM", file=sys.stderr, flush=True)

    def from_guest():
        for frame in frames(rx_out_conn):
            ack, description = inform_ack(frame, options, nat_mac[0])
            if ack is None:
                rx_in_conn.sendall(struct.pack("!I", len(frame)) + frame)
                continue
            print(f"dhcp-options: {description}", file=sys.stderr, flush=True)
            with to_guest:
                tx_in_conn.sendall(struct.pack("!I", len(ack)) + ack)
            print(f"dhcp-options: DHCPACK to it with options {codes}", file=sys.stderr, flush=True)

    threading.Thread(target=from_guest, daemon=True).start()
    for frame in frames(tx_out_conn):
        if frame[12:14] in (b"\x08\x00", b"\x08\x06"):
            nat_mac[0] = frame[6:12]
        changed = add_options(frame, options)
        if changed is not frame:
            print(f"dhcp-options: a DHCP reply to the guest, options {codes} added", file=sys.stderr, flush=True)
        with to_guest:
            tx_in_conn.sendall(struct.pack("!I", len(changed)) + changed)


if __name__ == "__main__":
    main()
