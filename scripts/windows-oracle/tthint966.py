"""The TrueType interpreter's arithmetic on Windows (#966): a font made
here whose glyph programs each measure one thing (a unit vector SPVTL or
SPVFS makes, a projection, a move along a slanted freedom vector, IUP's
and IP's interpolation, MIRP's distances), loaded into GDI, and what
GetGlyphOutlineW(GGO_NATIVE) gives of each glyph: the points as the
program left them.

A program reads its results out by moving points: GPV's components and
GC's and MD's values are put into x coordinates with SCFS (projection
and freedom vectors along x then); a move is seen in the moved point.

    python tthint966.py OUT.txt

builds the font (fontTools), adds it with AddFontResourceExW(FR_PRIVATE)
and prints, in OUT.txt:

    cvt V V ...                  the control values (font units)
    p NAME PPEM X,Y;X,Y;... HEX  a probe: its size, its points (font
                                 units, one contour, all on the curve;
                                 2048 units per em, the origin at x 0)
                                 and its program in hex
    w NAME X,Y X,Y ...           GGO_NATIVE's points of the glyph in
                                 65536ths of a pixel, in contour order

The Rust test (`tthint::windows_tests`) runs the same programs and
compares. Without Windows (`--list`) it prints only the probes.
"""
import array
import random
import sys

UPEM = 2048
CVT = [70, 68, 64, 100, 130, 45, 90, 33, 150, 200, 61, 66, 72, 96, 120, 52]

OPS = {
    "SVTCA_Y": 0x00, "SVTCA_X": 0x01, "SPVTCA_Y": 0x02, "SPVTCA_X": 0x03,
    "SFVTCA_Y": 0x04, "SFVTCA_X": 0x05, "SPVTL0": 0x06, "SPVTL1": 0x07,
    "SFVTL0": 0x08, "SFVTL1": 0x09, "SPVFS": 0x0A, "SFVFS": 0x0B,
    "GPV": 0x0C, "GFV": 0x0D, "SFVTPV": 0x0E, "ISECT": 0x0F,
    "SRP0": 0x10, "SRP1": 0x11, "SRP2": 0x12, "SZP0": 0x13, "SZP1": 0x14,
    "SZP2": 0x15, "SZPS": 0x16, "SLOOP": 0x17, "RTG": 0x18, "RTHG": 0x19,
    "SMD": 0x1A, "SCVTCI": 0x1D, "DUP": 0x20, "POP": 0x21, "SWAP": 0x23,
    "MDAP0": 0x2E, "MDAP1": 0x2F, "IUP_Y": 0x30, "IUP_X": 0x31,
    "SHP0": 0x32, "SHP1": 0x33, "SHPIX": 0x38, "IP": 0x39,
    "MSIRP0": 0x3A, "MSIRP1": 0x3B, "ALIGNRP": 0x3C, "RTDG": 0x3D,
    "MIAP0": 0x3E, "MIAP1": 0x3F, "GC0": 0x46, "GC1": 0x47, "SCFS": 0x48,
    "MD0": 0x49, "MD1": 0x4A, "ROFF": 0x7A, "RUTG": 0x7C, "RDTG": 0x7D,
    "SDPVTL0": 0x86, "SDPVTL1": 0x87, "ROUND0": 0x68, "GETINFO": 0x88,
    "SHC0": 0x34, "SHC1": 0x35, "SHZ0": 0x36, "SHZ1": 0x37, "ALIGNPTS": 0x27,
    "SROUND": 0x76, "S45ROUND": 0x77, "SSWCI": 0x1E, "SSW": 0x1F,
}


def asm(*items):
    """Bytes of a program: names of instructions, lists of values to push
    (as words) and bytes of programs."""
    out = bytearray()
    for item in items:
        if isinstance(item, (list, tuple)):
            values = list(item)
            while values:
                chunk, values = values[:255], values[255:]
                out += bytes([0x41, len(chunk)])
                for v in chunk:
                    out += (v & 0xFFFF).to_bytes(2, "big")
        elif isinstance(item, int):
            out.append(item)
        elif isinstance(item, bytes):
            out += item
        elif item.startswith("MDRP_") or item.startswith("MIRP_"):
            out.append((0xC0 if item[1] == "D" else 0xE0) | int(item[5:], 16))
        else:
            out.append(OPS[item])
    return bytes(out)


def write_x(point):
    """SCFS the value on the stack top into `point`'s x (pv = fv = x)."""
    return asm("SVTCA_X", [point], "SWAP", "SCFS")


PROBES = []


def probe(name, ppem, points, code):
    PROBES.append((name, ppem, points, code))


def outputs(first, count):
    """Points to read values out of: x 0, one above the other."""
    return [(0, 64 * (first + i)) for i in range(count)]


def build():
    rng = random.Random(966)
    # What GETINFO answers each selector bit (with GDI's black and white
    # outline).
    selectors = [1 << k for k in range(14)]
    code = b"".join(asm([s], "GETINFO") for s in selectors)
    for k in reversed(range(len(selectors))):
        code += write_x(k)
    probe("info", 32, outputs(0, len(selectors)), code)
    vectors = [(187, 512), (240, 576), (-512, 187), (576, 240), (3, 4), (1, 1), (64, 0), (0, 64),
               (1, 1000), (1000, 1), (-300, -700), (100, -37), (7, 3), (13, 29), (512, 187),
               (-187, 512), (333, 768), (149, 192), (40, 576), (192, 64)]
    vectors += [(rng.randint(-900, 900), rng.randint(-900, 900)) for _ in range(40)]
    vectors = [v for v in vectors if v != (0, 0)]
    # Unit vectors: SPVTL and SFVTL along and across the line P0..P1,
    # SPVFS and SFVFS of the vector, SDPVTL's projection vector.
    for i, (dx, dy) in enumerate(vectors):
        pts = [(0, 0), (dx, dy)] + outputs(2, 2)
        for op, get in (("SPVTL0", "GPV"), ("SPVTL1", "GPV"), ("SFVTL0", "GFV"), ("SFVTL1", "GFV"), ("SDPVTL1", "GPV")):
            # SPVTL p1 p2: p2 on top; the vector from p2 to p1.
            code = asm([1, 0], op, get) + write_x(3) + write_x(2)
            probe(f"n{i}{op.lower()}", 32, pts, code)
        if abs(dx) < 0x4000 and abs(dy) < 0x4000:
            code = asm([dx, dy], "SPVFS", "GPV") + write_x(3) + write_x(2)
            probe(f"n{i}spvfs", 32, pts, code)
    # Projections: GC of a point and MD between two along a slanted
    # vector, at a size where a font unit is a 64th of a pixel.
    for i in range(80):
        dx, dy = rng.randint(-600, 600), rng.randint(-600, 600)
        if (dx, dy) == (0, 0):
            dx = 5
        a = (rng.randint(-700, 700), rng.randint(-700, 700))
        b = (rng.randint(-700, 700), rng.randint(-700, 700))
        pts = [(0, 0), (dx, dy), a, b] + outputs(4, 6)
        code = asm([1, 0], "SPVTL0" if i % 2 else "SPVTL1", [2], "GC0", [2], "GC1", [2, 3], "MD1", [2, 3], "MD0", "GPV")
        code += write_x(9) + write_x(8) + write_x(7) + write_x(6) + write_x(5) + write_x(4)
        probe(f"g{i}", 32, pts, code)
    # Moves: MSIRP, SHPIX, MDRP and MIRP of a point along a slanted
    # projection vector, the freedom vector along x, along y, along the
    # projection vector or slanted another way.
    frees = [asm("SFVTCA_X"), asm("SFVTCA_Y"), asm("SFVTPV"), asm([5, 4], "SFVTL0")]
    for i in range(160):
        dx, dy = rng.randint(-600, 600), rng.randint(-600, 600)
        if (dx, dy) == (0, 0):
            dy = 9
        p = (rng.randint(-500, 500), rng.randint(-500, 500))
        q = (rng.randint(-500, 500), rng.randint(-500, 500))
        f = (rng.randint(-400, 400), rng.randint(-400, 400))
        if f == (0, 0):
            f = (3, 1)
        free = frees[i % 4]
        kind = (i // 4) % 5
        pts = [(0, 0), (dx, dy), p, q, (0, 0), f]
        if kind == 0:
            code = asm([1, 0], "SPVTL1") + free + asm([0], "SRP0", [2, rng.randint(-200, 200)], "MSIRP0")
        elif kind == 1:
            code = asm([1, 0], "SPVTL1") + free + asm([2, rng.randint(-200, 200)], "SHPIX")
        elif kind == 2:
            code = asm([1, 0], "SPVTL1") + free + asm([0], "SRP0", [2], "MDRP_" + "%02X" % rng.choice([0x00, 0x04, 0x08, 0x0C, 0x0D]))
        elif kind == 3:
            code = asm([1, 0], "SPVTL1") + free + asm([0], "SRP0", [2, rng.randrange(len(CVT))], "MIRP_" + "%02X" % rng.choice([0x00, 0x04, 0x08, 0x0C, 0x0D]))
        else:
            code = asm([1, 0], "SPVTL1") + free + asm([0], "SRP0", [2, 3], "ALIGNRP", [3], "ALIGNRP")
        probe(f"m{i}", 32, pts, code)
    # DejaVu Sans' A at 11 pixels: its left stem's inner points set with
    # MIRP across the stem, the freedom vector along x.
    for i, (top, inner) in enumerate([((187, 512), (134, 192)), ((187, 512), (114, 128)), ((187, 512), (70, 0)),
                                      ((240, 576), (147, 192)), ((240, 576), (90, 0)), ((240, 576), (173, 256))]):
        pts = [(0, 0), top, inner]
        code = asm([1, 0], "SPVTL1", "SFVTCA_X", [0], "SRP0", [2, 0], "MIRP_0D")
        probe(f"a{i}", 32, pts, code)
    # IUP and IP at sizes where a font unit is not a whole 64th.
    for ppem in (11, 13, 16, 9, 20):
        for i in range(12):
            n = rng.randint(5, 12)
            pts = [(rng.randint(-300, 1500), rng.randint(-400, 1600)) for _ in range(n)]
            touched = rng.sample(range(n), rng.randint(1, 3))
            code = b""
            for axis in ("SVTCA_Y", "SVTCA_X"):
                code += asm(axis)
                for t in touched:
                    code += asm([t], "MDAP1", [t, rng.randint(-40, 40)], "SHPIX")
            code += asm("IUP_Y", "IUP_X")
            probe(f"u{ppem}_{i}", ppem, pts, code)
        for i in range(12):
            n = rng.randint(4, 8)
            pts = [(rng.randint(-300, 1500), rng.randint(-400, 1600)) for _ in range(n)]
            code = asm("SVTCA_Y" if i % 2 else "SVTCA_X", [0], "MDAP1", [1], "MDAP1", [1, rng.randint(-50, 50)], "SHPIX",
                       [0], "SRP1", [1], "SRP2", [n - 2], "SLOOP", list(range(2, n)), "IP")
            probe(f"i{ppem}_{i}", ppem, pts, code)
        # MDRP between points at a size where they are not whole 64ths
        # (the distance from the font units, scaled).
        for i in range(8):
            pts = [(rng.randint(-300, 1500), rng.randint(-400, 1600)) for _ in range(3)]
            code = asm([1, 0], "SPVTL0", [0], "SRP0", [2], "MDRP_" + "%02X" % rng.choice([0x00, 0x04, 0x0C]), [2, 1], "MD0", "GPV") + write_x(3) + write_x(4) + write_x(5)
            pts += outputs(5, 3)
            probe(f"d{ppem}_{i}", ppem, pts, code)
    second_round()


def second_round():
    """The second run's probes: SHP, SHC and SHZ after a slanted move,
    halves in each rounding, MD's original distance at a size, the
    twilight zone, ISECT, ALIGNPTS, MIAP and the super roundings."""
    rng = random.Random(9662)
    frees = [asm("SFVTCA_X"), asm("SFVTCA_Y"), asm("SFVTPV"), asm([7, 6], "SFVTL0")]
    shifts = [asm([2], "SRP2", [3], "SHP0"), asm([2], "SRP1", [3], "SHP1"), asm([2], "SRP2", [2], "SLOOP", [3, 4], "SHP0"),
              asm([2], "SRP2", [0], "SHC0"), asm([2], "SRP2", [1], "SHZ0")]
    for i in range(100):
        dx, dy = rng.randint(-600, 600), rng.randint(-600, 600)
        if (dx, dy) == (0, 0):
            dx = 7
        f = (rng.randint(-400, 400), rng.randint(-400, 400))
        if f == (0, 0):
            f = (5, 2)
        pts = [(0, 0), (dx, dy)] + [(rng.randint(-500, 500), rng.randint(-500, 500)) for _ in range(4)] + [(0, 0), f]
        # The reference point moved along y first (as DejaVu Sans' y),
        # then along the slanted projection vector.
        code = asm("SVTCA_Y", [2, rng.randint(-30, 30)], "SHPIX") if i % 3 == 0 else b""
        code += asm([1, 0], "SPVTL1") + frees[i % 4] + asm([0], "SRP0", [2, rng.randint(-200, 200)], "MSIRP0")
        code += shifts[(i // 4) % 5]
        probe(f"s{i}", 32, pts, code)
    # Halves: a projection, the division of a move's x and of its y, a
    # move along the projection vector, SHPIX.
    for k, (vector, coords) in enumerate([((8192, 0), [(1, 0), (-1, 0), (3, 0), (-3, 0)]), ((0, 8192), [(0, 1), (0, -1), (0, 3), (0, -3)]),
                                          ((8192, 8192), [(1, 0), (-1, 0), (0, 1), (0, -1)])]):
        pts = coords + outputs(4, 4)
        code = asm(list(vector), "SPVFS") + b"".join(asm([j], "GC0") for j in range(4))
        for j in reversed(range(4)):
            code += write_x(4 + j)
        probe(f"hp{k}", 32, pts, code)
    # (The moved point starts away from the others: GGO_NATIVE leaves out
    # a point that ends on the contour's first.)
    for k, d in enumerate([8192, -8192, 24576, -24576, 1, -1, 3, -3]):
        pts = [(0, 0), (100, 640), (300, -200), (500, 100)]
        probe(f"hx{k}", 32, pts, asm("SVTCA_Y", [1, 16384], "SFVFS", [0], "SRP0", [2, d - 200 * 2], "MSIRP0"))
        probe(f"hy{k}", 32, pts, asm("SVTCA_X", [16384, 1], "SFVFS", [0], "SRP0", [2, d + 300 * 2], "MSIRP0"))
        probe(f"hv{k}", 32, pts, asm([8192, 0], "SPVFS", "SFVTPV", [0], "SRP0", [2, d + 300], "MSIRP0"))
        probe(f"hs{k}", 32, pts, asm([8192, 8192], "SFVFS", [2, d], "SHPIX"))
        # A move's x and y by a division that ends in a half (the
        # projection 0.5 x, the freedom vector a quarter one way), then SHP
        # by the moved point's displacement.
        for name, free in (("hdx", [2048, 8192]), ("hdy", [8192, 2048])):
            probe(f"{name}{k}", 32, pts, asm([8192, 0], "SPVFS", free, "SFVFS", [0], "SRP0", [2, d % 64 - 32 + 150], "MSIRP0",
                                              [2], "SRP2", [3], "SHP0"))
    # The freedom vector made equal to the projection vector without
    # SFVTPV.
    for i in range(16):
        dx, dy = rng.randint(-600, 600), rng.randint(-600, 600) or 3
        pts = [(0, 0), (dx, dy), (rng.randint(-500, 500), rng.randint(-500, 500))]
        probe(f"q{i}", 32, pts, asm([1, 0], "SPVTL1", [1, 0], "SFVTL1", [0], "SRP0", [2, rng.randint(-200, 200)], "MSIRP0"))
    # MD's and GC's original values after a move, at sizes where a font
    # unit is not a whole 64th.
    for ppem in (11, 13, 16):
        for i in range(8):
            pts = [(rng.randint(-300, 1500), rng.randint(-400, 1600)) for _ in range(3)] + outputs(5, 5)
            code = asm([1, 0], "SPVTL0", [0], "SRP0", [2, 40], "MSIRP0", [2, 0], "MD0", [2, 0], "MD1", [2], "GC0", [2], "GC1", "GPV", "POP")
            code += write_x(7) + write_x(6) + write_x(5) + write_x(4) + write_x(3)
            probe(f"o{ppem}_{i}", ppem, pts, code)
    # The twilight zone: points made by MIAP, MIRP and MSIRP along a
    # slanted vector and glyph points placed from them.
    for i in range(20):
        dx, dy = rng.randint(-600, 600), rng.randint(-600, 600) or 5
        pts = [(0, 0), (dx, dy), (rng.randint(-500, 500), rng.randint(-500, 500)), (rng.randint(-500, 500), rng.randint(-500, 500))]
        cv = rng.randrange(len(CVT))
        code = asm([1, 0], "SPVTL1", "SFVTPV" if i % 2 else "SFVTCA_X", [0], "SZP0", [0, cv], "MIAP0" if i % 4 < 2 else "MIAP1")
        code += asm([0], "SZP1", [1, rng.randrange(len(CVT))], "MIRP_" + rng.choice(["10", "14", "1C"]))
        code += asm([2, rng.randint(-100, 100)], "MSIRP1")
        code += asm([1], "SZP1", [2], "MDRP_" + rng.choice(["00", "04", "0C"]), [3, rng.randrange(len(CVT))], "MIRP_" + rng.choice(["00", "04", "0D"]))
        probe(f"t{i}", 32, pts, code)
    # ISECT and ALIGNPTS.
    for i in range(20):
        pts = [(rng.randint(-600, 600), rng.randint(-600, 600)) for _ in range(5)]
        probe(f"x{i}", 32, pts, asm([4, 0, 1, 2, 3], "ISECT"))
    for i in range(12):
        dx, dy = rng.randint(-600, 600), rng.randint(-600, 600) or 5
        pts = [(0, 0), (dx, dy), (rng.randint(-500, 500), rng.randint(-500, 500)), (rng.randint(-500, 500), rng.randint(-500, 500))]
        probe(f"l{i}", 32, pts, asm([1, 0], "SPVTL1", frees[i % 3], [2, 3], "ALIGNPTS"))
    # MIAP with the cut-in along a slanted vector, at a size.
    for ppem in (11, 16, 32):
        for i in range(8):
            dx, dy = rng.randint(-600, 600), rng.randint(-600, 600) or 5
            pts = [(0, 0), (dx, dy), (rng.randint(-500, 500), rng.randint(-500, 500))]
            probe(f"y{ppem}_{i}", ppem, pts, asm([1, 0], "SPVTL1", frees[i % 3], [2, rng.randrange(len(CVT))], "MIAP1" if i % 2 else "MIAP0"))
    # The super roundings, with MDRP.
    for i in range(30):
        pts = [(0, 0), (rng.randint(-600, 600), rng.randint(-600, 600))]
        code = asm([rng.randrange(256)], "SROUND" if i % 2 else "S45ROUND", [0], "SRP0", [1], "MDRP_" + rng.choice(["04", "0C"]))
        probe(f"r{i}", 32, pts, code)
    fourth_round()


def fourth_round():
    """#1034's probes, each family along one number: the super roundings
    of many distances in one glyph (`R`: S45ROUND, `Q`: the reserved
    period of both), and ISECT of lines whose crossing is known (`X`)."""
    def rounded(name, op, selector, xs):
        # Point 0 at the origin; every other point's distance from it
        # along x, rounded.
        pts = [(0, 0)] + [(x, 0) for x in xs]
        code = asm([selector], op, [0], "SRP0")
        for i in range(len(xs)):
            code += asm([i + 1], "MDRP_04")
        probe(name, 32, pts, code)

    sweep = [7 + 21 * j for j in range(60)] + [-(9 + 47 * j) for j in range(12)]
    for period in range(3):
        for phase in range(4):
            # (Threshold 4: none, a distance goes down to the period.)
            rounded(f"R{period}{phase}", "S45ROUND", period << 6 | phase << 4 | 4, sweep)
    for threshold in range(16):
        rounded(f"Rt{threshold}", "S45ROUND", 0x40 | threshold, list(range(400, 500, 2)))
        rounded(f"Rs{threshold}", "SROUND", 0x40 | threshold, list(range(400, 500, 2)))
    for op in ("S45ROUND", "SROUND"):
        for phase in range(4):
            for threshold in (4, 8, 0):
                rounded(f"Q{op[1]}{phase}{threshold}", op, 0xC0 | phase << 4 | threshold, list(range(-600, 601, 40)) + [1, 2, 3, 5, 9, 17, 33, 65, 129])

    def crossed(name, a0, a1, b0, b1):
        probe(name, 32, [a0, a1, b0, b1, (700, 700)], asm([4, 0, 1, 2, 3], "ISECT"))

    for i, s in enumerate((1, 2, 3, 4, 6, 8, 12, 16, 24, 32)):
        # The same crossing, (64, 32), of lines `s` times as long.
        crossed(f"Xa{i}", (64 - 16 * s, 32), (64 + 16 * s, 32), (64, 32 - 16 * s), (64, 32 + 16 * s))
        crossed(f"Xb{i}", (64 - 16 * s, 32 - 16 * s), (64 + 16 * s, 32 + 16 * s), (64 - 16 * s, 32 + 16 * s), (64 + 16 * s, 32 - 16 * s))
        crossed(f"Xc{i}", (64, 32), (64 + 16 * s, 32 + 8 * s), (64 + 3 * s, 32 - 5 * s), (64 - 6 * s, 32 + 10 * s))
        crossed(f"Xd{i}", (64 - 20 * s, 32 - 10 * s), (64 - 4 * s, 32 - 2 * s), (64 + 9 * s, 32 - 15 * s), (64 + 3 * s, 32 - 5 * s))
        # From the origin, a crossing `s` 64ths along x.
        crossed(f"Xe{i}", (0, 0), (8, 0), (s, -8), (s, 8))
        crossed(f"Xf{i}", (0, 0), (8, 8), (s, 0), (0, s))
    for d in range(1, 13):
        # Nearly parallel: the second line `d` 64ths steeper over 600.
        crossed(f"Xp{d}", (0, 0), (600, 100), (0, 10), (600, 100 + 10 - d))
        crossed(f"Xq{d}", (0, 0), (100, 600), (10, 0), (100 + 10 - d, 600))
        # One line along x, the other with a slope of 1 in `d`.
        crossed(f"Xs{d}", (-300, 0), (300, 0), (0, -37), (37 * d, 37 * 3))
    for i in range(12):
        # A line and the same line: no crossing.
        crossed(f"Xn{i}", (0, 0), (100 + i, 50), (10, 5 + i % 2), (110 + i, 55 + i % 2))
    round_1034b()


def round_1034b():
    """#1034's fifth round: ISECT along one number at a time (`I`), and
    twilight points along other freedom vectors with control values far
    from the points' own distances (`T`)."""
    def crossed(name, a0, a1, b0, b1):
        probe(name, 32, [a0, a1, b0, b1, (700, 700)], asm([4, 0, 1, 2, 3], "ISECT"))

    # The slope of B: A along x, B from (0, -37) to (k, 111), crossing at
    # x = k / 4; with A long and short.
    for k in range(1, 101):
        crossed(f"Ia{k}", (-300, 0), (300, 0), (0, -37), (k, 111))
    for k in range(1, 41):
        crossed(f"Ib{k}", (-30, 0), (30, 0), (0, -37), (k, 111))
    # A's length, B as Xs9.
    for i, length in enumerate((1, 2, 3, 5, 8, 13, 20, 40, 80, 150, 300, 600, 1200, 2400, 5000)):
        crossed(f"Ic{i}", (-length, 0), (length, 0), (0, -37), (333, 111))
    # B's ends on one line, (0, -37) + k (9, 4), crossing at x = 83.25.
    for i, (k0, k1) in enumerate(((0, 1), (0, 2), (0, 4), (0, 9), (0, 10), (0, 37), (1, 2), (5, 6), (9, 10), (-5, 20), (20, -5), (10, 0), (37, 0), (-40, -39))):
        crossed(f"Id{i}", (-300, 0), (300, 0), (9 * k0, -37 + 4 * k0), (9 * k1, -37 + 4 * k1))
    # The same lines moved.
    for i, (tx, ty) in enumerate(((1, 0), (0, 1), (64, 0), (0, 64), (100, 37), (-300, -200), (1000, 0), (0, 1000), (5000, 0), (-5000, 3000))):
        crossed(f"Ie{i}", (-300 + tx, ty), (300 + tx, ty), (tx, -37 + ty), (333 + tx, 111 + ty))
    # Each line's ends the other way round, and the lines swapped.
    for i, k in enumerate((111, 259, 333)):
        a0, a1, b0, b1 = (-300, 0), (300, 0), (0, -37), (k, 111)
        crossed(f"If{i}a", a1, a0, b0, b1)
        crossed(f"If{i}b", a0, a1, b1, b0)
        crossed(f"If{i}c", b0, b1, a0, a1)
    # Far crossings: A 64 long, B across it at x = X, upright and slanted.
    for i, x in enumerate((32, 64, 65, 96, 128, 129, 192, 256, 500, 640, 1000, 2000, 4000, 8000, -64, -500)):
        crossed(f"Ig{i}", (0, 0), (64, 0), (x, -64), (x, 64))
        crossed(f"Ih{i}", (0, 0), (64, 0), (x - 8, -64), (x + 8, 64))
    # Nearly parallel with a short B (as x4): crossing at x = 10 w.
    for i, w in enumerate((5, 10, 20, 41, 60, 100, 200, 400)):
        crossed(f"Ij{i}", (0, 0), (600, 0), (0, 10), (w, 9))
    # x4 itself, then moved, scaled and its ends turned.
    x4 = [(340, -564), (482, 29), (88, 198), (78, 157)]
    for i, (m, tx, ty) in enumerate(((1, 0, 0), (1, 64, 0), (1, 0, 64), (2, 0, 0), (1, -340, 564), (1, 1, 1))):
        crossed(f"Ik{i}", *[(m * x + tx, m * y + ty) for x, y in x4])
    crossed("Ik6", x4[1], x4[0], x4[2], x4[3])
    crossed("Ik7", x4[0], x4[1], x4[3], x4[2])
    crossed("Ik8", x4[2], x4[3], x4[0], x4[1])
    # A diagonal A and an upright B at x = X: y = X / 2.
    for i, x in enumerate(range(1, 70, 7)):
        crossed(f"Il{i}", (0, 0), (512, 256), (x, -200), (x, 400))
    # Random lines crossing near the middle.
    rng = random.Random(10342)
    for i in range(60):
        c = (rng.randint(-200, 200), rng.randint(-200, 200))
        pts = []
        for _ in range(2):
            dx, dy = rng.randint(-400, 400), rng.randint(-400, 400) or 7
            u, v = rng.randint(-100, 0), rng.randint(1, 100)
            pts += [(c[0] + dx * u // 100, c[1] + dy * u // 100), (c[0] + dx * v // 100, c[1] + dy * v // 100)]
        crossed(f"Im{i}", *pts)

    # Twilight points: MIAP, MIRP and MSIRP with the projection vector
    # along a line and the freedom vector along x, y, another line or
    # the projection vector, then glyph points placed from them with
    # MDRP and MIRP whose control values are far from their distances
    # (the cut-in) or near.
    frees = [asm("SFVTCA_X"), asm("SFVTCA_Y"), asm([2, 3], "SFVTL0"), asm("SFVTPV")]
    for i in range(48):
        dx, dy = rng.randint(-600, 600), rng.randint(-600, 600) or 5
        pts = [(0, 0), (dx, dy), (rng.randint(-500, 500), rng.randint(-500, 500)), (rng.randint(-500, 500), rng.randint(-500, 500)),
               (rng.randint(-500, 500), rng.randint(-500, 500))]
        code = asm([1, 0], "SPVTL1" if i % 2 else "SPVTL0") + frees[(i // 2) % 4]
        code += asm([0], "SZP0", [0, rng.randrange(len(CVT))], "MIAP1" if i % 3 else "MIAP0")
        code += asm([0], "SZP1", [1, rng.randrange(len(CVT))], "MIRP_" + rng.choice(["10", "14", "1C", "15"]))
        code += asm([2, rng.randint(-300, 300)], "MSIRP1")
        code += asm([1], "SZP1", [2], "MDRP_" + rng.choice(["00", "04", "0C"]), [3, rng.randrange(len(CVT))], "MIRP_" + rng.choice(["00", "04", "0D", "05"]))
        code += asm([4, rng.randrange(len(CVT))], "MIRP_" + rng.choice(["04", "05", "0C"]))
        probe(f"T{i}", 32, pts, code)
    round_1034c()


def round_1034c():
    """#1034's sixth round: ISECT with one line along an axis and one
    number swept densely (`J`), sixteen crossings to a glyph: five points
    each (A's ends, B's ends, the point put at the crossing)."""
    lines = []

    def crossed(family, a0, a1, b0, b1):
        lines.append((family, a0, a1, b0, b1))

    b333 = ((0, -37), (333, 111))
    # A along x about the origin, its half length swept; B as Xs9.
    for length in range(1, 129):
        crossed("a", (-length, 0), (length, 0), *b333)
    # A from the origin along x, each way.
    for n in list(range(1, 129)) + [-n for n in range(1, 129)]:
        crossed("b", (0, 0), (n, 0), *b333)
    # B's slope swept (Ia went to 100): crossing at x = k / 4.
    for k in range(101, 613):
        crossed("c", (-300, 0), (300, 0), (0, -37), (k, 111))
    # A's half length by B's slope.
    for length in (1, 2, 3, 4, 5, 6, 8, 10, 13, 16, 20, 32, 50, 64, 100, 150, 1000):
        for k in range(8, 600, 16):
            crossed("d", (-length, 0), (length, 0), (0, -37), (k, 111))
    # B with powers of two for its heights (crossing at k / 4), and
    # with the crossing in its middle (k / 2).
    for length in (1, 2, 4, 8, 16, 64, 300):
        for k in range(5, 400, 10):
            crossed("e", (-length, 0), (length, 0), (0, -16), (k, 48))
    for length in (2, 10, 300):
        for k in range(3, 500, 7):
            crossed("f", (-length, 0), (length, 0), (0, -50), (k, 50))
    # The same turned: A along y.
    for length in range(1, 65):
        crossed("g", (0, -length), (0, length), (-37, 0), (111, 333))
    for k in range(101, 613, 4):
        crossed("g", (0, -300), (0, 300), (-37, 0), (111, k))
    # B along x at y = c, A from the origin to (p, q): x = c p / q.
    for q in (1, 2, 3, 5, 7, 8, 16, 31, 32, 64):
        for p in range(1, 65):
            crossed("h", (0, 0), (p, q), (-100, 10), (100, 10))
    for q in (3, 7, 31):
        for p in range(1, 65):
            crossed("h", (0, 0), (p, q), (-100, 100), (100, 100))
    # B along y at x = c, A from the origin to (p, q): y = c q / p.
    for p in (1, 3, 7, 16, 31, 64):
        for q in range(1, 65):
            crossed("i", (0, 0), (p, q), (10, -100), (10, 100))
    # Both slanted: A from the origin to (p, q), B as Xs9.
    steps = (1, 2, 3, 5, 8, 13, 21, 34, 55, 89, 144, 233, 377)
    for p in steps:
        for q in steps:
            crossed("j", (0, 0), (p, q), *b333)
            crossed("j", (0, 0), (p, -q), *b333)
    # B's length along one direction, A short and long.
    for j in range(1, 41):
        crossed("k", (-2, 0), (2, 0), (0, -37), (9 * j, -37 + 4 * j))
        crossed("k", (-300, 0), (300, 0), (0, -30), (7 * j, -30 + 3 * j))
    # Each line's ends the other way round.
    for k in range(101, 613, 8):
        crossed("l", (300, 0), (-300, 0), (0, -37), (k, 111))
        crossed("l", (-300, 0), (300, 0), (k, 111), (0, -37))
    # Random lines, long and short.
    rng = random.Random(10343)
    for i in range(300):
        reach = 300 if i < 200 else 40
        crossed("m", *[(rng.randint(-reach, reach), rng.randint(-reach, reach)) for _ in range(4)])

    crossings("J", lines)
    round_1034d()


def crossings(letter, lines):
    """A glyph for each sixteen crossings of a family."""
    families = []
    for line in lines:
        if line[0] not in families:
            families.append(line[0])
    for family in families:
        mine = [line[1:] for line in lines if line[0] == family]
        for g in range(0, len(mine), 16):
            pts, code = [], b""
            for i, (a0, a1, b0, b1) in enumerate(mine[g:g + 16]):
                pts += [a0, a1, b0, b1, (700 + i, 700)]
                code += asm([5 * i + 4, 5 * i, 5 * i + 1, 5 * i + 2, 5 * i + 3], "ISECT")
            probe(f"{letter}{family}{g // 16}", 32, pts, code)


def round_1034d():
    """#1034's seventh round (`K`): lines the rule read from the sixth
    had not seen, to check it: random ones short, long and far, B at 45
    degrees, nearly parallel, tiny (ties and no crossing), and lines of
    no length."""
    lines = []
    rng = random.Random(10344)

    def point(reach):
        return (rng.randint(-reach, reach), rng.randint(-reach, reach))

    for _ in range(400):
        lines.append(("a", point(600), point(600), point(600), point(600)))
    for _ in range(200):
        lines.append(("b", point(5000), point(5000), point(5000), point(5000)))
    for _ in range(96):
        b0, d = point(300), rng.randint(-300, 300) or 1
        lines.append(("c", point(300), point(300), b0, (b0[0] + d, b0[1] + d * rng.choice((1, -1)))))
    for _ in range(96):
        a0, b0 = point(200), point(200)
        dx, dy, m = rng.randint(-60, 60) or 3, rng.randint(-60, 60) or 3, rng.randint(1, 6)
        lines.append(("d", a0, (a0[0] + dx, a0[1] + dy), b0, (b0[0] + m * dx + rng.randint(-2, 2), b0[1] + m * dy + rng.randint(-2, 2))))
    for _ in range(192):
        lines.append(("e", point(8), point(8), point(8), point(8)))
    for i in range(48):
        a0, a1, b0, b1 = point(100), point(100), point(100), point(100)
        lines.append(("f", a0, a0 if i % 3 != 1 else a1, b0, b0 if i % 3 != 0 else b1))
    # Lines of no length against lines along an axis and slanted ones.
    for i in range(96):
        a0, b0 = point(100), point(100)
        ends = [(0, 0), (rng.randint(-50, 50) or 9, 0), (0, rng.randint(-50, 50) or 9), (rng.randint(-50, 50) or 9, rng.randint(-50, 50) or 9)]
        da, db = ends[i % 4], ends[i // 4 % 4]
        lines.append(("g", a0, (a0[0] + da[0], a0[1] + da[1]), b0, (b0[0] + db[0], b0[1] + db[1])))
    crossings("K", lines)


def font_path(path):
    from fontTools.fontBuilder import FontBuilder
    from fontTools.ttLib import newTable
    from fontTools.ttLib.tables._g_l_y_f import Glyph
    from fontTools.ttLib.tables.ttProgram import Program
    from fontTools.pens.ttGlyphPen import TTGlyphPen

    names = [".notdef"] + [f"g{i}" for i in range(len(PROBES))]
    fb = FontBuilder(UPEM, isTTF=True)
    fb.setupGlyphOrder(names)
    fb.setupCharacterMap({0x41: "g0"})
    glyphs, metrics = {}, {}
    pen = TTGlyphPen(None)
    pen.moveTo((0, 0)); pen.lineTo((0, 100)); pen.lineTo((100, 100)); pen.closePath()
    glyphs[".notdef"] = pen.glyph()
    metrics[".notdef"] = (500, 0)
    for i, (name, ppem, points, code) in enumerate(PROBES):
        pen = TTGlyphPen(None)
        pen.moveTo(points[0])
        for p in points[1:]:
            pen.lineTo(p)
        pen.closePath()
        g = pen.glyph()
        g.program = Program()
        g.program.fromBytecode(code)
        glyphs[f"g{i}"] = g
        x_min = min(p[0] for p in points)
        metrics[f"g{i}"] = (1024, x_min)
    fb.setupGlyf(glyphs)
    fb.setupHorizontalMetrics(metrics)
    fb.setupHorizontalHeader(ascent=1800, descent=-500)
    fb.setupNameTable({"familyName": "OTW Probe 966", "styleName": "Regular", "fullName": "OTW Probe 966", "psName": "OTWProbe966", "version": "Version 1.0", "uniqueFontIdentifier": "OTW Probe 966 1.0"})
    fb.setupOS2(sTypoAscender=1800, sTypoDescender=-500, usWinAscent=1800, usWinDescent=500, fsSelection=0x40, ulCodePageRange1=1, ulUnicodeRange1=1)
    fb.setupPost()
    cvt = newTable("cvt ")
    cvt.values = array.array("h", CVT)
    fb.font["cvt "] = cvt
    for tag in ("fpgm", "prep"):
        table = newTable(tag)
        table.program = Program()
        table.program.fromBytecode(asm([0], "POP"))
        fb.font[tag] = table
    maxp = fb.font["maxp"]
    maxp.maxZones = 2
    maxp.maxTwilightPoints = 16
    maxp.maxStorage = 16
    maxp.maxFunctionDefs = 16
    maxp.maxInstructionDefs = 0
    maxp.maxStackElements = 512
    maxp.maxSizeOfInstructions = max(len(p[3]) for p in PROBES)
    fb.font["head"].flags = 0x000B
    fb.save(path)


def main():
    build()
    head = ["cvt " + " ".join(map(str, CVT))]
    for name, ppem, points, code in PROBES:
        head.append(f"p {name} {ppem} {';'.join(f'{x},{y}' for x, y in points)} {code.hex()}")
    if "--list" in sys.argv:
        print("\n".join(head))
        return
    if "--font" in sys.argv:
        font_path(sys.argv[-1])
        return
    import ctypes
    import os
    import tempfile
    from ctypes import wintypes

    out = open(sys.argv[1], "w")
    out.write("\n".join(head) + "\n")
    path = os.path.join(tempfile.mkdtemp(), "probe966.ttf")
    font_path(path)
    gdi = ctypes.WinDLL("gdi32", use_last_error=True)
    gdi.CreateFontW.restype = wintypes.HANDLE
    gdi.CreateCompatibleDC.restype = wintypes.HANDLE
    gdi.SelectObject.restype = wintypes.HANDLE
    gdi.SelectObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
    gdi.GetGlyphOutlineW.argtypes = [wintypes.HANDLE, wintypes.UINT, wintypes.UINT, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p, ctypes.c_void_p]
    gdi.GetGlyphOutlineW.restype = wintypes.DWORD
    gdi.CreateFontW.argtypes = [ctypes.c_int] * 5 + [wintypes.DWORD] * 8 + [wintypes.LPCWSTR]
    gdi.AddFontResourceExW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, ctypes.c_void_p]
    added = gdi.AddFontResourceExW(path, 0x10, None)
    out.write(f"added {added} {ctypes.get_last_error()}\n")
    if not added:
        # (Is it the font? The same call with a font Windows takes.)
        other = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "fonts", "DejaVuSans.ttf")
        out.write(f"dejavu {gdi.AddFontResourceExW(os.path.abspath(other), 0x10, None)} {ctypes.get_last_error()}\n")
        data = open(path, "rb").read()
        count = wintypes.DWORD()
        gdi.AddFontMemResourceEx.restype = wintypes.HANDLE
        handle = gdi.AddFontMemResourceEx(data, len(data), None, ctypes.byref(count))
        out.write(f"memory {handle} {count.value} {ctypes.get_last_error()}\n")
        if not handle:
            return
    dc = gdi.CreateCompatibleDC(None)

    class GLYPHMETRICS(ctypes.Structure):
        _fields_ = [("bx", wintypes.UINT), ("by", wintypes.UINT), ("ox", wintypes.LONG), ("oy", wintypes.LONG), ("cx", ctypes.c_short), ("cy", ctypes.c_short)]

    identity = (ctypes.c_int32 * 4)(0x10000, 0, 0, 0x10000)
    fonts = {}
    for i, (name, ppem, points, code) in enumerate(PROBES):
        if ppem not in fonts:
            fonts[ppem] = gdi.CreateFontW(-ppem, 0, 0, 0, 400, 0, 0, 0, 1, 4, 0, 3, 0, "OTW Probe 966")
            gdi.SelectObject(dc, fonts[ppem])
            face = ctypes.create_unicode_buffer(64)
            gdi.GetTextFaceW(dc, 64, face)
            out.write(f"face {ppem} {face.value}\n")
        gdi.SelectObject(dc, fonts[ppem])
        gm = GLYPHMETRICS()
        buf = ctypes.create_string_buffer(65536)
        size = gdi.GetGlyphOutlineW(dc, i + 1, 2 | 0x80, ctypes.byref(gm), 65536, buf, identity)
        if size in (0, 0xFFFFFFFF):
            out.write(f"w {name} error {size}\n")
            continue
        raw = buf.raw[:size]
        values = []
        at = 0
        fixed = lambda o: int.from_bytes(raw[o:o + 4], "little", signed=True)
        while at + 24 <= size:
            cb = int.from_bytes(raw[at:at + 4], "little")
            if cb < 16:
                break
            end = at + cb
            values.append((fixed(at + 8), fixed(at + 12)))
            at += 16
            while at + 4 <= end:
                kind = int.from_bytes(raw[at:at + 2], "little")
                count = int.from_bytes(raw[at + 2:at + 4], "little")
                if count == 0:
                    break
                for k in range(count):
                    values.append((fixed(at + 4 + 8 * k), fixed(at + 8 + 8 * k)))
                if kind != 1:
                    values.append("q")
                at += 4 + 8 * count
            at = end
        out.write(f"w {name} " + " ".join(v if isinstance(v, str) else f"{v[0]},{v[1]}" for v in values) + "\n")
    out.close()


if __name__ == "__main__":
    main()
