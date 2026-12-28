#!/usr/bin/env python3
"""Two TrueType fonts as one collection (#2445): fontinst2445_ttc.py A.ttf B.ttf OUT.ttc

The tables are copied as they are; only the table directories' offsets
change. For the font-install probe, which wants to see the registry value
a collection gets.
"""
import struct
import sys


def tables(data):
    count = struct.unpack(">H", data[4:6])[0]
    out = []
    for index in range(count):
        tag, checksum, offset, length = struct.unpack(">4sLLL", data[12 + index * 16:28 + index * 16])
        out.append((tag, checksum, data[offset:offset + length]))
    return data[:12], out


def main(first, second, out):
    fonts = [tables(open(path, "rb").read()) for path in (first, second)]
    header = 12 + 4 * len(fonts)
    directories = [12 + 16 * len(font[1]) for font in fonts]
    at = header + sum(directories)
    body = b""
    heads = []
    for start, entries in fonts:
        directory = start
        for tag, checksum, table in entries:
            directory += struct.pack(">4sLLL", tag, checksum, at + len(body), len(table))
            body += table + b"\0" * (-len(table) % 4)
        heads.append(directory)
    offsets = [header + sum(directories[:index]) for index in range(len(fonts))]
    with open(out, "wb") as f:
        f.write(b"ttcf" + struct.pack(">HHL", 1, 0, len(fonts)) + b"".join(struct.pack(">L", o) for o in offsets))
        f.write(b"".join(heads) + body)


if __name__ == "__main__":
    main(*sys.argv[1:4])
