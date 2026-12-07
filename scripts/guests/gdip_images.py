"""GDIP.EXE's test pictures: 16x16, four 8x8 quadrants (red, green / blue,
white), as quad.png (RGBA; the top-left pixel half transparent),
quad.bmp (24-bit, bottom-up) and quad.ppm (for the JPEG), in the folder
given."""
import struct
import sys
import zlib

out = sys.argv[1]
W = H = 16


def color(x, y):
    if y < 8:
        return (255, 0, 0) if x < 8 else (0, 255, 0)
    return (0, 0, 255) if x < 8 else (255, 255, 255)


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


rows = b""
for y in range(H):
    rows += b"\0"
    for x in range(W):
        alpha = 128 if (x, y) == (0, 0) else 255
        rows += bytes(color(x, y)) + bytes([alpha])
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, 6, 0, 0, 0))
png += chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b"")
open(f"{out}/quad.png", "wb").write(png)

stride = (W * 3 + 3) & ~3
pixels = b""
for y in reversed(range(H)):
    row = b"".join(bytes(reversed(color(x, y))) for x in range(W))
    pixels += row + b"\0" * (stride - len(row))
header = struct.pack("<IiiHHIIiiII", 40, W, H, 1, 24, 0, len(pixels), 3780, 3780, 0, 0)
bmp = b"BM" + struct.pack("<IHHI", 14 + 40 + len(pixels), 0, 0, 54) + header + pixels
open(f"{out}/quad.bmp", "wb").write(bmp)

# The same picture opaque, as RGB: what sips makes the JPEG from.
rgb = b"".join(b"\0" + b"".join(bytes(color(x, y)) for x in range(W)) for y in range(H))
open(f"{out}/quad-rgb.png", "wb").write(
    b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, 2, 0, 0, 0))
    + chunk(b"IDAT", zlib.compress(rgb, 9)) + chunk(b"IEND", b""))

ppm = b"P6\n16 16\n255\n" + b"".join(bytes(color(x, y)) for y in range(H) for x in range(W))
open(f"{out}/quad.ppm", "wb").write(ppm)
