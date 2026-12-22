"""A move along a slanted freedom vector on Windows (#1204): how the
interpreter divides a distance measured along the projection vector by
the product of the two vectors to get a point's x and y.

Glyphs of the same kind as `tthint966.py`'s (its font, its read-out by
GetGlyphOutlineW(GGO_NATIVE), its line format), each moving many points
of one glyph by MSIRP from point 0 along one pair of vectors: freedom
vectors set exactly by SFVFS and normalised from a line by SFVTL,
projection vectors along x, along y and slanted, moves of every size
from -16 to 16 and those whose exact x or y ends in a half (or just
either side of one); at 32 and at 20 pixels per em. Then the same moves
by SCFS, ALIGNRP, MDRP, MIRP and MIAP, and SHP, SHC, SHZ and IP after a
slanted move, for the rule to be seen shared.

    python tthint1204.py OUT.txt    on Windows: the probes and GGO's points
    python tthint1204.py --list     the probes only
"""
import random

import tthint966 as t

asm = t.asm

# Exact 2.14 freedom vectors (SFVFS) and lines (SFVTL from point 0 to 1).
EXACT = [(11585, 11585), (14189, 8192), (8192, 14189), (6270, 15137), (15137, 6270), (-11585, 11585), (13573, -9170), (-4433, -15772)]
LINES = [(5, 4), (7, 3), (1, 3), (-2, 5), (3, -7), (100, 37)]
# Projection vectors: (name, code).
PROJECTIONS = [("y", asm("SPVTCA_Y")), ("x", asm("SPVTCA_X")), ("s", asm([8192, 14189], "SPVFS")), ("t", asm([15137, -6270], "SPVFS"))]
PVEC = {"y": (0, 16384), "x": (16384, 0), "s": (8192, 14189), "t": (15137, -6270)}


def mul14(a, b):
    return (a * b + 0x2000) >> 14


def dot14(a, b):
    return mul14(a[0], b[0]) + mul14(a[1], b[1])


def unit(x, y):
    length = (x * x + y * y) ** 0.5
    r = lambda v: int(v / length * 16384 + (0.5 if v >= 0 else -0.5))
    return (r(x), r(y))


def moves(free, proj):
    """The moves to make: -16 to 16 and, for x and y, those up to 400
    whose exact quotient ends nearest a half from each side."""
    fdp = dot14(proj, free)
    out = list(range(-16, 17))
    if abs(fdp) < 0x400:
        return out
    for f in free:
        if f == 0:
            continue
        found = {}
        for m in range(-400, 401):
            # The fraction of m f / fdp, in units of 1/(2 |fdp|), from a half.
            n = 2 * m * f
            r = n % (2 * abs(fdp))
            off = r - abs(fdp)
            key = (m < 0, (off > 0) - (off < 0))
            if key not in found or abs(off) < abs(found[key][1]):
                found[key] = (m, off)
        out += [m for m, _ in found.values()]
    return sorted(set(out))


def column(count):
    """Points to move: away from point 0 and each other."""
    return [(900 + 23 * i, -900 + 41 * i) for i in range(count)]


def build():
    rng = random.Random(1204)
    frees = [(f"e{k}", asm(list(v), "SFVFS"), v) for k, v in enumerate(EXACT)]
    frees += [(f"l{k}", asm([1, 0], "SFVTL0"), unit(*v)) for k, v in enumerate(LINES)]
    lines = dict((f"l{k}", v) for k, v in enumerate(LINES))
    for ppem in (32, 20):
        for pname, pcode in PROJECTIONS:
            proj = PVEC[pname]
            for fname, fcode, free in frees:
                line = lines.get(fname, (300, 200))
                ms = moves(free, proj)
                pts = [(0, 0), line] + column(len(ms))
                code = pcode + fcode
                for i, m in enumerate(ms):
                    # MSIRP's distance: the move plus the point's projection
                    # now (as OTW takes it; only the choice of moves rests on
                    # it). At 20 pixels the points are scaled first.
                    x, y = pts[2 + i]
                    if ppem != 32:
                        x, y = (x * ppem * 64 + 1024) // 2048, (y * ppem * 64 + 1024) // 2048
                    code += asm([0], "SRP0", [2 + i, m + dot14((x, y), proj)], "MSIRP0")
                t.probe(f"M{ppem}{pname}{fname}", ppem, pts, code)
    # The same rule through other instructions, random points.
    others = [
        lambda: asm([0], "SRP0", [2], "MDRP_00"),
        lambda: asm([0], "SRP0", [2, rng.randrange(len(t.CVT))], "MIRP_00"),
        lambda: asm([2, rng.randrange(len(t.CVT))], "MIAP0"),
        lambda: asm([0], "SRP0", [2], "ALIGNRP"),
        lambda: asm([2, rng.randint(-700, 700)], "SCFS"),
        lambda: asm([0], "SRP0", [2, rng.randint(-300, 300)], "MSIRP0", [2], "SRP2", [3], "SHP0"),
        lambda: asm([0], "SRP0", [2, rng.randint(-300, 300)], "MSIRP0", [2], "SRP2", [0], "SHC0"),
        lambda: asm([0], "SRP0", [3], "SRP1", [2, rng.randint(-300, 300)], "MSIRP0", [3], "SRP2", [4], "IP"),
    ]
    for i in range(240):
        pname, pcode = PROJECTIONS[i % 4]
        fname, fcode, _ = frees[(i // 4) % len(frees)]
        line = lines.get(fname, (300, 200))
        pts = [(0, 0), line] + [(rng.randint(-700, 700), rng.randint(-700, 700)) for _ in range(3)]
        # A reference point moved first along y, as fonts do.
        pre = asm("SVTCA_Y", [0, rng.randint(-40, 40)], "SHPIX") if i % 3 == 0 else b""
        t.probe(f"O{i}", 32 if i % 2 else 20, pts, pre + pcode + fcode + others[(i // 2) % len(others)]())


t.build = build

if __name__ == "__main__":
    t.main()
