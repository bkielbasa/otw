"""The TrueType interpreter under ClearType on Windows (#1113): a font
made here whose glyph programs each measure one thing, read back by
`ct1113.cpp` from what Windows draws (GetGlyphOutline(GGO_NATIVE) does
not show ClearType's fitting: it gives the black-and-white outline).

A program reads its results out by the height of boxes: a value on the
stack is split into base-64 digits (26.6: the 64ths, then the whole
pixels), and each digit D makes one box of the glyph D + 1 pixels tall
(SCFS along y, which ClearType leaves alone). The boxes are one pixel
wide, three pixels apart, from x = 8 pixels at 32 pixels per em (one
font unit is a 64th of a pixel there); what a probe moves is left of
them.

    python tthint1113.py --list             the probes (`p` lines)
    python tthint1113.py --font OUT.ttf     the font
    python tthint1113.py --font OUT.ttf native
                                            the same with a `prep` that
                                            asks for native ClearType
                                            (INSTCTRL 3)
    python tthint1113.py --font OUT.ttf widths
                                            the same with head's flag 4
                                            (instructions may change the
                                            advance)

Lines:

    cvt V V ...                    the control values (font units)
    p NAME PPEM DIGITS CONTOURS HEX
                                   a probe: its size, the digits per
                                   value it reports, its contours
                                   (X,Y;X,Y;...|X,Y;...: font units, all
                                   on the curve; 2048 units per em, the
                                   advance 6400) and its program in hex
    a NAME ADVANCE                 a probe's advance where it is not 6400

Glyph N + 1 of the font is probe N; `ct1113.exe` prints what Windows
draws of each.
"""
import array
import sys

from tthint966 import CVT, OPS, UPEM, asm

OPS.update({
    "WS": 0x42, "RS": 0x43, "FLOOR": 0x66, "MUL": 0x63, "DIV": 0x62, "ADD": 0x60, "SUB": 0x61,
    "MPPEM": 0x4B, "MPS": 0x4C, "DELTAP1": 0x5D, "SDB": 0x5E, "INSTCTRL": 0x8E, "RTG_": 0x18,
    "SHP0": 0x32, "SHP1": 0x33, "NEG": 0x65, "RTDG": 0x3D, "UTP": 0x29, "SFVFS": 0x0B,
    "ROUND1": 0x69, "IF": 0x58, "ELSE": 0x1B, "EIF": 0x59, "SDS": 0x5F, "NROUND0": 0x6C, "WCVTP": 0x44, "RCVT": 0x45, "DELTAC1": 0x73,
})

X, Y = "SVTCA_X", "SVTCA_Y"
ADVANCE = 6400
# The first reporting box's left side, the boxes' pitch.
BOX0, PITCH = 64 * 8, 64 * 3

PROBES = []
# The advances that are not ADVANCE, by probe.
ADVANCES = {}


def boxes(count, ppem):
    """The reporting boxes: a pixel wide at `ppem`, three apart."""
    at = lambda sixty_fourths: (sixty_fourths * 32 + ppem // 2) // ppem
    return [[(at(BOX0 + PITCH * i), 0), (at(BOX0 + PITCH * i), 64), (at(BOX0 + PITCH * i + 64), 64), (at(BOX0 + PITCH * i + 64), 0)] for i in range(count)]


def report(values, digits, first_point):
    """Code that pops `values` values (the last pushed first) and gives
    each `digits` boxes their heights. Coordinates (two digits) are
    reported 32 pixels up, so that the whole pixels are not negative."""
    code = asm(Y)
    for k in reversed(range(values)):
        if digits == 2:
            code += asm([2048], "ADD")
        code += asm([0], "SWAP", "WS")
        for j in range(digits):
            top = first_point + 4 * (k * digits + j) + 1
            code += asm([0], "RS", "DUP", "FLOOR", "SUB", [4096], "MUL", [64], "ADD")
            code += asm("DUP", [top], "SWAP", "SCFS", [top + 1], "SWAP", "SCFS")
            code += asm([0], "RS", "FLOOR", [4096], "DIV", [0], "SWAP", "WS")
    return code


def probe(name, ppem, work, code, values, digits=2):
    """A probe: `work` its own contours, `code` leaves `values` values
    on the stack (a function: of the first phantom point's number)."""
    first = sum(len(c) for c in work)
    contours = work + boxes(values * digits, ppem)
    if callable(code):
        code = code(first + 4 * values * digits)
    PROBES.append((name, ppem, digits, contours, code + report(values, digits, first)))


def build():
    spare = [[(0, 0), (0, 64), (64, 64), (64, 0)]]
    # The read-out itself: constants.
    probe("ctl", 32, spare, asm([0, 63, 64, 1000, -1, -65, 2047, -2048]), 8)
    probe("ctl4", 32, spare, asm([0x1234, 0x7FFF]), 2, 4)
    # GETINFO's answer to each selector bit, and to all.
    for k in range(14):
        probe(f"i{k}", 32, spare, asm([1 << k], "GETINFO"), 1, 4)
    probe("iall", 32, spare, asm([0x3FFF], "GETINFO"), 1, 4)
    probe("iall13", 13, spare, asm([0x3FFF], "GETINFO"), 1, 4)
    # The size along each axis.
    for ppem in (32, 13):
        probe(f"m{ppem}", ppem, spare, asm(X, "MPPEM", Y, "MPPEM", X, "MPS", Y, "MPS"), 4)
    # The coordinates a program sees: the points' own and the phantom
    # points', now and unfitted.
    xs = [0, 7, 21, 100]
    work = [[(x, 16 * i) for i, x in enumerate(xs)]]
    for ppem in (32, 13):
        for op in ("GC0", "GC1"):
            code = lambda n, op=op, ppem=ppem: asm(X) + b"".join(asm([i], op) for i in (0, 1, 2, 3, n, n + 1)) + asm([ADVANCE * ppem // 32], "SUB", Y, [3], op, [1], op)
            probe(f"g{op[2]}_{ppem}", ppem, work, code, 8)
    # ROUND along x and along y in each round state.
    values = [[1, 2, 3, 5, 6, 7, 9, 10], [11, 15, 16, 17, 26, 27, 37, 38], [31, 32, 33, 48, 59, 63, 95, 97]]
    for state in ("RTG", "RTHG", "RTDG", "RDTG", "RUTG", "ROFF"):
        for axis in (X, Y):
            for n, vs in enumerate(values):
                code = asm(axis, state) + b"".join(asm([v], "ROUND0") for v in vs)
                probe(f"r{state.lower()}{axis[-1].lower()}{n}", 32, spare, code, 8)
    # MDAP[round] along x, the point then read with GC.
    xs = [5, 16, 17, 26, 27, 37, 38, 59]
    work = [[(64 * (i % 2) + x, 8 * i) for i, x in enumerate(xs)]]
    code = asm(X) + b"".join(asm([i], "MDAP1") for i in range(8)) + b"".join(asm([i], "GC0") for i in range(8))
    probe("ap", 32, work, code, 8)
    # One move of a point P (2) along x or y, before and after IUP: P,
    # then Q (1) after IUP along both axes (P touched and moved takes Q
    # along).
    work = [[(138, 0), (150, 64), (161, 150), (289, 150), (266, 0)]]
    moves = {
        "shpix": (asm([2, 40], "SHPIX"),) * 2,
        "msirp": (asm([0], "SRP0", [2, 40], "MSIRP0"),) * 2,
        "scfs": (asm([2, 188], "SCFS"), asm([2, 100], "SCFS")),
        "mdrp": (asm("RTDG", [0], "SRP0", [2], "MDRP_04"),) * 2,
        "mdrpmin": (asm([0], "SRP0", [2], "MDRP_08"),) * 2,
        "mirp": (asm([0], "SRP0", [2, 5], "MIRP_04"), asm([0], "SRP0", [2, 4], "MIRP_04")),
        "miap": (asm([2, 9], "MIAP0"),) * 2,
        "mdap": (asm([2], "MDAP1"),) * 2,
        "alignrp": (asm([0], "SRP0", [2], "ALIGNRP"),) * 2,
        "deltap": (asm([32], "SDB", [12, 2, 1], "DELTAP1"),) * 2,
    }
    whens = {"b": b"", "ax": asm("IUP_X"), "ay": asm("IUP_Y"), "axy": asm("IUP_X", "IUP_Y")}
    diagonal = [11585, 11585]
    for name, (along_x, along_y) in moves.items():
        for when, before in whens.items():
            vectors = [("x", asm(X), along_x), ("y", asm(Y), along_y)]
            if name in ("shpix", "msirp", "scfs"):
                vectors.append(("f", asm(X, diagonal, "SFVFS"), along_x))
                vectors.append(("p", asm(diagonal, "SPVFS", "SFVTCA_X"), along_x))
            for letter, vector, move in vectors:
                code = before + vector + move
                code += asm(X, [2], "GC0", [138], "SUB", Y, [2], "GC0", "IUP_X", "IUP_Y", X, [1], "GC0", [138], "SUB", Y, [1], "GC0")
                probe(f"v{name}_{when}_{letter}", 32, work, code, 4)
    # The phantom points: the advance moved, rounded; at a size where
    # the advance is not whole.
    work = [[(100, 0), (100, 64), (200, 64), (200, 0)]]
    read = lambda n: asm(X, [n], "GC0", [n + 1], "GC0", [ADVANCE], "SUB", [n + 1], "GC1", [ADVANCE], "SUB")
    probe("ph0", 13, work, read, 3)
    probe("ph1", 13, work, lambda n: asm(X, [n + 1], "MDAP1") + read(n), 3)
    probe("ph2", 32, work, lambda n: asm(X, [n + 1, 128], "SHPIX") + read(n), 3)
    probe("ph3", 32, work, lambda n: asm(X, [n, 64], "SHPIX") + read(n), 3)
    probe("ph4", 32, work, lambda n: asm(X, [n + 1, 40], "SHPIX") + read(n), 3)
    probe("ph5", 32, work, lambda n: asm(X, [n, 20], "SHPIX") + read(n), 3)
    # Shapes without a program, for the rasteriser: boxes of each width
    # at each sixth of a pixel, a slanted edge.
    sixths = [0, 11, 21, 32, 43, 53]
    for width in (11, 21, 32, 43, 53, 64, 75, 96, 128, 256):
        for phase in sixths:
            x = 128 + phase
            PROBES.append((f"f{width}_{phase}", 32, 0, [[(x, 0), (x, 256), (x + width, 256), (x + width, 0)]], b""))
    PROBES.append(("fslant", 32, 0, [[(128, 0), (192, 1024), (256, 1024), (192, 0)]], b""))
    PROBES.append(("fthin", 32, 0, [[(128, 0), (192, 1024), (198, 1024), (134, 0)]], b""))
    second_round()


def second_round():
    """What the first round left open: which vectors MSIRP is ignored
    with, the minimum distance and the cut-in across, DELTAP and DELTAC
    on touched points, the moves by another point's move, SROUND."""
    work = [[(138, 0), (150, 64), (161, 150), (289, 150), (266, 0)]]
    diagonal = [11585, 11585]

    def moved(name, code, extra=b""):
        # P (2), `extra`'s values, then Q (1) after IUP.
        code += asm(X, [2], "GC0", [138], "SUB", Y, [2], "GC0") + extra
        code += asm("IUP_X", "IUP_Y", X, [1], "GC0", [138], "SUB", Y, [1], "GC0")
        probe(name, 32, work, code, 4 + (1 if extra else 0))

    msirp = asm([0], "SRP0", [2, 40], "MSIRP0")
    moved("Mxy", asm("SPVTCA_X", "SFVTCA_Y") + msirp)
    moved("Myx", asm("SPVTCA_Y", "SFVTCA_X") + msirp)
    moved("Myf", asm(Y, diagonal, "SFVFS") + msirp)
    moved("Mdd", asm(diagonal, "SPVFS", "SFVTPV") + msirp)
    moved("Mtouch", asm(X, [0, 40], "SHPIX") + msirp)
    moved("Mrp", asm(X, [0], "SRP0", [2, 40], "MSIRP1", [3], "ALIGNRP"), asm(X, [3], "GC0", [138], "SUB"))
    for rp in (0, 1, 4):
        for smd in (None, 128, 20):
            set_smd = asm([smd], "SMD") if smd is not None else b""
            moved(f"N{rp}_{smd or 64}", asm(X) + set_smd + asm([rp], "SRP0", [2], "MDRP_08"))
            moved(f"Ny{rp}_{smd or 64}", asm(Y) + set_smd + asm([rp], "SRP0", [2], "MDRP_08"))
    for rp in (0, 1):
        moved(f"Nr{rp}", asm(X, [rp], "SRP0", [2], "MDRP_0C"))
    moved("Nc", asm(X, [0], "SRP0", [2, 5], "MIRP_08"))
    moved("Ncr", asm(X, [0], "SRP0", [2, 5], "MIRP_0C"))
    for cvt in (7, 5, 15, 10, 0, 6, 13):
        moved(f"C{cvt}", asm(X, [0], "SRP0", [2, cvt], "MIRP_04"))
    for cvt in (5, 8, 9):
        moved(f"Cw{cvt}", asm(X, [200], "SCVTCI", [0], "SRP0", [2, cvt], "MIRP_04"))
    for cvt in (5, 7):
        moved(f"Cn{cvt}", asm(X, [0], "SRP0", [2, cvt], "MIRP_00"))
    for value in (150, 170, 200, 240):
        moved(f"Ca{value}", asm(X, [1, value], "WCVTP", [2, 1], "MIAP1"))
        moved(f"Cay{value}", asm(Y, [1, value], "WCVTP", [2, 1], "MIAP1"))
    delta = asm([32], "SDB", [12, 2, 1], "DELTAP1")
    for axis in (X, Y):
        a = axis[-1].lower()
        iup = "IUP_" + axis[-1]
        moved(f"Dtb{a}", asm(axis, [2], "MDAP0") + delta)
        moved(f"Dta{a}", asm(axis, [2], "MDAP0", iup) + delta)
        moved(f"Dtaxy{a}", asm(axis, [2], "MDAP0", "IUP_X", "IUP_Y") + delta)
        other = Y if axis == X else X
        moved(f"Do{a}", asm(other, [2], "MDAP0", axis) + delta)
        moved(f"Dc{a}", asm(axis, [32], "SDB", [12, 5, 1], "DELTAC1", [2, 5], "MIAP0"))
        moved(f"Eshp{a}", asm(axis, [0], "SRP1", [0, 40], "SHPIX", [2], "SHP1"))
        moved(f"Eshc{a}", asm(axis, [0], "SRP1", [0, 40], "SHPIX", [0], "SHC1"))
        moved(f"Eshz{a}", asm(axis, [0], "SRP1", [0, 40], "SHPIX", [1], "SHZ1"))
        moved(f"Eip{a}", asm(axis, [0], "SRP1", [4], "SRP2", [4, 40], "SHPIX", [2], "IP"))
        moved(f"Ealignpts{a}", asm(axis, [2, 0], "ALIGNPTS"))
        moved(f"Emdrp{a}", asm(axis, [0, 40], "SHPIX", [0], "SRP0", [2], "MDRP_00"))
        moved(f"Essw{a}", asm(axis, [30], "SSW", [16], "SSWCI", [0], "SRP0", [2], "MDRP_00"))
    moved("Eisect", asm([2, 0, 3, 1, 4], "ISECT"))
    spare = [[(0, 0), (0, 64), (64, 64), (64, 0)]]
    values = [[11, 15, 16, 17, 26, 27, 37, 38], [31, 32, 33, 48, 59, 63, 95, 97]]
    for selector in (0x48, 0x08, 0x88, 0x44):
        for n, vs in enumerate(values):
            probe(f"S{selector:02x}_{n}", 32, spare, asm(X, [selector], "SROUND") + b"".join(asm([v], "ROUND0") for v in vs), 8)
    probe("Sdiag", 32, spare, asm(diagonal, "SPVFS", "RTG") + b"".join(asm([v], "ROUND0") for v in values[0]), 8)
    probe("Syx", 32, spare, asm("SPVTCA_Y", "SFVTCA_X", "RTG") + b"".join(asm([v], "ROUND0") for v in values[0]), 8)
    probe("Sxy", 32, spare, asm("SPVTCA_X", "SFVTCA_Y", "RTG") + b"".join(asm([v], "ROUND0") for v in values[0]), 8)
    # The phantom points at a size where the advance is not whole (31
    # pixels per em: 96.875), read where GDI's cell does not cut them.
    box = [[(100, 0), (100, 64), (200, 64), (200, 0)]]
    probe("Q0", 31, box, lambda n: asm(X, [n], "GC0", [n + 1], "GC0", [6200], "SUB", [n + 1], "GC1", [6200], "SUB"), 3)
    # Third round: MIRP across with a control value near the distance
    # (23), DELTAP up after IUP across only, other minimum distances.
    for value in (20, 22, 24, 25, 27, 29, 33):
        moved(f"Cm{value}", asm(X, [1, value], "WCVTP", [0], "SRP0", [2, 1], "MIRP_04"))
        moved(f"Cmn{value}", asm(X, [1, value], "WCVTP", [0], "SRP0", [2, 1], "MIRP_00"))
    moved("Cmw33", asm(X, [200], "SCVTCI", [1, 33], "WCVTP", [0], "SRP0", [2, 1], "MIRP_04"))
    moved("Cmy170", asm(Y, [1, 170], "WCVTP", [0], "SRP0", [2, 1], "MIRP_04"))
    moved("Cmd", asm(diagonal, "SPVFS", "SFVTPV", [1, 60], "WCVTP", [0], "SRP0", [2, 1], "MIRP_00"))
    moved("Cmyx", asm("SPVTCA_Y", "SFVTCA_X", [1, 100], "WCVTP", [0], "SRP0", [2, 1], "MIRP_00"))
    moved("Cmxy", asm("SPVTCA_X", "SFVTCA_Y", [1, 30], "WCVTP", [0], "SRP0", [2, 1], "MIRP_00"))
    moved("Dtix", asm(Y, [2], "MDAP0", "IUP_X") + delta)
    moved("Dtf", asm(Y, [2], "MDAP0", Y, diagonal, "SFVFS") + delta)
    moved("Dtp", asm(Y, [2], "MDAP0", diagonal, "SPVFS", "SFVTCA_Y") + delta)
    moved("Dtpx", asm(Y, [2], "MDAP0", "SPVTCA_X", "SFVTCA_Y") + delta)
    for smd in (30, 26, 43):
        moved(f"N1_{smd}", asm(X, [smd], "SMD", [1], "SRP0", [2], "MDRP_08"))
    moved("Nd", asm(diagonal, "SPVFS", "SFVTPV", [1], "SRP0", [2], "MDRP_08"))
    moved("Nxy", asm("SPVTCA_X", "SFVTCA_Y", [1], "SRP0", [2], "MDRP_08"))
    moved("Nyx", asm("SPVTCA_Y", "SFVTCA_X", [128], "SMD", [1], "SRP0", [2], "MDRP_08"))
    # A point of the twilight zone made across and read.
    twilight = asm("SVTCA_X", [0], "SZP0", [0], "SZP1", [1, 37], "WCVTP", [0, 1], "MIAP1", [1, 0], "MIRP_14", [0], "GC0", [1], "GC0", [1], "SZPS")
    probe("T0", 32, spare, twilight, 2)
    probe("T1", 32, spare, asm("SVTCA_X", [0], "SZP0", [0], "SZP1", [0, 23], "MSIRP1", [1, 23], "MSIRP0", [0], "GC0", [1], "GC0", [1], "SZPS"), 2)
    # Fourth round, for the font made with `widths` (head's flag 4: the
    # instructions may change the advance): the black-and-white program
    # moves the advance, ClearType's does not; what ClearType's program
    # then sees of the points (below the baseline, out of the boxes'
    # way), of the control values and of the size.
    below = [[(0, -64), (7, -80), (21, -96), (100, -112), (640, -128), (3200, -144)]]
    for shift in (320, -640, 100, 0):
        whole = ((ADVANCE + shift + 32) // 64) * 64
        widen = lambda n, shift=shift: asm([64], "GETINFO", "IF", "ELSE", [n + 1, shift], "SHPIX", "EIF")
        for letter, op in (("a", "GC0"), ("b", "GC1")):
            code = lambda n, op=op, widen=widen, whole=whole: widen(n) + asm(X, [1], op, [2], op, [3], op, [4], op, [640], "SUB", [5], op, [3200], "SUB", [n], op, [n + 1], op, [whole], "SUB")
            probe(f"W{letter}{shift}", 32, below, code, 7)
        probe(f"Wc{shift}", 32, below, lambda n, widen=widen: widen(n) + asm(X, [3, 4], "MD0", [3, 4], "MD1", [0, 3], "MD0", [0, 3], "MD1", [0], "RCVT", "MPPEM"), 6)
        code = lambda n, widen=widen: widen(n) + asm(X, [0], "MDAP0", [5], "MDAP0", [0], "SRP0", [3], "MDRP_00", [3], "GC0", "IUP_X", [2], "GC0", [4], "GC0", [640], "SUB")
        probe(f"Wd{shift}", 32, below, code, 3)
    # Fifth round: the black-and-white advance changed as fonts change
    # it, by a DELTAP of the advance point along x (which ClearType's
    # program does not take): a narrow stem, a wide bar and two stems,
    # left alone, placed from the origin (MDRP) or between the origin
    # and the advance (IP). What ClearType's program sees of the origin,
    # the advance and the glyph's sides, and (in the pixels) where the
    # glyph is drawn.
    shapes = {
        "l": (512, [[(128, 0), (128, 640), (256, 640), (256, 0)]]),
        "L": (1280, [[(128, 0), (128, 640), (1100, 640), (1100, 0)]]),
        "H": (1152, [[(128, 0), (128, 640), (256, 640), (256, 0)], [(896, 0), (896, 640), (1024, 640), (1024, 0)]]),
    }
    deltas = {"n2": asm([2], "SDS", [32], "SDB"), "n1": asm([32], "SDB"), "p1": asm([32], "SDB")}
    for shape, (advance, contours) in shapes.items():
        last = sum(len(c) for c in contours) - 1
        right = contours[-1][-1][0]
        placed = asm([0], "MDRP_14", [3], "MDRP_14") + (asm([4], "MDRP_14", [7], "MDRP_14") if shape == "H" else b"")
        for kind in ("a", "m", "p"):
            for name, setup in deltas.items():
                def code(n, kind=kind, name=name, setup=setup, last=last, right=right, advance=advance, placed=placed):
                    out = asm(X)
                    if kind == "m":
                        out += asm([n], "SRP0") + placed + asm("IUP_X")
                    if kind == "p":
                        out += asm([n + 1], "SRP1", [n], "SRP2", [0], "IP", [last], "IP", "IUP_X")
                    out += setup + asm([15 if name == "p1" else 0, n + 1, 1], "DELTAP1")
                    return out + asm(X, [n], "GC0", [n + 1], "GC0", [advance], "SUB", [0], "GC0", [128], "SUB", [last], "GC0", [right], "SUB")
                probe(f"X{shape}{kind}{name}", 32, contours, code, 4)
                ADVANCES[f"X{shape}{kind}{name}"] = advance
    # Sixth round: the advance point before and after that DELTAP, IP
    # after it, and an advance that is not whole (31 pixels per em, 500
    # units: 7.57 pixels, 8 in black and white) without any DELTAP.
    stem = shapes["l"][1]
    for name, setup in deltas.items():
        delta = lambda n, name=name, setup=setup: setup + asm([15 if name == "p1" else 0, n + 1, 1], "DELTAP1")
        both = lambda n: asm([n + 1], "GC0", [512], "SUB", [n + 1], "GC1", [512], "SUB")
        probe(f"Ya{name}", 32, stem, lambda n, delta=delta, both=both: asm(X) + both(n) + delta(n) + both(n), 4)
        ADVANCES[f"Ya{name}"] = 512
        code = lambda n, delta=delta: asm(X) + delta(n) + asm([n + 1], "SRP1", [n], "SRP2", [0], "IP", [3], "IP", [0], "GC0", [128], "SUB", [3], "GC0", [256], "SUB", [n, n + 1], "MD0", [512], "ADD", [n, n + 1], "MD1", [512], "ADD")
        probe(f"Yb{name}", 32, stem, code, 4)
        ADVANCES[f"Yb{name}"] = 512
    ends = lambda n: asm([n], "GC0", [n + 1], "GC0", [484], "SUB", [n + 1], "GC1", [484], "SUB", [0], "GC0", [124], "SUB", [3], "GC0", [248], "SUB")
    probe("Yc", 31, stem, lambda n: asm(X) + ends(n), 5)
    probe("Yd", 31, stem, lambda n: asm(X, [n + 1], "SRP1", [n], "SRP2", [0], "IP", [3], "IP") + ends(n), 5)
    probe("Ye", 31, stem, lambda n: asm(X, [n], "SRP0", [0], "MDRP_1C", [3], "MDRP_0C", "IUP_X") + ends(n), 5)
    probe("Yf", 31, stem, lambda n: asm(X, [n], "SRP0", [0, 15], "MIRP_1C", [3, 15], "MIRP_0C", "IUP_X") + ends(n), 5)
    probe("Yg", 31, stem, lambda n: asm(X, [n + 1], "MDAP1", [n], "MDAP1") + ends(n), 5)
    for name in ("Yc", "Yd", "Ye", "Yf", "Yg"):
        ADVANCES[name] = 500
    # Seventh round (#1204): MSIRP along y with slanted freedom vectors
    # (exact, and SFVTL's from point 0 to 3), moves of each sign; the
    # twilight points of `T0` and `T1` read from the twilight zone.
    frees = {"d": asm(diagonal, "SFVFS"), "a": asm([14189, 8192], "SFVFS"), "b": asm([6270, 15137], "SFVFS"),
             "c": asm([13573, -9170], "SFVFS"), "l": asm([3, 0], "SFVTL0")}
    for letter, free in frees.items():
        for distance in (40, 100, 180, 260, -30):
            moved(f"F{letter}{distance}", asm(Y) + free + asm([0], "SRP0", [2, distance], "MSIRP0"))
    read = asm([0], "SZP2", [0], "GC0", [1], "GC0", [1], "SZPS")
    made = asm("SVTCA_X", [0], "SZP0", [0], "SZP1", [1, 37], "WCVTP", [0, 1], "MIAP1", [1, 0], "MIRP_14")
    probe("T2", 32, spare, made + read, 2)
    probe("T3", 32, spare, asm("SVTCA_X", [0], "SZP0", [0], "SZP1", [0, 23], "MSIRP1", [1, 23], "MSIRP0") + read, 2)


def font_path(path, native, widths=False):
    from fontTools.fontBuilder import FontBuilder
    from fontTools.ttLib import newTable
    from fontTools.ttLib.tables._g_l_y_f import Glyph, GlyphCoordinates
    from fontTools.ttLib.tables.ttProgram import Program

    names = [".notdef"] + [f"g{i}" for i in range(len(PROBES))]
    fb = FontBuilder(UPEM, isTTF=True)
    fb.setupGlyphOrder(names)
    fb.setupCharacterMap({0x41: "g0"})
    glyphs, metrics = {}, {}

    def glyph(contours, code):
        g = Glyph()
        g.numberOfContours = len(contours)
        points = [p for c in contours for p in c]
        g.coordinates = GlyphCoordinates(points)
        g.flags = array.array("B", [1] * len(points))
        ends, at = [], 0
        for c in contours:
            at += len(c)
            ends.append(at - 1)
        g.endPtsOfContours = ends
        g.program = Program()
        g.program.fromBytecode(code)
        return g

    glyphs[".notdef"] = glyph([[(0, 0), (0, 100), (100, 100)]], b"")
    metrics[".notdef"] = (500, 0)
    for i, (name, ppem, digits, contours, code) in enumerate(PROBES):
        glyphs[f"g{i}"] = glyph(contours, code)
        metrics[f"g{i}"] = (ADVANCES.get(name, ADVANCE), min(p[0] for c in contours for p in c))
    fb.setupGlyf(glyphs)
    fb.setupHorizontalMetrics(metrics)
    fb.setupHorizontalHeader(ascent=4600, descent=-500)
    face = "OTWProbe1113N" if native else "OTWProbe1113W" if widths else "OTWProbe1113"
    fb.setupNameTable({"familyName": face, "styleName": "Regular", "fullName": face, "psName": face.replace(" ", ""), "version": "Version 1.0", "uniqueFontIdentifier": face + " 1.0"})
    fb.setupOS2(sTypoAscender=4600, sTypoDescender=-500, usWinAscent=4600, usWinDescent=500, fsSelection=0x40, ulCodePageRange1=1, ulUnicodeRange1=1)
    fb.setupPost()
    cvt = newTable("cvt ")
    cvt.values = array.array("h", CVT)
    fb.font["cvt "] = cvt
    for tag in ("fpgm", "prep"):
        table = newTable(tag)
        table.program = Program()
        table.program.fromBytecode(asm([4, 3], "INSTCTRL") if native and tag == "prep" else asm([0], "POP"))
        fb.font[tag] = table
    maxp = fb.font["maxp"]
    maxp.maxZones = 2
    maxp.maxTwilightPoints = 16
    maxp.maxStorage = 16
    maxp.maxFunctionDefs = 16
    maxp.maxInstructionDefs = 0
    maxp.maxStackElements = 512
    maxp.maxSizeOfInstructions = max(len(p[4]) for p in PROBES)
    fb.font["head"].flags = 0x001B if widths else 0x000B
    fb.save(path)


def main():
    build()
    if "--font" in sys.argv:
        font_path(sys.argv[sys.argv.index("--font") + 1], "native" in sys.argv, "widths" in sys.argv)
        return
    print("cvt " + " ".join(map(str, CVT)))
    for name, ppem, digits, contours, code in PROBES:
        shape = "|".join(";".join(f"{x},{y}" for x, y in c) for c in contours)
        print(f"p {name} {ppem} {digits} {shape} {code.hex() or '-'}")
        if name in ADVANCES:
            print(f"a {name} {ADVANCES[name]}")


if __name__ == "__main__":
    main()
