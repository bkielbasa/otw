"""Writes a small PE (not meant to run) for the Authenticode tests: headers,
.text and .data sections. Usage: mkpe.py OUT 32|64"""
import struct, sys

out, bits = sys.argv[1], int(sys.argv[2])
plus = bits == 64
file_align, sect_align = 0x200, 0x1000
opt_size = 240 if plus else 224
pe_off = 0x80
headers = pe_off + 4 + 20 + opt_size + 2 * 40
size_headers = (headers + file_align - 1) // file_align * file_align

text = bytes([0xC3]) + b"OTW Authenticode test: .text " * 20
data = b"OTW Authenticode test: .data " * 30
def pad(b):
    return b + bytes((-len(b)) % file_align)
text_raw, data_raw = pad(text), pad(data)

dos = bytearray(0x80)
dos[0:2] = b"MZ"
struct.pack_into("<I", dos, 0x3C, pe_off)
dos[0x40:0x40 + 39] = b"This program cannot be run in DOS mode."

coff = struct.pack("<HHIIIHH", 0x8664 if plus else 0x14C, 2, 0x5F5E1000, 0, 0, opt_size, 0x22 if plus else 0x102)
image_size = sect_align * 3
if plus:
    opt = struct.pack("<HBBIIIII", 0x20B, 14, 0, len(text_raw), len(data_raw), 0, sect_align, sect_align)
    opt += struct.pack("<QII", 0x140000000, sect_align, file_align)
    opt += struct.pack("<HHHHHHI", 6, 0, 0, 0, 6, 0, 0)
    opt += struct.pack("<IIIHH", image_size, size_headers, 0, 3, 0x8160)
    opt += struct.pack("<QQQQII", 0x100000, 0x1000, 0x100000, 0x1000, 0, 16)
else:
    opt = struct.pack("<HBBIIIIII", 0x10B, 14, 0, len(text_raw), len(data_raw), 0, sect_align, sect_align, 2 * sect_align)
    opt += struct.pack("<III", 0x400000, sect_align, file_align)
    opt += struct.pack("<HHHHHHI", 6, 0, 0, 0, 6, 0, 0)
    opt += struct.pack("<IIIHH", image_size, size_headers, 0, 3, 0x8140)
    opt += struct.pack("<IIIIII", 0x100000, 0x1000, 0x100000, 0x1000, 0, 16)
opt += bytes(16 * 8)
assert len(opt) == opt_size, (len(opt), opt_size)

def section(name, vaddr, raw, ptr, flags):
    return struct.pack("<8sIIIIIIHHI", name, len(raw), vaddr, len(raw), ptr, 0, 0, 0, 0, flags)
text_ptr = size_headers
data_ptr = text_ptr + len(text_raw)
sections = section(b".text", sect_align, text_raw, text_ptr, 0x60000020) + section(b".data", 2 * sect_align, data_raw, data_ptr, 0xC0000040)

image = bytes(dos) + b"PE\0\0" + coff + opt + sections
image += bytes(size_headers - len(image))
image += text_raw + data_raw
open(out, "wb").write(image)
print(out, len(image))
