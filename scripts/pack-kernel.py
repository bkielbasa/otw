#!/usr/bin/env python3
"""Compress a kernel into the section the boot stub unpacks it from (#2605).

usage: pack-kernel.py KERNEL.EFI SECTION
       pack-kernel.py --test-vectors DIR

SECTION is what `otw-disk pack-kernel STUB KERNEL SECTION OUT` puts into the
boot stub (baremetal/boot) as `.otwkrnl`: the header of
crates/otw-fs/src/update/unpack.rs, then a raw LZMA stream. An x86_64 kernel
goes through the x86 branch filter first; an ARM64 one does not.

The same kernel gives the same bytes with the same liblzma: the parameters
are all given here, and nothing of the time or the machine goes in.

--test-vectors writes what unpack_tests.rs and packed_tests.rs read
(crates/otw-fs/src/update/testdata).
"""

import os
import struct
import sys
import zlib

try:
    import lzma
except ImportError:
    sys.exit("pack-kernel: this Python has no lzma module (it was built without liblzma)")

MAGIC = b"OTWPACK2"
X86_64 = 0x8664


def machine(kernel):
    """The COFF machine of a PE image."""
    if kernel[:2] != b"MZ" or len(kernel) < 0x40:
        sys.exit("pack-kernel: the kernel is not a PE image")
    pe = struct.unpack_from("<I", kernel, 0x3C)[0]
    if kernel[pe:pe + 4] != b"PE\0\0":
        sys.exit("pack-kernel: the kernel is not a PE image")
    return struct.unpack_from("<H", kernel, pe + 4)[0]


def filters(size, x86, lc, lp, pb):
    # The dictionary is the whole kernel: the stub's is its output.
    chain = [{
        "id": lzma.FILTER_LZMA1,
        "dict_size": max(size, 4096),
        "lc": lc, "lp": lp, "pb": pb,
        "mode": lzma.MODE_NORMAL, "mf": lzma.MF_BT4, "nice_len": 273, "depth": 1000,
    }]
    return [{"id": lzma.FILTER_X86}] + chain if x86 else chain


def section(data, x86, lc=3, lp=0, pb=2):
    """The header and the stream of `data`."""
    chain = filters(len(data), x86, lc, lp, pb)
    stream = lzma.compress(data, format=lzma.FORMAT_RAW, filters=chain)
    if lzma.decompress(stream, format=lzma.FORMAT_RAW, filters=chain) != data:
        sys.exit("pack-kernel: the stream does not decompress to the kernel")
    properties = (pb * 5 + lp) * 9 + lc
    return MAGIC + struct.pack("<IIIBBH", len(data), len(stream), zlib.adler32(data), properties, x86, 0) + stream


def pack(kernel):
    if machine(kernel) == X86_64:
        return section(kernel, True)
    # ARM64's instructions are four bytes, at multiples of four.
    return section(kernel, False, lc=2, lp=2, pb=2)


def random_words(state):
    while True:
        state = (state * 1103515245 + 12345) & 0xFFFFFFFF
        yield state


def sample(size):
    """unpack_tests.rs's sample(): runs, repeats near and far, noise."""
    out = bytearray()
    for word in random_words(0x12345678):
        if len(out) >= size:
            return bytes(out[:size])
        kind = word >> 29
        if kind == 0:
            out += bytes([word >> 8 & 0xFF]) * ((word >> 16) % 40)
        elif kind in (1, 2) and len(out) > 300:
            back = 1 + (word >> 4) % min(len(out), 40000)
            for _ in range(3 + (word >> 20) % 200):
                out.append(out[-back])
        else:
            out += struct.pack("<I", word)


def small_kernel(coff_machine):
    """A PE32+ image of 4 KiB, build 0x6B27996E, not a program: its .text is
    mostly the bytes the x86 filter looks at, close together."""
    choice = b"\xE8\xE9\xE8\xE9\x00\xFF\x00\xFF\x01\xFE\x10\x90"
    words = random_words(1)
    text = bytes(choice[(next(words) >> 16) % len(choice)] for _ in range(1024))
    # And calls of a few functions, as code has them.
    while len(text) < 3072:
        target = 0x100 * (1 + (next(words) >> 16) % 6)
        text += b"\x48\x89\xC1\xE8" + struct.pack("<i", target - (len(text) + 8)) + b"\x85\xC0"
    text = text[:3072]
    image = bytearray(0x400)
    image[:2] = b"MZ"
    struct.pack_into("<I", image, 0x3C, 0x80)
    image[0x80:0x84] = b"PE\0\0"
    struct.pack_into("<HHIIIHH", image, 0x84, coff_machine, 1, 0x6B27996E, 0, 0, 240, 0x22)
    struct.pack_into("<H", image, 0x98, 0x20B)
    struct.pack_into("<8sIIIIIIHHI", image, 0x98 + 240, b".text", len(text), 0x1000, len(text), 0x400, 0, 0, 0, 0, 0x60000020)
    return bytes(image) + text


def test_vectors(folder):
    x64, arm64 = small_kernel(X86_64), small_kernel(0xAA64)
    for name, data in {
        "kernel-x64.bin": x64,
        "kernel-x64.section": pack(x64),
        "kernel-arm64.bin": arm64,
        "kernel-arm64.section": pack(arm64),
        "sample-100000.section": section(sample(100000), False),
        "sample-5000-lc0-lp4-pb4.section": section(sample(5000), False, lc=0, lp=4, pb=4),
        "sample-5000-lc4-lp0-pb0.section": section(sample(5000), False, lc=4, lp=0, pb=0),
        "zeros-200000.section": section(bytes(200000), False),
        "empty.section": section(b"", False),
    }.items():
        with open(os.path.join(folder, name), "wb") as out:
            out.write(data)


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__.split("\n\n")[1])
    if sys.argv[1] == "--test-vectors":
        return test_vectors(sys.argv[2])
    with open(sys.argv[1], "rb") as kernel:
        packed = pack(kernel.read())
    with open(sys.argv[2], "wb") as out:
        out.write(packed)


if __name__ == "__main__":
    main()
