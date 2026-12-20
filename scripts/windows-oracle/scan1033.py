"""The two glyphs' pixels #1033 left (Carlito's & at 13 pixels, a column
dropout between two curves; one level of Carlito's @ at 16, a part's
centre exactly on a curve a third of the way along it): made-up glyphs,
measured as ttscan1033.py measures its own (its fonts, its output format).

    python scan1033.py OUT.txt

`s-`: the whole 64th the smart dropout rules take a curve's crossing
for. A sliver between a curve and a flat edge passes between two
centres of a column (or of a row: `-t`, the same turned); the flat edge
is at c, c + 1, ...: the pixel the dropout turns on changes where the
curve's crossing plus c passes twice the boundary, which gives the
crossing as the rasteriser takes it. `u`: the curve is the sliver's
upper edge, `l`: its lower edge.

`q-`: a curve through a pixel's centre at t = n / d for other n / d than
the quarters ttscan1033.py has, bulging out and in, on each side, both
directions; and the @'s own curve, as it is with standard smoothing and
moved onto a pixel's centre.

`h-`: a curve a hair from a pixel's centre, up to 20 parts in 64516 of a
64th either side (`hairs`).
"""
import sys

import ttscan1033 as base
from ttscan1033 import FRAME, flipped, mirrored, probe, turned


def sliver(curve, x0, c, upper):
    """The curve `a`, `control`, `b` (a left of b) as the upper or lower
    edge of a shape whose other edge is flat at `c`, with walls a column
    and a bit either side of the column at `x0`."""
    a, control, b = curve
    left, right = x0 - 84, x0 + 84
    assert left < a[0] < x0 < b[0] < right
    edge = [(left, a[1]), a, (control[0], control[1], False), b, (right, b[1])]
    if upper:
        return [[(left, c)] + edge + [(right, c)]]
    return [[(right, c)] + edge[::-1] + [(left, c)]]


def crossing(curve, x0):
    """The curve's y at x0 (the curve goes one way along x)."""
    (ax, ay), (cx, cy), (bx, by) = curve
    bend, lead = ax - 2 * cx + bx, 2 * (cx - ax)
    if bend == 0:
        t = (x0 - ax) / lead
    else:
        root = (lead * lead - 4 * bend * (ax - x0)) ** 0.5
        t = min((r for r in ((-lead + root) / (2 * bend), (-lead - root) / (2 * bend)) if -1e-9 <= r <= 1 + 1e-9), default=None)
    return ay + 2 * (cy - ay) * t + (ay - 2 * cy + by) * t * t


def through(at, t, x0, x2, y0, y2):
    """A control point that puts the curve from (x0, y0) to (x2, y2)
    through `at` at t = n / d, or None."""
    n, d = t
    cx = d * d * at[0] - (d - n) ** 2 * x0 - n * n * x2
    cy = d * d * at[1] - (d - n) ** 2 * y0 - n * n * y2
    if cx % (2 * n * (d - n)) or cy % (2 * n * (d - n)):
        return None
    return cx // (2 * n * (d - n)), cy // (2 * n * (d - n))


def round1033():
    x0 = 352
    # The &'s two curves where they are, then others: a flat start, a
    # flat end, a steep one, a long one, falling ones.
    curves = [
        ("ampi", ((300, 68), (336, 81), (363, 103))),
        ("ampo", ((316, 19), (365, 38), (403, 71))),
        ("flat0", ((280, 70), (340, 70), (420, 110))),
        ("flat1", ((280, 60), (370, 100), (420, 100))),
        ("steep", ((330, 20), (350, 60), (380, 150))),
        ("long", ((270, 60), (352, 120), (434, 90))),
        ("fall", ((290, 110), (330, 100), (410, 50))),
        ("fall2", ((300, 120), (372, 60), (400, 40))),
        ("line", ((300, 60), (350, 85), (400, 110))),
    ]
    for name, curve in curves:
        for dy in range(0, 4):
            for dx in (0, 3) if name.startswith("amp") else (0,):
                moved = tuple((x + dx, y + dy) for x, y in curve)
                y = crossing(moved, x0)
                for upper in (True, False):
                    # The crossing has to be in the half of the gap next
                    # to the flat edge's far side: move the curve by a
                    # row's half where it is not.
                    lift = 0
                    while not (64 < y + lift < 96 if upper else 32 < y + lift < 64):
                        lift += 4 if (y + lift < 64 if upper else y + lift < 32) else -4
                    placed = tuple((x, y + lift) for x, y in moved)
                    at = y + lift
                    first = int(128 - at) - 2
                    for c in range(first, first + 7):
                        if not (32 < c < at - 1 if upper else at + 1 < c < 96):
                            continue
                        tag = f"s-{name}-{dx}-{dy}-{'u' if upper else 'l'}-{lift}-{c}"
                        shape = sliver(placed, x0, c, upper)
                        probe(tag, 4, shape + FRAME)
                        if dx == 0 and dy < 2:
                            probe(tag + "-t", 4, turned(shape) + FRAME)
    # The & itself as ttscan1033.py had it, to tie the two rounds.
    glyphs, _ = base.shipped()
    probe("s-amp", 4, glyphs["carlito-13-0026"])

    # A curve through (160, 96) at t = n / d.
    sides = (("r", lambda c: c), ("l", mirrored), ("t", turned), ("b", lambda c: flipped(turned(c))))
    fractions = [(1, 3), (2, 3), (1, 5), (2, 5), (3, 5), (4, 5), (1, 6), (5, 6), (1, 7), (3, 7), (5, 7), (3, 8), (5, 8), (1, 9), (4, 9), (7, 9), (5, 12), (1, 2), (1, 4)]
    for n, d in fractions:
        # The curve goes one way along x and along y (nothing to cut it
        # at): to the right or to the left on its way down, its control
        # point nearer its right end or its left.
        for bulge, (wx0, wc, wx2) in (("inc-hi", (100, 200, 220)), ("inc-lo", (100, 120, 220)), ("dec-hi", (220, 200, 100)), ("dec-lo", (220, 120, 100))):
            # Whole numbers nearest the wanted ones that put the curve
            # through the centre with its control point between its ends.
            def solve(at, want0, wantc, want2):
                best = None
                for e0 in range(want0 - 40, want0 + 41):
                    for e2 in range(want2 - 40, want2 + 41):
                        value = d * d * at - (d - n) ** 2 * e0 - n * n * e2
                        if value % (2 * n * (d - n)):
                            continue
                        c = value // (2 * n * (d - n))
                        if min(e0, e2) < c < max(e0, e2):
                            score = abs(e0 - want0) + abs(e2 - want2) + 2 * abs(c - wantc)
                            if best is None or score < best[0]:
                                best = (score, e0, c, e2)
                assert best, (n, d, bulge)
                return best[1:]
            ex0, cx, ex2 = solve(160, wx0, wc, wx2)
            ey0, cy, ey2 = solve(96, 96 + 256 * n // d, 96 + 256 * n // d - 128, 96 - 256 * (d - n) // d)
            control = (cx, cy)
            shape = [[(0, ey0), (ex0, ey0), (control[0], control[1], False), (ex2, ey2), (0, ey2)]]
            for side, make in sides:
                probe(f"q-{n}-{d}-{bulge}-{side}", None, make(shape) + FRAME)
                probe(f"q-{n}-{d}-{bulge}-{side}-ccw", None, [c[::-1] for c in make(shape) + FRAME])
    # The @'s curve: as the smoothed scan has it (a quarter the size, so
    # that four times it is the curve), and four times as large moved
    # onto a pixel's centre (224, 96) for the plain scan.
    probe("q-at-4x", 4, [[(307, -21, False), (427, -66, False), (496, -66), (496, -137), (250, -137), (250, 0)]] + FRAME, grays=(4,))
    for k in (-1, 0, 1):
        probe(f"q-at-1x-{k}", None, [[(60 + k, 146), (300, 56, False), (576, 56), (576, -40), (0, -40), (0, 146)]] + FRAME)
        probe(f"q-at-1x-{k}-flip", None, flipped([[(60 + k, 146), (300, 56, False), (576, 56), (576, -40), (0, -40), (0, 146)]]) + FRAME)

    hairs()


def hairs():
    """`h-`: how far from a centre the rasteriser takes a curve to be
    that passes a hair from it. The curve's height is linear along it
    (254 from end to end), so it is at the centre's row at t = n / 254
    exactly, and there its x is the centre's plus j / 64516: which j
    turn the pixel on tells where the rasteriser has the crossing, to a
    64516th of a 64th. Each side, as `q-`."""
    sides = (("r", lambda c: c), ("l", mirrored), ("t", turned), ("b", lambda c: flipped(turned(c))))
    # One curve for each j from -20 to 20 of each kind: bending either
    # way, going either way along x, the centre in each quarter of it.
    found = {}
    for n in range(24, 232):
        for ax in list(range(-120, -9)) + list(range(10, 121)):
            for bx in range(-300, 302, 2):
                # One way along x: the direction at both ends agrees.
                if bx == 0 or (bx > 0) != (bx + 2 * ax > 0) or bx + 2 * ax == 0:
                    continue
                value = bx * n * 254 + ax * n * n
                whole = (value + 32258) // 64516
                j = value - whole * 64516
                x0 = 160 - whole
                key = (ax > 0, bx > 0, n * 4 // 254, j)
                if abs(j) <= 20 and 20 < x0 < 330 and 20 < x0 + bx + ax < 330 and key not in found:
                    found[key] = (n, ax, x0, bx)
    for (_, _, _, j), (n, ax, x0, bx) in sorted(found.items()):
        y0 = 96 + n
        curve = [(0, y0), (x0, y0), (x0 + bx // 2, y0 - 127, False), (x0 + bx + ax, y0 - 254), (0, y0 - 254)]
        for side, make in sides:
            probe(f"h-{ax}-{bx}-{n}-{j}-{side}", None, make([curve]) + FRAME)


if __name__ == "__main__":
    base.round1 = round1033
    base.main()
