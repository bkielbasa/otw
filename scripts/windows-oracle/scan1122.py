"""Which side of a curve a pixel's centre is taken to be on when the
curve passes through it or a hair from it (#1122; scan1033.py's `q-` and
`h-` probes left it open): made-up glyphs, measured as ttscan1033.py
measures its own (its fonts, its output format).

    python scan1122.py OUT.txt [ROUND]

Every curve here has its height linear along it (the control point's y
is the middle of its ends'), so it is at the centre's row at a known
t = n / d, and passes the centre (160, 96) there or a known distance
from it.

Round 1:

`e-D-N-K-A-B-side`: exactly through the centre at t = N / D, for many D
(powers of two and others), the curve D * K high, its x
x0 + (B t + D A t^2). `r`: as made; `b`: turned a quarter (the centre a
column's); `l`: mirrored (the curve runs the other way along itself).

`w-AX-BX-N-J-side`: as scan1033.py's `h-` (254 high, the centre at
t = N / 254, the curve J / 64516 of a 64th from it), but J up to half a
64th either side: how far from a centre the rasteriser's error reaches.

Round 2: `z-I-X-Y`: curves of any shape that rise or fall all the way,
16 to 2047 units long, a centre 0.0003 to 0.03 of a 64th from each.

Round 3: `g-I-X-Y`: the same kind, 64 to 2047 units long, each exactly
through a centre.

What they showed (Windows 10.0.26100): a curve shorter than 128 units
both ways is followed exactly and a centre on it is outside its bend. A
longer one is taken up to about 8192 of q = u^2 - r v further out (u,
v: the point crossed with the curve's bend and lead, r: those two
crossed), never further in, and exactly where its numbers are round in
binary (r a multiple of 32 is the best single sign of that); from 512
units the error goes both ways and grows. Turning and mirroring the
glyph changes nothing; running the curve the other way does. Not the
arithmetic: q, its terms or t = u / r shifted or rounded in any one
way, forward differences with shortened terms, or the curve halved on
any grid down to a 4096th of a unit.
"""
import random
import sys

import ttscan1033 as base
from ttscan1033 import FRAME, flipped, mirrored, probe, turned

SIDES = {"r": lambda c: c, "l": mirrored, "t": turned, "b": lambda c: flipped(turned(c))}


def glyph(x0, y0, bx, ax, height):
    """The shape left of the curve from (x0, y0) down to
    (x0 + bx + ax, y0 - height), its control point at half its height."""
    assert bx % 2 == 0 and height % 2 == 0
    return [[(0, y0), (x0, y0), (x0 + bx // 2, y0 - height // 2, False), (x0 + bx + ax, y0 - height), (0, y0 - height)]]


def fits(x0, bx, ax):
    """One way along x (the direction at both ends agrees), inside the
    frame, clear of the shape's left edge."""
    return bx != 0 and bx + 2 * ax != 0 and (bx > 0) == (bx + 2 * ax > 0) and 20 < x0 < 330 and 20 < x0 + bx + ax < 330


def exact(rng):
    """`e-`: through the centre at t = n / d. x(t) - x0 = bx t + ax t^2
    is whole there when ax = d a and bx = d b - a n."""
    for d in (3, 5, 6, 7, 9, 10, 11, 12, 13, 14, 15, 16, 17, 20, 24, 32, 48, 64):
        ns = [n for n in range(1, d) if d < 16 or n % 2 == 1 or d % 2 == 1]
        rng.shuffle(ns)
        for n in sorted(ns[:7]):
            made = 0
            ks = [k for k in range(1, 200) if 40 <= d * k <= 330 and d * k % 2 == 0]
            rng.shuffle(ks)
            for k in ks:
                height = d * k
                y0 = 96 + n * k
                if not (y0 <= 330 and y0 - height >= -130):
                    continue
                choices = []
                for a in range(-(120 // d), 120 // d + 1):
                    if a == 0:
                        continue
                    for b in range(-300 // d - 1, 300 // d + 2):
                        ax, bx = d * a, d * b - a * n
                        if bx % 2:
                            continue
                        x0 = 160 - (bx * n * d + ax * n * n) // (d * d)
                        if fits(x0, bx, ax):
                            choices.append((a, b, ax, bx, x0))
                rng.shuffle(choices)
                for a, b, ax, bx, x0 in choices[:3]:
                    shape = glyph(x0, y0, bx, ax, height)
                    for side in ("r", "b", "l"):
                        probe(f"e-{d}-{n}-{k}-{a}-{b}-{side}", None, SIDES[side](shape) + FRAME, grays=())
                made += 1
                if made == 3:
                    break


def wide(rng):
    """`w-`: scan1033.py's hairs, wider: one curve for each band of J
    (21 up to half a 64th, each band a fifth wider than the one before),
    each sign of J, each way of bending, each quarter of the curve."""
    bands = [21]
    while bands[-1] < 32258:
        bands.append(min(32258, bands[-1] * 6 // 5 + 1))
    found = {}
    tries = [(n, ax, bx) for n in range(24, 232) for ax in list(range(-120, -9)) + list(range(10, 121)) for bx in range(-300, 302, 2)]
    rng.shuffle(tries)
    for n, ax, bx in tries:
        if bx == 0 or (bx > 0) != (bx + 2 * ax > 0) or bx + 2 * ax == 0:
            continue
        value = bx * n * 254 + ax * n * n
        whole = (value + 32258) // 64516
        j = value - whole * 64516
        x0 = 160 - whole
        if abs(j) < 21 or not fits(x0, bx, ax):
            continue
        band = max(i for i, low in enumerate(bands) if low <= abs(j))
        key = (ax > 0, n * 4 // 254, band, j > 0)
        if key not in found:
            found[key] = (n, ax, x0, bx, j)
    for _, (n, ax, x0, bx, j) in sorted(found.items()):
        shape = glyph(x0, 96 + n, bx, ax, 254)
        for side in ("r", "l"):
            probe(f"w-{ax}-{bx}-{n}-{j}-{side}", None, SIDES[side](shape) + FRAME, grays=())


def round1():
    rng = random.Random(1122)
    exact(rng)
    wide(rng)


def place(rng, tag, control, end, at, framed, room):
    """The probe `tag-X-Y` of the curve from (0, 0) by `control` to
    `end`, with the point `at` of its box on a pixel's centre (X, Y; `m`:
    minus): mirrored either way, run either way along itself, the ink on
    either side (the curve and a corner of its box)."""
    (x2, y2), (x3, y3), (x, y) = control, end, at
    sx, sy = rng.choice((1, -1)), rng.choice((1, -1))
    low_x = (-100 if sx > 0 else 420) if framed else (0 if sx > 0 else room)
    low_y = (-100 if sy > 0 else 420) if framed else (0 if sy > 0 else room)
    # The start nearest those that puts `at` on a centre.
    a = (low_x + (32 - low_x - sx * x) % 64, low_y + (32 - low_y - sy * y) % 64)
    c = (a[0] + sx * x2, a[1] + sy * y2)
    b = (a[0] + sx * x3, a[1] + sy * y3)
    centre = (a[0] + sx * x, a[1] + sy * y)
    assert (centre[0] - 32) % 64 == 0 and (centre[1] - 32) % 64 == 0
    corner = rng.choice(((a[0], b[1]), (b[0], a[1])))
    contour = [a, (c[0], c[1], False), b, corner]
    area = sum(contour[i][0] * contour[(i + 1) % 4][1] - contour[(i + 1) % 4][0] * contour[i][1] for i in range(4))
    if area > 0:
        contour = contour[::-1]
    name = lambda v: f"m{-v}" if v < 0 else str(v)
    probe(f"{tag}-{name(centre[0])}-{name(centre[1])}", None, [contour] + (FRAME if framed else []), grays=())


def through(rng):
    """`g-I-X-Y`: any curve that goes one way along x and along y,
    exactly through a pixel's centre at t = n / d: both of its
    coordinates are whole there when the bend is d a and the lead
    d b - a n. 64 to 2047 64ths long."""
    made = 0
    for low, high, count in ((64, 128, 200), (128, 256, 1200), (256, 512, 800), (512, 1024, 400), (1024, 2048, 200)):
        got, seen = 0, set()
        while got < count:
            d = rng.choice((2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 16, 20, 24, 32))
            n = rng.randrange(1, d)
            coords = []
            for _ in range(2):
                a = rng.randrange(-(high // d), high // d + 1) * rng.choice((1, 1, 2, 4))
                b = rng.randrange(0, 2 * high // d + 2)
                bend, lead = d * a, d * b - a * n
                coords.append((bend, lead))
            (ax, bx), (ay, by) = coords
            if bx % 2 or by % 2 or bx < 0 or by < 0:
                continue
            x2, y2, x3, y3 = bx // 2, by // 2, ax + bx, ay + by
            if not (0 <= x2 <= x3 and 0 <= y2 <= y3 and low <= max(x3, y3) < high and min(x3, y3) >= 8):
                continue
            if x2 * y3 - y2 * x3 == 0:
                continue
            x, y = (bx * n * d + ax * n * n) // (d * d), (by * n * d + ay * n * n) // (d * d)
            if not (0 < x < x3 and 0 < y < y3) or (x2, y2, x3, y3, x, y) in seen:
                continue
            seen.add((x2, y2, x3, y3, x, y))
            place(rng, f"g-{made}", (x2, y2), (x3, y3), (x, y), high <= 512, high)
            made += 1
            got += 1


def near(rng):
    """`z-I-X-Y`: any curve that goes one way along x and along y (its
    control point anywhere in its box), 16 to 2047 64ths long, with a
    pixel's centre (X, Y; `m`: minus) 0.0003 to 0.03 of a 64th from it either
    side, the distances spread evenly by their logarithm. The shape is
    the curve and the corner of its box on either side of it; the longer
    ones have no frame."""
    made = 0
    for low, high, count in ((16, 128, 300), (128, 256, 1200), (256, 512, 1200), (512, 1024, 600), (1024, 2048, 300)):
        bands = {}
        quota = count // 16 + 1
        got = 0
        while got < count:
            x3, y3 = rng.randrange(8, high), rng.randrange(8, high)
            if max(x3, y3) < low:
                continue
            x2, y2 = rng.randrange(0, x3 + 1), rng.randrange(0, y3 + 1)
            cross = x2 * y3 - y2 * x3
            if cross == 0:
                continue
            ax, ay, bx, by = x3 - 2 * x2, y3 - 2 * y2, 2 * x2, 2 * y2
            r = ax * by - ay * bx
            # A row's centre, t there, and the start's place along x
            # that puts a centre nearest the curve on that row.
            oy = rng.randrange(64)
            y = rng.choice([v for v in range(1, y3) if (v + oy - 32) % 64 == 0] or [0])
            if y == 0:
                continue
            if ay == 0:
                t = y / by
            else:
                t = (-by + (by * by + 4 * ay * y) ** 0.5) / (2 * ay)
            at = bx * t + ax * t * t
            x = round(at)
            ox = (32 - x) % 64
            if not 0 < x < x3:
                continue
            u, v = ay * x - ax * y, by * x - bx * y
            q = u * u - r * v
            slope = abs(2 * ay * u - r * by)
            if q == 0 or slope == 0:
                continue
            distance = abs(q) / slope
            if not 3e-4 <= distance < 0.03:
                continue
            import math
            band = (int(math.log(distance / 3e-4) / math.log(100) * 8), q > 0)
            if bands.get(band, 0) >= quota:
                continue
            bands[band] = bands.get(band, 0) + 1
            # Mirror either way, start anywhere in the pixel, run either
            # way along the curve, ink on either side.
            sx, sy = rng.choice((1, -1)), rng.choice((1, -1))
            framed = high <= 512
            px = rng.randrange(-1, 2) * 64 if framed else 0
            base_x = (-100 if sx > 0 else 420) if framed else (0 if sx > 0 else high)
            base_y = (-100 if sy > 0 else 420) if framed else (0 if sy > 0 else high)
            # The start's place: its offset in the pixel kept.
            a = (base_x // 64 * 64 + (ox if sx > 0 else (64 - ox) % 64) + px, base_y // 64 * 64 + (oy if sy > 0 else (64 - oy) % 64))
            c = (a[0] + sx * x2, a[1] + sy * y2)
            b = (a[0] + sx * x3, a[1] + sy * y3)
            centre = (a[0] + sx * x, a[1] + sy * y)
            assert (centre[0] - 32) % 64 == 0 and (centre[1] - 32) % 64 == 0, (a, centre, ox, oy, sx, sy)
            corner = rng.choice(((a[0], b[1]), (b[0], a[1])))
            contour = [a, (c[0], c[1], False), b, corner]
            area = sum(contour[i][0] * contour[(i + 1) % 4][1] - contour[(i + 1) % 4][0] * contour[i][1] for i in range(4))
            if area > 0:
                contour = contour[::-1]
            name = lambda v: f"m{-v}" if v < 0 else str(v)
            probe(f"z-{made}-{name(centre[0])}-{name(centre[1])}", None, [contour] + (FRAME if framed else []), grays=())
            made += 1
            got += 1


def round2():
    near(random.Random(11222))


def round3():
    through(random.Random(11223))


def font_path(path, font, make=base.font_path):
    """ttscan1033.py's, for a font some probe uses (it cannot make an
    empty one)."""
    return make(path, font) if any(p[1] == font for p in base.PROBES) else []


if __name__ == "__main__":
    # ttscan1033.py's main knows one round: give it the one asked for.
    words = [a for a in sys.argv[1:] if not a.startswith("--")]
    base.round1 = {"1": round1, "2": round2, "3": round3}[words[1] if len(words) > 1 else "1"]
    sys.argv = [sys.argv[0], words[0]] + [a for a in sys.argv[1:] if a.startswith("--")]
    base.font_path = font_path
    base.main()
