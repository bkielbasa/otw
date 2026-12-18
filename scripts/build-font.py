#!/usr/bin/env python3
"""Build OTW's bitmap UI font, binaries/fonts/OTWSANS.FNT.

The 13-, 16- and 20-pixel faces, which stand for MS Sans Serif 8, 10 and
12 (the raster font of Windows 95 dialogs, "MS Shell Dlg" and
DEFAULT_GUI_FONT), are Wine's MS Sans Serif (sserife.fon, its three 96 dpi
strikes), which has the advance widths of Microsoft's: dialog base units
of 6 x 13, 8 x 16 and 9 x 20, as on Windows (#544, #550). The bold ones
are those faces emboldened as GDI does a raster font: each glyph drawn
again a pixel to the right, one pixel wider. A last face, tagged System,
is Wine's System font (vgasys.fon, 16 pixels, base units 8 x 16 as
Windows' at 96 dpi, #545). Every other face is rendered from DejaVu Sans
without anti-aliasing, like Windows 95 raster fonts.

Wine's fonts are LGPL-2.1-or-later (Copyright (C) 2004 Huw D M Davies,
Dmitry Timoshkov; source: fonts/sserife.sfd and fonts/vgasys.sfd of Wine
10.0, built into .fon files by Wine's tools/sfnt2fon); a Wine 10.0
installation has them in /usr/share/wine/fonts (Debian/Ubuntu: wine-common).
See binaries/fonts/LICENSE.Wine.

Output format (little endian):
  b"OTWF", u8 face_count
  per face: u8 bold, u8 cell_height, u8 ascent, u8 family (0: the face for
            any name, 1: System), u8 average width (tmAveCharWidth: a
            .fon strike's dfAvgWidth, one more when emboldened; the
            width of "x" for a DejaVu face)
            then for codes 32..=255: u8 advance, followed by
            cell_height rows of ceil(advance/8) bytes, MSB = leftmost pixel.
"""
import os
import struct
import sys
from PIL import Image, ImageDraw, ImageFont

REGULAR = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
BOLD = "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"
WINE_FONTS = os.environ.get("WINE_FONTS", "/usr/share/wine/fonts")
MS_SANS_SERIF = os.path.join(WINE_FONTS, "sserife.fon")
SYSTEM = os.path.join(WINE_FONTS, "vgasys.fon")
# The cell heights whose faces are Wine's MS Sans Serif 8, 10 and 12.
WINE_CELLS = (13, 16, 20)
FAMILY_ANY, FAMILY_SYSTEM = 0, 1
# Cell heights matching common Win95 logical font sizes at 96 DPI.
HEIGHTS = [11, 13, 16, 20, 24, 32, 40, 52]

# Glyphs FreeType's monochrome rendering breaks, drawn by hand: (font,
# cell, character) -> rows from the top of the cell. DejaVu Sans's hinting
# at 9 pixels per em (the 11-pixel cell) drops the right half of "W": its
# ink ended three columns short of its nine-pixel advance, so "Win+V" read
# "W in+V" in the shell's 12-pixel text (#622). The width stays the
# advance FreeType gives.
OVERRIDES = {
    (REGULAR, 11, "W"): [
        ".........",
        ".........",
        "#...#...#",
        "#...#...#",
        ".#.#.#.#.",
        ".#.#.#.#.",
        ".#.#.#.#.",
        "..#...#..",
        "..#...#..",
        ".........",
        ".........",
    ],
}


def ink_columns(image, width, height, ink):
    """The first and last columns with a pixel of at least `ink`."""
    columns = [x for x in range(width) if any(image.getpixel((x, y)) >= ink for y in range(height))]
    return (columns[0], columns[-1]) if columns else None


def dropped(font, ch, advance, cell, mono):
    """Whether the monochrome rendering lost the glyph's edge: its ink ends
    more than a pixel short of the anti-aliased rendering's (at half
    coverage) on either side."""
    grey = Image.new("L", (advance + 8, cell + 4), 0)
    ImageDraw.Draw(grey).text((0, 0), ch, font=font, fill=255)
    full = ink_columns(grey, advance + 8, cell, 128)
    have = ink_columns(mono, advance + 8, cell, 1)
    if full is None:
        return False
    return have is None or have[0] > full[0] + 1 or have[1] < full[1] - 1


# Windows-1252, the ANSI code page programs get (#695): the euro, quotes,
# dashes and letters in 0x80-0x9F; its five undefined bytes (0x81, 0x8D,
# 0x8F, 0x90, 0x9D) as Latin-1's controls, which draw nothing. OTW's own
# drawn symbols (`unicode::SYMBOLS`) are not in it.
def glyph_char(code):
    try:
        return bytes([code]).decode("cp1252")
    except UnicodeDecodeError:
        return bytes([code]).decode("latin-1")


def face(path, cell, bold):
    # Pick the largest point size whose ascent+descent fits the cell.
    size = cell
    while size > 4:
        font = ImageFont.truetype(path, size)
        ascent, descent = font.getmetrics()
        if ascent + descent <= cell + 1:
            break
        size -= 1
    ascent, descent = font.getmetrics()
    ascent = min(ascent, cell)
    out = bytearray([1 if bold else 0, cell, ascent, 0, max(1, round(font.getlength("x")))])
    for code in range(32, 256):
        ch = glyph_char(code)
        advance = max(1, round(font.getlength(ch)))
        if code == 32:
            advance = max(advance, cell // 4)
        if code == 0xA0:
            advance = max(advance, cell // 4)
        image = Image.new("1", (advance + 8, cell + 4), 0)
        draw = ImageDraw.Draw(image)
        draw.text((0, 0), ch, font=font, fill=1)
        drawn = OVERRIDES.get((path, cell, ch))
        if drawn is not None:
            if len(drawn) != cell or any(len(row) != advance for row in drawn):
                raise SystemExit(f"the hand-drawn {ch!r} of the {cell}-pixel face is not {advance} x {cell}")
            pixel = lambda x, y: drawn[y][x] == "#"
        else:
            if ch.isalnum() and dropped(font, ch, advance, cell, image):
                print(f"warning: the {cell}-pixel {'bold ' if bold else ''}{ch!r} lost an edge; draw it in OVERRIDES", file=sys.stderr)
            pixel = lambda x, y: image.getpixel((x, y))
        stride = (advance + 7) // 8
        out.append(min(advance, 255))
        for y in range(cell):
            row = bytearray(stride)
            for x in range(advance):
                if pixel(x, y):
                    row[x // 8] |= 0x80 >> (x % 8)
            out += row
    return out


def fon_strikes(path):
    """The FNT resources (RT_FONT) of a 16-bit .fon (NE) file."""
    data = open(path, "rb").read()
    ne = struct.unpack_from("<I", data, 0x3C)[0]
    if data[ne:ne + 2] != b"NE":
        raise SystemExit(f"{path}: not an NE font file")
    table = ne + struct.unpack_from("<H", data, ne + 0x24)[0]
    shift = struct.unpack_from("<H", data, table)[0]
    at, strikes = table + 2, []
    while True:
        kind, count = struct.unpack_from("<HH", data, at)
        at += 8
        if kind == 0:
            return strikes
        for _ in range(count):
            offset, length = struct.unpack_from("<HH", data, at)
            at += 12
            if kind == 0x8008:
                strikes.append(data[offset << shift:(offset + length) << shift])


def fon_face(path, cell, bold, family, embolden=False):
    """The strike `cell` pixels high of a .fon file in OTW's face format;
    `embolden` draws it bold as GDI does a raster font."""
    for fnt in fon_strikes(path):
        version = struct.unpack_from("<H", fnt, 0)[0]
        ascent = struct.unpack_from("<H", fnt, 0x4A)[0]
        height = struct.unpack_from("<H", fnt, 0x58)[0]
        average = struct.unpack_from("<H", fnt, 0x5B)[0]
        first, last = fnt[0x5F], fnt[0x60]
        if height == cell:
            break
    else:
        raise SystemExit(f"{path}: no {cell}-pixel strike")
    header, entry = (0x76, 4) if version == 0x200 else (0x94, 6)
    out = bytearray([1 if bold else 0, cell, ascent, family, average + 1 if embolden else average])
    for code in range(32, 256):
        if not first <= code <= last:
            code = first
        at = header + (code - first) * entry
        width = struct.unpack_from("<H", fnt, at)[0]
        bits_at = struct.unpack_from("<H" if version == 0x200 else "<I", fnt, at + 2)[0]
        columns = (width + 7) // 8
        # FNT stores a glyph column of bytes after column; OTW, rows.
        rows = []
        for y in range(cell):
            row = 0
            for column in range(columns):
                row = (row << 8) | fnt[bits_at + column * cell + y]
            rows.append((row, columns * 8))
        advance = width + 1 if embolden else width
        stride = (advance + 7) // 8
        out.append(advance)
        for row, bits in rows:
            # As a number `advance` bits wide, leftmost pixel highest.
            value = row >> (bits - width)
            if embolden:
                value = (value << 1) | value
            out += (value << (stride * 8 - advance)).to_bytes(stride, "big")
    return out


def main():
    target = sys.argv[1] if len(sys.argv) > 1 else "binaries/fonts/OTWSANS.FNT"
    faces = [(path, cell, bold) for bold, path in ((False, REGULAR), (True, BOLD)) for cell in HEIGHTS]
    blob = bytearray(b"OTWF") + bytes([len(faces) + 1])
    for path, cell, bold in faces:
        if cell in WINE_CELLS:
            blob += fon_face(MS_SANS_SERIF, cell, bold, FAMILY_ANY, embolden=bold)
        else:
            blob += face(path, cell, bold)
    blob += fon_face(SYSTEM, 16, True, FAMILY_SYSTEM)
    open(target, "wb").write(blob)
    print(f"{target}: {blob[4]} faces, {len(blob)} bytes")


if __name__ == "__main__":
    main()
