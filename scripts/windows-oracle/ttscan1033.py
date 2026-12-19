"""The scan conversion of Windows' TrueType rasteriser (#1033): fonts made
here whose glyphs each put one question to it (an edge on a pixel's
centre, a curve through one, a thin stroke between two centres, the middle
of two points off the curve, ...), loaded into GDI, and what
GetGlyphOutlineW gives of each glyph: GGO_BITMAP's pixels and
GGO_GRAY2/4/8_BITMAP's levels.

At 32 pixels per em with 2048 units per em a font unit is a 64th of a
pixel, and the glyphs have no instructions that move points, so a glyph's
points are its outline as the scan converter gets it. A glyph's program
only sets the dropout rule: `PUSHW 0x1FF SCANCTRL PUSHB n SCANTYPE` (or
`PUSHB 0 SCANCTRL` for none).

    python ttscan1033.py OUT.txt [ROUND]

builds the fonts (fontTools), adds them with AddFontResourceExW(FR_PRIVATE)
and prints, in OUT.txt:

    p NAME FONT RULE X,Y,ON X,Y,ON ... ; ...   a probe: its font (g: the
                                 rule is set by the glyph's program; 4, 5:
                                 by the font's `prep`, the glyph has no
                                 program; n: a font without any program),
                                 its rule (n: none) and its contours in
                                 64ths of a pixel
    b NAME X,Y,W,H ROWS          GGO_BITMAP in lfQuality 3: gmptGlyphOrigin
                                 and gmBlackBox, the rows in hex
    a4 NAME X,Y,W,H ROWS         GGO_GRAY4_BITMAP in lfQuality 4: a level
                                 0..9, a..g per pixel (a2: GGO_GRAY2_BITMAP,
                                 0..4; a8: GGO_GRAY8_BITMAP, two hex digits)

The Rust test (`ttscan::windows_tests`) scans the same contours and
compares. Without Windows (`--list`) it prints only the probes.
"""
import array
import json
import os
import sys

UPEM = 2048
PPEM = 32
PROBES = []
NAMES = set()


def probe(name, rule, contours, font="g", grays=(4,)):
    """rule: None or SCANTYPE's value; contours: lists of (x, y, on)."""
    assert name not in NAMES, name
    NAMES.add(name)
    contours = [[(p[0], p[1], p[2] if len(p) > 2 else True) for p in c] for c in contours]
    PROBES.append((name, font, rule, contours, tuple(grays)))


def rect(x0, y0, x1, y1, cw=True):
    points = [(x0, y0), (x0, y1), (x1, y1), (x1, y0)]
    return points if cw else points[::-1]


def turned(contours):
    """x and y swapped, the contours' direction kept."""
    return [[(p[1], p[0]) + tuple(p[2:]) for p in c][::-1] for c in contours]


def mirrored(contours):
    """x negated, the direction kept."""
    return [[(-p[0], p[1]) + tuple(p[2:]) for p in c][::-1] for c in contours]


def flipped(contours):
    """y negated, the direction kept."""
    return [[(p[0], -p[1]) + tuple(p[2:]) for p in c][::-1] for c in contours]


def moved(contours, dx, dy):
    return [[(p[0] + dx, p[1] + dy) + tuple(p[2:]) for p in c] for c in contours]


# Two small squares far from the probe: the box reaches from pixel -3 to
# pixel 7 both ways, so that a probe's own extent does not decide it.
FRAME = [rect(448, 448, 512, 512), rect(-192, -192, -128, -128)]

def shipped():
    """What the probes take from ttscan1033-data.json: `glyphs`, the
    outlines (in 64ths, as GGO_NATIVE gave them: fontoutline-windows.txt,
    selawik966-windows.txt) of the shipped fonts' glyphs whose pixels were
    not Windows'; `near`, curves (two ends and a control point) that pass
    a pixel's centre closer than a hundredth of a 64th, found by search."""
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ttscan1033-data.json")
    data = json.load(open(path))
    return {name: [[tuple(p) for p in c] for c in contours] for name, contours in data["glyphs"].items()}, data["near"]


def round1():
    rules = [None, 0, 1, 2, 3, 4, 5, 6, 7]
    name = lambda rule: "n" if rule is None else str(rule)
    # S: does a glyph's program set the rule, and what does each do? A
    # stem between two columns' centres (1.69 to 2.31 pixels), 4 rows; an
    # H whose stems are between centres (stubs at the top and bottom).
    stem = [rect(108, 0, 148, 256)]
    h = [[(293, 0), (293, 192), (92, 192), (92, 0), (44, 0), (44, 384), (92, 384), (92, 256), (293, 256), (293, 384), (341, 384), (341, 0)]]
    bar = [rect(0, 108, 256, 148)]
    for rule in rules:
        probe(f"s-stem-{name(rule)}", rule, stem + FRAME)
        probe(f"s-h-{name(rule)}", rule, h + FRAME)
        probe(f"s-bar-{name(rule)}", rule, bar + FRAME)
    for font in ("4", "5", "n"):
        probe(f"s-stem-f{font}", None, stem + FRAME, font=font)
        probe(f"s-h-f{font}", None, h + FRAME, font=font)
        probe(f"s-bar-f{font}", None, bar + FRAME, font=font)
        probe(f"s-stem-alone-f{font}", None, stem, font=font)
    # A: a box whose sides are on, a 64th before and a 64th after pixel
    # centres (0.5 and 2.5 pixels), with and without the frame, clockwise
    # and not.
    for x0 in (31, 32, 33):
        for x1 in (159, 160, 161):
            for y0 in (31, 32, 33):
                for y1 in (159, 160, 161):
                    tag = f"{x0}-{x1}-{y0}-{y1}"
                    for rule in (None, 0):
                        probe(f"a-{tag}-{name(rule)}", rule, [rect(x0, y0, x1, y1)] + FRAME)
                        probe(f"a-{tag}-{name(rule)}-alone", rule, [rect(x0, y0, x1, y1)])
                    probe(f"a-{tag}-ccw", None, [rect(x0, y0, x1, y1, cw=False)] + [c[::-1] for c in FRAME])
    for font in ("n", "4"):
        for x0, x1, y0, y1 in ((32, 160, 32, 160), (32, 160, 31, 161), (31, 161, 32, 160), (33, 159, 32, 160), (32, 160, 33, 159), (32, 96, 32, 96), (32, 32 + 64, 40, 160), (40, 160, 32, 96)):
            probe(f"a-{x0}-{x1}-{y0}-{y1}-f{font}", None, [rect(x0, y0, x1, y1)], font=font)
            probe(f"a-{x0}-{x1}-{y0}-{y1}-f{font}-frame", None, [rect(x0, y0, x1, y1)] + FRAME, font=font)
    # T: slanted lines through pixel centres. A parallelogram whose left
    # side goes through (0.5, 0.5), (1.5, 1.5), ... and whose right side
    # through (3.5, 0.5), ...; each moved a 64th either way; mirrored;
    # turned; both directions.
    for dl in (-1, 0, 1):
        for dr in (-1, 0, 1):
            shape = [[(dl, 0), (256 + dl, 256), (448 + dr, 256), (192 + dr, 0)]]
            for tag, made in (("", shape), ("m", mirrored(shape)), ("t", turned(shape)), ("tm", flipped(turned(shape)))):
                probe(f"t-para{tag}-{dl}-{dr}", None, made + FRAME)
                probe(f"t-para{tag}-{dl}-{dr}-ccw", None, [c[::-1] for c in made + FRAME])
    # A slope of 2 and of 1/2: through (0.5, 0.5) and (1.5, 2.5).
    for d in (-1, 0, 1):
        shape = [[(16 + d, 0), (144 + d, 256), (400, 256), (400, 0)]]
        probe(f"t-steep-l-{d}", None, shape + FRAME)
        probe(f"t-steep-r-{d}", None, mirrored(shape) + FRAME)
        probe(f"t-flat-b-{d}", None, turned(shape) + FRAME)
        probe(f"t-flat-t-{d}", None, flipped(turned(shape)) + FRAME)
    # A diamond whose corners are on pixel centres, and moved a 64th.
    for dx in (-1, 0, 1):
        for dy in (-1, 0, 1):
            diamond = [[(32 + dx, 96 + dy), (96 + dx, 160 + dy), (160 + dx, 96 + dy), (96 + dx, 32 + dy)]]
            for rule in (None, 0, 4, 5):
                probe(f"t-diamond-{dx}-{dy}-{name(rule)}", rule, diamond + FRAME)
    # C: a curve through a pixel's centre between its ends. A shape with
    # one curved side: from (x0, 240) by a control point to (x2, -16),
    # through (160, 96) at t = 1/2 (4 * 160 = x0 + 2 cx + x2), then moved
    # by quarters of a 64th (x0 + k). Bulging out and in; the curved side
    # on the right, left, top and bottom; both directions.
    def curved(x0, x2, k, at=(160, 96), t=(1, 2), y0=240, y2=-16):
        # The point at t = n/d is ((d-n)^2 p0 + 2 n (d-n) c + n^2 p2) / d^2.
        n, d = t
        cx = (d * d * at[0] - (d - n) ** 2 * x0 - n * n * x2)
        cy = (d * d * at[1] - (d - n) ** 2 * y0 - n * n * y2)
        assert cx % (2 * n * (d - n)) == 0 and cy % (2 * n * (d - n)) == 0, (x0, x2, t)
        cx //= 2 * n * (d - n)
        cy //= 2 * n * (d - n)
        assert y2 <= cy <= y0
        return [[(0, y0), (x0 + k, y0), (cx, cy, False), (x2, y2), (0, y2)]]
    sides = (("r", lambda c: c), ("l", mirrored), ("t", turned), ("b", lambda c: flipped(turned(c))))
    for bulge, (x0, x2) in (("out", (120, 60)), ("in", (220, 240)), ("sym", (100, 100))):
        for k in (-2, -1, 0, 1, 2):
            shape = curved(x0, x2, k)
            for side, make in sides:
                probe(f"c-{bulge}-{side}-{k}", None, make(shape) + FRAME)
                if k in (-1, 0, 1):
                    probe(f"c-{bulge}-{side}-{k}-ccw", None, [c[::-1] for c in make(shape) + FRAME])
                    probe(f"c-{bulge}-{side}-{k}-r4", 4, make(shape) + FRAME)
    for tag, t, (x0, x2), (y0, y2) in (("q14", (1, 4), (112, 64), (144, -30)), ("q34", (3, 4), (112, 64), (240, 40)), ("q14in", (1, 4), (224, 232), (144, -30)), ("q34in", (3, 4), (220, 240), (240, 40))):
        for k in (-2, -1, 0, 1, 2):
            shape = curved(x0, x2, k, t=t, y0=y0, y2=y2)
            for side, make in sides:
                probe(f"c-{tag}-{side}-{k}", None, make(shape) + FRAME)
    # The same with the centre of a part of a pixel (a sixteenth: standard
    # smoothing's): through (168, 104), 2.625 and 1.625 pixels.
    for bulge, (x0, x2) in (("out", (120, 60)), ("in", (220, 240)), ("sym", (100, 100))):
        for k in (-1, 0, 1):
            shape = curved(x0, x2, k, at=(168, 104))
            for side, make in sides:
                probe(f"c-part-{bulge}-{side}-{k}", None, make(shape) + FRAME)
    # Two curves that meet on a pixel's centre (a point on the curve
    # there), and a 64th before and after.
    for k in (-1, 0, 1):
        shape = [[(0, 240), (120, 240), (150 + k, 170, False), (160 + k, 96), (170 + k, 22, False), (60, -16), (0, -16)]]
        for side, make in sides:
            probe(f"c-joint-{side}-{k}", None, make(shape) + FRAME)
        corner = [[(0, 240), (120, 240), (160 + k, 96), (60, -16), (0, -16)]]
        for side, make in sides:
            probe(f"c-corner-{side}-{k}", None, make(corner) + FRAME)
    # A curve's top on a row's centre: a dome whose highest point is at
    # (96, 160) (+k), and one between two columns' centres (128, 160).
    for k in (-1, 0, 1):
        for at in (96, 128):
            dome = [[(at - 96, 20), (at, 300 + 2 * k, False), (at + 96, 20)]]
            for side, make in sides:
                for rule in (None, 0, 4):
                    probe(f"c-dome{at}-{side}-{k}-{name(rule)}", rule, make(dome) + FRAME)
    # P: curves that pass a pixel's centre closer than a hundredth of a
    # 64th (found by search; the side's distance is in the probe list of
    # the test).
    glyphs, near = shipped()
    for i, (p0, c, p2) in enumerate(near):
        shape = [[(0, 240), tuple(p0), (c[0], c[1], False), tuple(p2), (0, -16)]]
        for side, make in sides:
            probe(f"p-near{i}-{side}", None, make(shape) + FRAME)
    # M: the middle of two points off the curve, where it is half a 64th.
    # The curved side's two control points have their middle at (x, 96)
    # with x = 159.5 (+ k/2): on the right side, a pixel is on only if the
    # middle is taken as 160; and so on for the left side (159.5 again: on
    # unless taken as 160... ) and for y, in each quadrant.
    for k in (-1, 0, 1):
        # x a half: the middle is the curve's point on the row's centre.
        xhalf = [[(0, 240), (100, 240), (170 + k, 180, False), (149, 12, False), (100, -16), (0, -16)]]
        # y a half: the middle's row is 95.5; the curve leans left going
        # down, so that it is left of 160 on the row's centre unless the
        # middle is (160, 96).
        yhalf = [[(0, 240), (100, 240), (149, 180 + k, False), (171, 11, False), (100, -16), (0, -16)]]
        for tag, shape in (("x", xhalf), ("y", yhalf)):
            for quad, make in (("pp", lambda c: c), ("np", mirrored), ("pn", flipped), ("nn", lambda c: mirrored(flipped(c)))):
                probe(f"m-{tag}-{quad}-{k}", None, make(shape) + FRAME)
                probe(f"m-{tag}-{quad}-{k}-t", None, turned(make(shape)) + FRAME)
    # The same far from the origin on the other side (x and y below 0).
    for k in (-1, 0, 1):
        for dx, dy in ((-512, 0), (0, -512), (-512, -512)):
            xhalf = [[(0, 240), (100, 240), (170 + k, 180, False), (149, 12, False), (100, -16), (0, -16)]]
            yhalf = [[(0, 240), (100, 240), (149, 180 + k, False), (171, 11, False), (100, -16), (0, -16)]]
            for tag, shape in (("x", xhalf), ("y", yhalf)):
                probe(f"m-{tag}-far{dx}{dy}-{k}", None, moved(shape, dx, dy) + FRAME + [rect(-640, -640, -576, -576)])
                probe(f"m-{tag}-far{dx}{dy}-{k}-m", None, moved(mirrored(shape), dx, dy) + FRAME + [rect(-640, -640, -576, -576)])
    # For the parts of a pixel (standard smoothing): the middle at 7.5 and
    # 8.5 past a 16th's edge (a part's centre is at 8): 167.5 and 168.5.
    for half in (167, 168):
        xhalf = [[(0, 240), (100, 240), (half + 11, 180, False), (half - 10, 28, False), (100, -16), (0, -16)]]
        for side, make in sides:
            probe(f"m-part-{half}-{side}", None, make(xhalf) + FRAME)
    # A contour of points off the curve alone: an ellipse of four, its
    # implied points on halves.
    for dx in (0, 1):
        for dy in (0, 1):
            ring = [[(31 + dx, 40 + dy, False), (31 + dx, 200, False), (200, 200, False), (200, 40 + dy, False)]]
            probe(f"m-ring-{dx}-{dy}", None, ring + FRAME)
            probe(f"m-ring-{dx}-{dy}-4", 4, ring + FRAME)
    # D: a thin slanted stem between two columns' centres (1.5 and 2.5
    # pixels; their boundary at 128): its left side from (a, 0) to
    # (a + ka, 256), its right side from (b, 0) to (b + kb, 256), so that
    # on the four rows the sides are at a + ka (1 + 2 j) / 8: eighths. The
    # smart rules take the pixel nearer the middle: where is the middle
    # taken to be? The same turned (a bar between two rows).
    for ka in (0, 1, 2, 4):
        for kb in (0, 1, 2, 4):
            for a in (107, 108):
                for b in (147, 148, 149, 150):
                    stem = [[(a, 0), (a + ka, 256), (b + kb, 256), (b, 0)]]
                    tag = f"{ka}-{kb}-{a}-{b}"
                    probe(f"d-row-{tag}", 4, stem + FRAME)
                    probe(f"d-col-{tag}", 4, turned(stem) + FRAME)
                    if a == 107 and b in (148, 149):
                        probe(f"d-row-{tag}-5", 5, stem + FRAME)
                        probe(f"d-col-{tag}-5", 5, turned(stem) + FRAME)
                        probe(f"d-row-{tag}-m", 4, mirrored(stem) + FRAME)
                        probe(f"d-col-{tag}-m", 4, flipped(turned(stem)) + FRAME)
                        probe(f"d-row-{tag}-0", 0, stem + FRAME)
                        probe(f"d-col-{tag}-0", 0, turned(stem) + FRAME)
    # Narrow ones, and ones that touch a centre.
    for a, b in ((96, 97), (96, 159), (97, 160), (96, 160), (97, 159), (127, 128), (128, 129), (127, 129), (126, 129), (127, 130), (120, 135), (120, 136), (120, 137), (121, 136), (100, 155), (100, 156), (100, 157)):
        for rule in (0, 4):
            stem = [rect(a, 0, b, 256)]
            probe(f"d-thin-row-{a}-{b}-{name(rule)}", rule, stem + FRAME)
            probe(f"d-thin-col-{a}-{b}-{name(rule)}", rule, turned(stem) + FRAME)
    # Carlito's & at 13 pixels: Windows turns the lower pixel on where the
    # stroke's middle is in the upper one. Whole; moved; turned; its two
    # curves alone as a sliver; the sliver with lines.
    amp = glyphs["carlito-13-0026"]
    for rule in (4, 0, 5):
        probe(f"e-amp-{name(rule)}", rule, amp)
    for dy in (-2, -1, 1, 2):
        probe(f"e-amp-dy{dy}", 4, moved(amp, 0, dy) + [rect(448, 640, 512, 704), rect(-192, -192, -128, -128)])
    probe("e-amp-framed", 4, amp + [rect(448, 640, 512, 704), rect(-192, -192, -128, -128)])
    probe("e-amp-turned", 4, turned(amp))
    probe("e-amp-mirrored", 4, mirrored(amp))
    probe("e-amp-flipped", 4, flipped(amp))
    for dy in (-3, -2, -1, 0, 1, 2, 3):
        sliver = [[(300, 68 + dy), (336, 81 + dy, False), (363, 103 + dy), (403, 71 + dy), (365, 38 + dy, False), (316, 19 + dy)]]
        probe(f"e-sliver-{dy}", 4, sliver + FRAME)
        probe(f"e-sliver-{dy}-t", 4, turned(sliver) + FRAME)
        lines = [[(300, 68 + dy), (363, 103 + dy), (403, 71 + dy), (316, 19 + dy)]]
        probe(f"e-sliver-lines-{dy}", 4, lines + FRAME)
        probe(f"e-sliver-lines-{dy}-t", 4, turned(lines) + FRAME)
    # The other glyphs whose pixels were not Windows', as they are.
    for key, rule, font in (("carlito-16-003f", 4, "g"), ("selawik-20-005d", 0, "g"), ("selawik-20-005d", None, "n"), ("selawik-12-002a", 0, "g"), ("selawik-12-002a", None, "n"), ("selawik-9-003c", 0, "g"), ("selawik-9-003c", None, "n"), ("selawik-12-0042", None, "n"), ("selawik-12-0042", 0, "g"), ("selawik-12-0042", 4, "g")):
        probe(f"e-{key}-{name(rule)}-f{font}", rule, glyphs[key], font=font)
    for dy in (-1, 1):
        probe(f"e-selawik-20-005d-dy{dy}", None, moved(glyphs["selawik-20-005d"], 0, dy), font="n")
    # O: two and three thin bars, each between two rows' centres, one
    # above the other (rows 0/1, 1/2, 2/3): which rows are on tells the
    # order they are taken in and what "already on" stops. `lo`: the
    # bar's middle is in the lower pixel (y 44..54 past a centre's 32),
    # `hi`: in the upper (74..84). The same turned (stems, columns).
    places = {"lo": (44, 54), "hi": (74, 84)}
    for first in places:
        for second in places:
            bars = [rect(0, places[first][0], 256, places[first][1]), rect(0, 64 + places[second][0], 256, 64 + places[second][1])]
            for rule in (0, 1, 4, 5):
                probe(f"o-col-{first}-{second}-{name(rule)}", rule, bars + FRAME)
                probe(f"o-row-{first}-{second}-{name(rule)}", rule, turned(bars) + FRAME)
            for third in places:
                three = bars + [rect(0, 128 + places[third][0], 256, 128 + places[third][1])]
                for rule in (0, 4):
                    probe(f"o-col-{first}-{second}-{third}-{name(rule)}", rule, three + FRAME)
                    probe(f"o-row-{first}-{second}-{third}-{name(rule)}", rule, turned(three) + FRAME)
    # A bar between two rows where one of the two pixels is on already by
    # another contour (a square over the lower or upper pixel of column 1).
    for where, (y0, y1) in (("under", (0, 64)), ("over", (64, 128))):
        for place in places:
            shape = [rect(0, places[place][0], 256, places[place][1]), rect(64, y0, 128, y1)]
            for rule in (0, 4):
                probe(f"o-on-{where}-{place}-{name(rule)}", rule, shape + FRAME)
                probe(f"o-on-{where}-{place}-{name(rule)}-t", rule, turned(shape) + FRAME)
    # H: an H's bar with its edges on, before and after rows' centres (1.5
    # and 2.5 pixels), made of lines and of flat curves; turned.
    for y0 in (95, 96, 97):
        for y1 in (159, 160, 161):
            h = [[(0, 0), (0, 256), (64, 256), (64, y1), (192, y1), (192, 256), (256, 256), (256, 0), (192, 0), (192, y0), (64, y0), (64, 0)]]
            flat = [[(0, 0), (0, 256), (64, 256), (64, y1), (100, y1, False), (150, y1, False), (192, y1), (192, 256), (256, 256), (256, 0), (192, 0), (192, y0), (150, y0, False), (100, y0, False), (64, y0), (64, 0)]]
            for rule in (None, 4):
                probe(f"h-bar-{y0}-{y1}-{name(rule)}", rule, h + FRAME)
                probe(f"h-bar-{y0}-{y1}-{name(rule)}-t", rule, turned(h) + FRAME)
            probe(f"h-flat-{y0}-{y1}", None, flat + FRAME)
            probe(f"h-flat-{y0}-{y1}-t", None, turned(flat) + FRAME)
    # G: where the parts of a pixel are, for each smoothing: a box whose
    # left side goes from 0 to 64 (the right at 256), and its right side
    # from 192 to 256, bottom and top the same.
    for k in range(0, 65):
        probe(f"g-left-{k}", None, [rect(k, 0, 256, 256)] + FRAME, grays=(2, 4, 8))
        probe(f"g-right-{k}", None, [rect(0, 0, 192 + k, 256)] + FRAME, grays=(2, 4, 8))
        probe(f"g-bottom-{k}", None, [rect(0, k, 256, 256)] + FRAME, grays=(2, 4, 8))
        probe(f"g-top-{k}", None, [rect(0, 0, 256, 192 + k)] + FRAME, grays=(2, 4, 8))
    # A thin stem and a thin bar under smoothing, with and without
    # dropout control.
    for w in (4, 10, 14, 18):
        for x0 in range(100, 117):
            for rule in (None, 0, 4):
                probe(f"g-stem-{w}-{x0}-{name(rule)}", rule, [rect(x0, 0, x0 + w, 256)] + FRAME, grays=(2, 4, 8))
                probe(f"g-bar-{w}-{x0}-{name(rule)}", rule, [rect(0, x0, 256, x0 + w)] + FRAME, grays=(2, 4, 8))


def program(rule):
    if rule is None:
        return bytes([0xB0, 0, 0x85])
    return bytes([0xB8, 0x01, 0xFF, 0x85, 0xB0, rule, 0x8D])


FACES = {"g": "OTW Scan 1033 G", "4": "OTW Scan 1033 R4", "5": "OTW Scan 1033 R5", "n": "OTW Scan 1033 N"}


def font_path(path, font):
    from fontTools.fontBuilder import FontBuilder
    from fontTools.ttLib import newTable
    from fontTools.ttLib.tables._g_l_y_f import Glyph, GlyphCoordinates
    from fontTools.ttLib.tables.ttProgram import Program
    from fontTools.pens.ttGlyphPen import TTGlyphPen

    mine = [(i, p) for i, p in enumerate(PROBES) if p[1] == font]
    names = [".notdef"] + [f"g{i}" for i, _ in mine]
    fb = FontBuilder(UPEM, isTTF=True)
    fb.setupGlyphOrder(names)
    fb.setupCharacterMap({0x41: names[1]})
    glyphs, metrics = {}, {}
    pen = TTGlyphPen(None)
    pen.moveTo((0, 0)); pen.lineTo((0, 100)); pen.lineTo((100, 100)); pen.closePath()
    glyphs[".notdef"] = pen.glyph()
    metrics[".notdef"] = (500, 0)
    longest = 0
    for i, (name, _, rule, contours, _) in mine:
        g = Glyph()
        g.numberOfContours = len(contours)
        points = [p for c in contours for p in c]
        g.coordinates = GlyphCoordinates([(p[0], p[1]) for p in points])
        g.flags = array.array("B", [1 if p[2] else 0 for p in points])
        ends, at = [], 0
        for c in contours:
            at += len(c)
            ends.append(at - 1)
        g.endPtsOfContours = ends
        g.program = Program()
        g.program.fromBytecode(program(rule) if font == "g" else b"")
        longest = max(longest, len(program(rule)))
        glyphs[f"g{i}"] = g
        metrics[f"g{i}"] = (1024, min(p[0] for p in points))
    fb.setupGlyf(glyphs)
    fb.setupHorizontalMetrics(metrics)
    fb.setupHorizontalHeader(ascent=1800, descent=-800)
    face = FACES[font]
    fb.setupNameTable({"familyName": face, "styleName": "Regular", "fullName": face, "psName": face.replace(" ", ""), "version": "Version 1.0", "uniqueFontIdentifier": face + " 1.0"})
    fb.setupOS2(sTypoAscender=1800, sTypoDescender=-800, usWinAscent=1800, usWinDescent=800, fsSelection=0x40, ulCodePageRange1=1, ulUnicodeRange1=1)
    fb.setupPost()
    if font != "n":
        cvt = newTable("cvt ")
        cvt.values = array.array("h", [0])
        fb.font["cvt "] = cvt
        for tag in ("fpgm", "prep"):
            table = newTable(tag)
            table.program = Program()
            code = bytes([0xB0, 0, 0x21])
            if tag == "prep" and font in ("4", "5"):
                code = program(int(font))
            table.program.fromBytecode(code)
            fb.font[tag] = table
    maxp = fb.font["maxp"]
    maxp.maxZones = 2
    maxp.maxTwilightPoints = 16
    maxp.maxStorage = 16
    maxp.maxFunctionDefs = 16
    maxp.maxInstructionDefs = 0
    maxp.maxStackElements = 64
    maxp.maxSizeOfInstructions = longest
    fb.font["head"].flags = 0x000B
    fb.save(path)
    return [i for i, _ in mine]


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    rounds = {"1": round1}
    for key in (args[1].split(",") if len(args) > 1 else ["1"]):
        rounds[key]()
    head = []
    for name, font, rule, contours, _ in PROBES:
        text = " ; ".join(" ".join(f"{x},{y},{int(on)}" for x, y, on in c) for c in contours)
        head.append(f"p {name} {font} {'n' if rule is None else rule} {text}")
    if "--list" in sys.argv:
        print("\n".join(head))
        return
    import ctypes
    import tempfile
    from ctypes import wintypes

    out = open(args[0], "w")
    out.write("\n".join(head) + "\n")
    gdi = ctypes.WinDLL("gdi32", use_last_error=True)
    gdi.CreateFontW.restype = wintypes.HANDLE
    gdi.CreateCompatibleDC.restype = wintypes.HANDLE
    gdi.SelectObject.restype = wintypes.HANDLE
    gdi.SelectObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
    gdi.GetGlyphOutlineW.argtypes = [wintypes.HANDLE, wintypes.UINT, wintypes.UINT, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p, ctypes.c_void_p]
    gdi.GetGlyphOutlineW.restype = wintypes.DWORD
    gdi.CreateFontW.argtypes = [ctypes.c_int] * 5 + [wintypes.DWORD] * 8 + [wintypes.LPCWSTR]
    gdi.AddFontResourceExW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, ctypes.c_void_p]
    gdi.GetTextFaceW.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_wchar_p]
    dc = gdi.CreateCompatibleDC(None)

    class GLYPHMETRICS(ctypes.Structure):
        _fields_ = [("bx", wintypes.UINT), ("by", wintypes.UINT), ("ox", wintypes.LONG), ("oy", wintypes.LONG), ("cx", ctypes.c_short), ("cy", ctypes.c_short)]

    identity = (ctypes.c_int32 * 4)(0x10000, 0, 0, 0x10000)
    folder = tempfile.mkdtemp()
    digits = "0123456789abcdefg"
    for font in FACES:
        path = os.path.join(folder, f"scan1033{font}.ttf")
        indices = font_path(path, font)
        if not indices:
            continue
        added = gdi.AddFontResourceExW(path, 0x10, None)
        out.write(f"added {font} {added} {ctypes.get_last_error()}\n")
        handles = {}
        for quality in (3, 4):
            handles[quality] = gdi.CreateFontW(-PPEM, 0, 0, 0, 400, 0, 0, 0, 1, 4, 0, quality, 0, FACES[font])
            gdi.SelectObject(dc, handles[quality])
            face = ctypes.create_unicode_buffer(64)
            gdi.GetTextFaceW(dc, 64, face)
            out.write(f"face {font} {quality} {face.value}\n")
        for glyph, i in enumerate(indices, start=1):
            name, _, rule, contours, grays = PROBES[i]
            gm = GLYPHMETRICS()
            buf = ctypes.create_string_buffer(1 << 20)
            gdi.SelectObject(dc, handles[3])
            size = gdi.GetGlyphOutlineW(dc, glyph, 1 | 0x80, ctypes.byref(gm), 1 << 20, buf, identity)
            if size == 0xFFFFFFFF:
                out.write(f"b {name} error\n")
            else:
                pitch = (gm.bx + 31) // 32 * 4
                rows = [buf.raw[r * pitch:r * pitch + (gm.bx + 7) // 8].hex() for r in range(gm.by)] if size else []
                out.write(f"b {name} {gm.ox},{gm.oy},{gm.bx},{gm.by} {'/'.join(rows)}\n")
            gdi.SelectObject(dc, handles[4])
            for gray in grays:
                fmt = {2: 4, 4: 5, 8: 6}[gray]
                size = gdi.GetGlyphOutlineW(dc, glyph, fmt | 0x80, ctypes.byref(gm), 1 << 20, buf, identity)
                if size == 0xFFFFFFFF:
                    out.write(f"a{gray} {name} error\n")
                    continue
                pitch = (gm.bx + 3) & ~3
                rows = []
                for r in range(gm.by if size else 0):
                    row = buf.raw[r * pitch:r * pitch + gm.bx]
                    rows.append("".join(f"{v:02x}" for v in row) if gray == 8 else "".join(digits[min(v, 16)] for v in row))
                out.write(f"a{gray} {name} {gm.ox},{gm.oy},{gm.bx},{gm.by} {'/'.join(rows)}\n")
    out.close()


if __name__ == "__main__":
    main()
