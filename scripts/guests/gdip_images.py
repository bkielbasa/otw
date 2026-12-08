"""GDIP.EXE's test pictures: 16x16, four 8x8 quadrants (red, green / blue,
white), as quad.png (RGBA; the top-left pixel half transparent),
quad.bmp (24-bit, bottom-up) and quad.ppm (for the JPEG), quad.gif (two
frames: the picture, then turned half round), quad.tif (two pages: RGB
uncompressed, then the turned picture as PackBits RGBA), quad.emf (GDI
records), quadplus.emf (EMF+ records), textplus.emf (an EMF+ font and
DrawString) and gditext.emf (GDI ExtTextOutW and StretchDIBits), in the
folder given. With `exif` after the folder: exif.jpg, its quad.jpg with
an EXIF block (Make "OTW", Orientation 6)."""
import struct
import sys
import zlib

out = sys.argv[1]
W = H = 16

if sys.argv[2:] == ["exif"]:
    jpeg = open(f"{out}/quad.jpg", "rb").read()
    entries = [(0x010F, 2, 4, b"OTW\0"), (0x0112, 3, 1, struct.pack("<HH", 6, 0))]
    ifd = struct.pack("<H", len(entries))
    for tag, kind, count, value in entries:
        ifd += struct.pack("<HHI", tag, kind, count) + value
    tiff = b"II*\0" + struct.pack("<I", 8) + ifd + struct.pack("<I", 0)
    app1 = b"Exif\0\0" + tiff
    out_jpeg = jpeg[:2] + b"\xff\xe1" + struct.pack(">H", len(app1) + 2) + app1 + jpeg[2:]
    open(f"{out}/exif.jpg", "wb").write(out_jpeg)
    sys.exit(0)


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


# ── GIF: four colours, two frames ──
PALETTE = [(255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 255)]


def turned(x, y):
    return color(W - 1 - x, H - 1 - y)


def lzw(indices, min_size):
    """GIF LZW, codes least significant bit first."""
    clear, end = 1 << min_size, (1 << min_size) + 1
    table = {bytes([i]): i for i in range(clear)}
    size, next_code = min_size + 1, end + 1
    bits = nbits = 0
    data = bytearray()

    def put(code):
        nonlocal bits, nbits
        bits |= code << nbits
        nbits += size
        while nbits >= 8:
            data.append(bits & 0xFF)
            bits >>= 8
            nbits -= 8

    put(clear)
    word = b""
    for i in indices:
        grown = word + bytes([i])
        if grown in table:
            word = grown
            continue
        put(table[word])
        if next_code < 4096:
            table[grown] = next_code
            next_code += 1
            if next_code > (1 << size) and size < 12:
                size += 1
        else:
            put(clear)
            table = {bytes([k]): k for k in range(clear)}
            size, next_code = min_size + 1, end + 1
        word = bytes([i])
    put(table[word])
    put(end)
    if nbits:
        data.append(bits & 0xFF)
    return bytes(data)


def sub_blocks(data):
    return b"".join(bytes([len(data[i:i + 255])]) + data[i:i + 255] for i in range(0, len(data), 255)) + b"\0"


gif = b"GIF89a" + struct.pack("<HHBBB", W, H, 0x81, 0, 0) + b"".join(bytes(c) for c in PALETTE)
gif += b"\x21\xff\x0bNETSCAPE2.0\x03\x01" + struct.pack("<H", 0) + b"\0"
for delay, pick in ((10, color), (20, turned)):
    gif += b"\x21\xf9\x04" + struct.pack("<BHB", 0x04, delay, 0) + b"\0"
    gif += b"\x2c" + struct.pack("<HHHHB", 0, 0, W, H, 0)
    indices = [PALETTE.index(pick(x, y)) for y in range(H) for x in range(W)]
    gif += b"\x02" + sub_blocks(lzw(indices, 2))
gif += b"\x3b"
open(f"{out}/quad.gif", "wb").write(gif)


# ── TIFF: two pages ──
def packbits(row):
    out_bytes = b""
    for i in range(0, len(row), 128):
        piece = row[i:i + 128]
        out_bytes += bytes([len(piece) - 1]) + piece
    return out_bytes


page1 = b"".join(bytes(color(x, y)) for y in range(H) for x in range(W))
page2_rows = []
for y in range(H):
    row = b""
    for x in range(W):
        row += bytes(turned(x, y)) + bytes([128 if (x, y) == (0, 0) else 255])
    page2_rows.append(packbits(row))
page2 = b"".join(page2_rows)


def ifd(entries, at, next_at):
    """A directory at `at`: entries (tag, type, values); values longer
    than four bytes go after it."""
    sizes = {1: 1, 2: 1, 3: 2, 4: 4, 5: 8}
    fmt = {1: "B", 3: "H", 4: "I"}
    head = struct.pack("<H", len(entries))
    extra = b""
    extra_at = at + 2 + 12 * len(entries) + 4
    for tag, kind, values in sorted(entries):
        if kind == 5:
            raw = b"".join(struct.pack("<II", n, d) for n, d in values)
        else:
            raw = b"".join(struct.pack("<" + fmt[kind], v) for v in values)
        count = len(values)
        if len(raw) <= 4:
            head += struct.pack("<HHI", tag, kind, count) + raw.ljust(4, b"\0")
        else:
            head += struct.pack("<HHII", tag, kind, count, extra_at + len(extra))
            extra += raw + (b"\0" if len(raw) % 2 else b"")
    return head + struct.pack("<I", next_at) + extra


data1_at = 8
data2_at = data1_at + len(page1)
ifd1_at = data2_at + len(page2)
ifd1_at += ifd1_at % 2


def page_entries(data_at, size, samples, compression, extra):
    entries = [
        (256, 3, [W]), (257, 3, [H]), (258, 3, [8] * samples), (259, 3, [compression]), (262, 3, [2]),
        (273, 4, [data_at]), (277, 3, [samples]), (278, 3, [H]), (279, 4, [size]),
        (282, 5, [(96, 1)]), (283, 5, [(96, 1)]), (296, 3, [2]),
    ]
    return entries + extra


entries1 = page_entries(data1_at, len(page1), 3, 1, [])
entries2 = page_entries(data2_at, len(page2), 4, 32773, [(338, 3, [2])])
first = ifd(entries1, ifd1_at, 0)
ifd2_at = ifd1_at + len(first)
first = ifd(entries1, ifd1_at, ifd2_at)
second = ifd(entries2, ifd2_at, 0)
tif = b"II*\0" + struct.pack("<I", ifd1_at) + page1 + page2
tif = tif.ljust(ifd1_at, b"\0") + first + second
open(f"{out}/quad.tif", "wb").write(tif)


# ── EMF: the quadrants as GDI records, and as EMF+ records ──
def record(kind, *words, raw=b""):
    body = b"".join(struct.pack("<i" if w < 0 else "<I", w) for w in words) + raw
    return struct.pack("<II", kind, 8 + len(body)) + body


def emf(records):
    """A 16x16-pixel EMF of the records, its reference device 96 DPI."""
    records = records + [record(14, 0, 16, 20)]
    size = 108 + sum(len(r) for r in records)
    frame = round(16 * 2540 / 96) - 1
    header = struct.pack("<II4i4i", 1, 108, 0, 0, 15, 15, 0, 0, frame, frame)
    header += struct.pack("<IIIIHHIII", 0x464D4520, 0x10000, size, len(records) + 1, 1, 0, 0, 0, 0)
    header += struct.pack("<4i", 1920, 1080, 508, 286) + struct.pack("<IIIII", 0, 0, 0, 508000, 285750)
    return header + b"".join(records)


# MM_ANISOTROPIC, a window of 160 to a viewport of 16: every coordinate
# times ten. Null pen; red, green and blue rectangles, a white polygon.
gdi = [record(17, 8), record(9, 160, 160), record(11, 16, 16), record(37, 0x80000008)]
for handle, (rgb, shape) in enumerate([
        ((255, 0, 0), (0, 0, 80, 80)), ((0, 255, 0), (80, 0, 160, 80)), ((0, 0, 255), (0, 80, 80, 160))], 1):
    colorref = rgb[0] | rgb[1] << 8 | rgb[2] << 16
    gdi += [record(39, handle, 0, colorref, 0), record(37, handle), record(43, *shape)]
gdi += [record(39, 4, 0, 0xFFFFFF, 0), record(37, 4)]
points = [(80, 80), (160, 80), (160, 160), (80, 160)]
gdi += [record(86, 0, 0, 0, 0, len(points), raw=b"".join(struct.pack("<hh", x, y) for x, y in points))]
open(f"{out}/quad.emf", "wb").write(emf(gdi))


def plus(kind, flags, data):
    return struct.pack("<HHII", kind, flags, 12 + len(data), len(data)) + data


def comment(payload):
    data = struct.pack("<I", 0x2B464D45) + payload
    data += b"\0" * (-len(data) % 4)
    return record(70, len(data), raw=data)


def rects(*r):
    return struct.pack("<I", len(r)) + b"".join(struct.pack("<4f", *x) for x in r)


blue_brush = struct.pack("<III", 0xDBC01002, 0, 0xFF0000FF)
records = [
    comment(plus(0x4001, 0, struct.pack("<IIII", 0xDBC01002, 1, 96, 96))),
    comment(
        plus(0x4030, 2, struct.pack("<f", 1.0))
        + plus(0x4009, 0, struct.pack("<I", 0xFFFFFFFF))
        + plus(0x400A, 0x8000, struct.pack("<I", 0xFFFF0000) + rects((0, 0, 8, 8)))
        + plus(0x402A, 0, struct.pack("<6f", 1, 0, 0, 1, 8, 0))
        + plus(0x400A, 0x8000, struct.pack("<I", 0xFF00FF00) + rects((0, 0, 8, 8)))
        + plus(0x402B, 0, b"")
        + plus(0x4008, 0x0100, blue_brush)
        + plus(0x400A, 0, struct.pack("<I", 0) + rects((0, 8, 8, 8)))
        + plus(0x4002, 0, b"")),
]
open(f"{out}/quadplus.emf", "wb").write(emf(records))


# ── Text and bitmaps: EMF+ font and DrawString records; GDI ExtTextOutW
# and StretchDIBits records ──
def utf16(text):
    return text.encode("utf-16-le")


arial = struct.pack("<IfIIII", 0xDBC01002, 12.0, 2, 0, 0, 5) + utf16("Arial") + b"\0\0"
draw = struct.pack("<III4f", 0xFF000000, 0xFFFFFFFF, 2, 0, 0, 16, 16) + utf16("II")
records = [
    comment(plus(0x4001, 0, struct.pack("<IIII", 0xDBC01002, 1, 96, 96))),
    comment(
        plus(0x4030, 2, struct.pack("<f", 1.0))
        + plus(0x4009, 0, struct.pack("<I", 0xFFFFFFFF))
        + plus(0x4008, 0x0600, arial)
        + plus(0x401C, 0x8000, draw)
        + plus(0x4002, 0, b"")),
]
open(f"{out}/textplus.emf", "wb").write(emf(records))

# A 12-pixel Arial, black on a transparent background: "II" at (1, 1);
# then a 2x2 bottom-up DIB (blue row, red row) stretched over the right
# half.
logfont = struct.pack("<iiiiiBBBBBBBB", -12, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 0, 0) + utf16("Arial").ljust(64, b"\0")
text = struct.pack("<4iIff2iIII4iI", 0, 0, 8, 16, 1, 1.0, 1.0, 1, 1, 2, 76, 0, 0, 0, 8, 16, 0) + utf16("II")
bmi = struct.pack("<IiiHHIIiiII", 40, 2, 2, 1, 24, 0, 0, 0, 0, 0, 0)
bits = bytes([255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 255, 0, 0, 255, 0, 0])
dib = struct.pack("<4i14i", 8, 0, 15, 15, 8, 0, 0, 0, 2, 2, 80, 40, 120, len(bits), 0, 0xCC0020, 8, 16) + bmi + bits
gdi = [record(18, 1), record(24, 0), record(82, 1, raw=logfont), record(37, 1), record(84, raw=text), record(81, raw=dib)]
open(f"{out}/gditext.emf", "wb").write(emf(gdi))
