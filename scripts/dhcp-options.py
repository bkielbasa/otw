#!/usr/bin/env python3
"""Add DHCP options to the replies QEMU's user network sends a VM.

QEMU's user network (slirp) answers DHCP with a fixed set of options and
cannot be told to send others, such as option 252 (the proxy auto-config
script's address that WPAD asks for first, #528). run-os.sh (VM_DHCP_OPTIONS)
puts this program between the NAT and the guest with two QEMU
filter-redirectors on the netdev's transmit queue: every frame the NAT sends
the guest comes here (OUT-PORT), and goes on to the guest from here
(IN-PORT); DHCP replies get the options on the way.

    dhcp-options.py OUT-PORT IN-PORT 'CODE=TEXT[;CODE=TEXT...]'

e.g. '252=http://10.0.2.2:8123/wpad.dat;15=corp.example'. QEMU listens on
both ports (chardev server); the frames there are a 4-byte big-endian length
and the Ethernet frame. Ends when QEMU closes them.
"""

import socket
import struct
import sys
import time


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


def add_options(frame, options):
    """The frame with `options` added if it is a DHCP reply (UDP 67 to
    68 with the magic cookie), else the frame unchanged."""
    if len(frame) < 14 + 20 + 8 + 240 or frame[12:14] != b"\x08\x00":
        return frame
    ip = 14
    ihl = (frame[ip] & 0x0F) * 4
    if frame[ip + 9] != 17:
        return frame
    udp = ip + ihl
    source, destination = struct.unpack("!HH", frame[udp:udp + 4])
    if (source, destination) != (67, 68):
        return frame
    bootp = udp + 8
    if frame[bootp + 236:bootp + 240] != b"\x63\x82\x53\x63":
        return frame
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
    struct.pack_into("!H", ip_header, 2, ihl + udp_length)
    struct.pack_into("!H", ip_header, 10, 0)
    struct.pack_into("!H", ip_header, 10, checksum(bytes(ip_header)))
    return bytes(frame[:ip]) + bytes(ip_header) + udp_header + bytes(payload)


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


def main():
    out_port, in_port, text = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
    options = parse_options(text)
    out_conn, in_conn = connect(out_port), connect(in_port)
    print(f"dhcp-options: adding {[code for code, _ in options]} to DHCP replies", file=sys.stderr, flush=True)
    while True:
        head = read_exact(out_conn, 4)
        if head is None:
            return
        (length,) = struct.unpack("!I", head)
        frame = read_exact(out_conn, length)
        if frame is None:
            return
        changed = add_options(frame, options)
        if changed is not frame:
            print(f"dhcp-options: a DHCP reply to the guest, options {[code for code, _ in options]} added", file=sys.stderr, flush=True)
        in_conn.sendall(struct.pack("!I", len(changed)) + changed)


if __name__ == "__main__":
    main()
