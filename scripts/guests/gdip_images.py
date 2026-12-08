"""GDIP.EXE's test pictures: 16x16, four 8x8 quadrants (red, green / blue,
white), as quad.png (RGBA; the top-left pixel half transparent),
quad.bmp (24-bit, bottom-up) and quad.ppm (for the JPEG), quad.gif (two
frames: the picture, then turned half round), quad.tif (two pages: RGB
uncompressed, then the turned picture as PackBits RGBA), quad.emf (GDI
records), quadplus.emf (EMF+ records), textplus.emf (an EMF+ font and
DrawString), gditext.emf (GDI ExtTextOutW and StretchDIBits),
gdimore.emf (the rest of GDI's records: arcs, round rectangles, regions,
MaskBlt, PlgBlt, TransparentBlt, pattern brushes, mix modes), and
boxfont.ttf with textbox.emf and gdibox.emf (a font of one box-shaped
"I", and an EMF+ DrawString and a GDI ExtTextOutW naming it), in the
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


def emf(records, side=16):
    """A side x side-pixel EMF of the records (16 unless said), its
    reference device 96 DPI."""
    records = records + [record(14, 0, 16, 20)]
    size = 108 + sum(len(r) for r in records)
    frame = round(side * 2540 / 96) - 1
    header = struct.pack("<II4i4i", 1, 108, 0, 0, side - 1, side - 1, 0, 0, frame, frame)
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


# ── The rest of GDI's records (#187): a 64x64 EMF of 16-pixel cells ──
def words(*w):
    return b"".join(struct.pack("<i" if v < 0 else "<I", v) for v in w)


def dib32(w, h, pixels):
    """A top-down 32-bit DIB (BITMAPINFO, bits) of 0xRRGGBB pixels."""
    return struct.pack("<iiiHHIIiiII", 40, w, -h, 1, 32, 0, w * h * 4, 0, 0, 0, 0), b"".join(struct.pack("<I", p) for p in pixels)


def dib1(w, rows):
    """A top-down 1-bit DIB, black and white; a row's bits from the top
    bit of a 32-bit word."""
    bmi = struct.pack("<iiiHHIIiiII", 40, w, -len(rows), 1, 1, 0, 4 * len(rows), 0, 0, 2, 0) + struct.pack("<II", 0, 0xFFFFFF)
    return bmi, b"".join(struct.pack(">I", r) for r in rows)


def with_bitmaps(kind, w, bitmaps):
    """A record of words from offset 8, then bitmaps, each with its
    BITMAPINFO and bits offsets and sizes at its byte offset."""
    w = list(w)
    fixed = 8 + 4 * len(w)
    tail = b""
    for slot, (bmi, bits) in bitmaps:
        i = (slot - 8) // 4
        w[i], w[i + 1] = fixed + len(tail), len(bmi)
        tail += bmi
        w[i + 2], w[i + 3] = fixed + len(tail), len(bits)
        tail += bits
    return record(kind, *w, raw=tail)


def rgn(*rects):
    return [32, 1, len(rects), 16 * len(rects), 0, 0, 0, 0] + [v for r in rects for v in r]


RED, GREEN, BLUE, WHITE = 0x0000FF, 0x00FF00, 0xFF0000, 0xFFFFFF  # COLORREFs
NULL_PEN, NULL_BRUSH, WHITE_BRUSH = 0x80000008, 0x80000005, 0x80000000
more = [
    record(39, 1, 0, RED, 0), record(39, 2, 0, BLUE, 0),
    # A black geometric pen 3 wide.
    record(95, 3, 0, 0, 0, 0, 0x10000, 3, 0, 0, 0, 0),
    record(37, 1), record(37, NULL_PEN),
    # Row 1: a round rectangle, a pie and a chord (the quarter from the
    # right to the top), a clockwise arc (the other three quarters).
    record(44, 0, 0, 16, 16, 8, 8),
    record(47, 16, 0, 32, 16, 32, 8, 24, 0),
    record(46, 32, 0, 48, 16, 48, 8, 40, 0),
    record(37, 3), record(37, NULL_BRUSH), record(57, 2),
    record(45, 48, 0, 64, 16, 64, 8, 56, 0),
    record(57, 1), record(37, NULL_PEN), record(37, 1),
]
# Row 2: regions filled, inverted and framed; MaskBlt; PlgBlt;
# TransparentBlt.
for kind, head, rects in [(71, [1], [(0, 16, 16, 24)]), (73, [], [(0, 16, 8, 24)]), (72, [2, 2, 2], [(0, 24, 16, 32)])]:
    data = rgn(*rects)
    more.append(record(kind, 0, 16, 16, 32, 4 * len(data), *head, *data))
more.append(record(43, 16, 16, 32, 32))
more.append(with_bitmaps(78, [0, 0, 0, 0, 16, 16, 8, 8, 0xAACC0020, 0, 0] + [0] * 6 + [0] * 6 + [0] * 7,
                         [(84, dib32(8, 8, [0x00FF00] * 64)), (112, dib1(8, [0xF0000000] * 8))]))
quad = dib32(2, 2, [0xFF0000, 0x00FF00, 0x0000FF, 0xFFFFFF])
more.append(with_bitmaps(79, [0, 0, 0, 0, 40, 16, 48, 24, 32, 24, 0, 0, 2, 2] + [0] * 6 + [0] * 6 + [0] * 7, [(96, quad)]))
more.append(with_bitmaps(116, [0, 0, 0, 0, 48, 16, 16, 16, GREEN, 0, 0] + [0] * 6 + [0] * 6 + [2, 1],
                         [(84, dib32(2, 1, [0xFF0000, 0x00FF00]))]))
# Row 3: a monochrome pattern (text colour red for 0 bits, background
# blue for 1 bits), a colour pattern, XOR, DSTINVERT.
checker = dib1(8, [0xAA000000, 0x55000000] * 4)
more += [record(24, RED), record(25, BLUE),
         with_bitmaps(93, [4, 0, 0, 0, 0, 0], [(16, checker)]), record(37, 4), record(43, 0, 32, 16, 48),
         with_bitmaps(94, [5, 0, 0, 0, 0, 0], [(16, quad)]), record(37, 5), record(43, 16, 32, 32, 48),
         record(37, 1), record(43, 32, 32, 64, 48),
         record(37, WHITE_BRUSH), record(20, 7), record(43, 32, 32, 40, 48), record(20, 13),
         record(76, 0, 0, 0, 0, 48, 32, 8, 16, 0x00550009, *[0] * 14)]
# Row 4: a pen of black cross hatching on a transparent background;
# PolyDraw (two lines, moved between); AngleArc (the top half); ArcTo,
# then a line on from its end.
more += [record(18, 1), record(95, 6, 0, 0, 0, 0, 0x10000, 6, 2, 0, 4, 0), record(37, 6),
         record(27, 0, 56), record(54, 16, 56), record(37, 3)]
polydraw = words(0, 0, 0, 0, 4, 17, 50, 31, 50, 17, 60, 31, 60) + bytes([6, 2, 6, 2])
more.append(record(56, raw=polydraw))
more += [record(27, 46, 56), record(41, 40, 56, 6, raw=struct.pack("<ff", 0, 180)),
         record(27, 48, 60), record(55, 48, 48, 64, 64, 64, 56, 56, 48), record(54, 48, 48)]
open(f"{out}/gdimore.emf", "wb").write(emf(more, 64))


# ── Fonts the program added (#188) ──
def box_font(family):
    """A TrueType font of one glyph, "I": a box the whole advance wide from
    the baseline to the ascent (1000 units to the em; ascent 800, descent
    200)."""
    be = lambda *v: b"".join(struct.pack(">H", x & 0xFFFF) for x in v)
    head = bytearray(54)
    head[18:20] = be(1000)
    hhea = (be(1, 0, 800, -200, 0)).ljust(34, b"\0") + be(2)
    maxp = be(0, 0x5000, 2)
    os2 = bytearray(96)
    os2[4:8] = be(400, 5)
    os2[62:64] = be(0x40)
    os2[74:78] = be(800, 200)
    glyf = be(1, 0, 0, 1000, 800, 3, 0) + bytes([1] * 4) + be(0, 0, 1000, 0, 0, 800, 0, -800)
    loca = be(0, 0, len(glyf) // 2)
    hmtx = be(500, 0, 1000, 0)
    cmap = be(0, 1, 3, 1, 0, 12) + be(4, 32, 0, 4, 4, 1, 0, 0x49, 0xFFFF, 0, 0x49, 0xFFFF, 1 - 0x49, 1, 0, 0)
    text = family.encode("utf-16-be")
    name = be(0, 1, 18, 3, 1, 0x409, 1, len(text), 0) + text
    tables = [(b"OS/2", bytes(os2)), (b"cmap", cmap), (b"glyf", glyf), (b"head", bytes(head)), (b"hhea", hhea),
              (b"hmtx", hmtx), (b"loca", loca), (b"maxp", maxp), (b"name", name)]
    font = b"\0\1\0\0" + be(len(tables), 0, 0, 0)
    body = b""
    for tag, data in tables:
        font += tag + b"\0" * 4 + struct.pack(">II", 12 + 16 * len(tables) + len(body), len(data))
        body += data + b"\0" * (-len(data) % 4)
    return font + body


open(f"{out}/boxfont.ttf", "wb").write(box_font("OTW Box"))
# DrawString "I" in a 20-pixel "OTW Box", black, at (2, 2); and
# ExtTextOutW "I" there in the same font, top-aligned.
box = struct.pack("<IfIIII", 0xDBC01002, 20.0, 2, 0, 0, 7) + utf16("OTW Box") + b"\0\0"
draw = struct.pack("<III4f", 0xFF000000, 0xFFFFFFFF, 1, 2, 2, 28, 28) + utf16("I") + b"\0\0"
records = [
    comment(plus(0x4001, 0, struct.pack("<IIII", 0xDBC01002, 1, 96, 96))),
    comment(plus(0x4030, 2, struct.pack("<f", 1.0)) + plus(0x4008, 0x0600, box) + plus(0x401C, 0x8000, draw)
            + plus(0x4002, 0, b"")),
]
open(f"{out}/textbox.emf", "wb").write(emf(records, 32))
logfont = struct.pack("<iiiiiBBBBBBBB", -20, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 0, 0) + utf16("OTW Box").ljust(64, b"\0")
text = struct.pack("<4iIff2iIII4iI", 0, 0, 32, 32, 1, 1.0, 1.0, 2, 2, 1, 76, 0, 0, 0, 32, 32, 0) + utf16("I") + b"\0\0"
open(f"{out}/gdibox.emf", "wb").write(emf([record(18, 1), record(82, 1, raw=logfont), record(37, 1), record(84, raw=text)], 32))
