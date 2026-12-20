---
program: tthint966.py
issues: [966, 1034]
prints: "the TrueType interpreter's arithmetic (#966): a font it builds, one glyph per probe whose program measures ..."
kept_as:
  - crates/otw-win32-core/src/win32/tthint/testdata/tthint966-windows.txt
---

# tthint966: `tthint966.py`

| Program | Prints | Kept as |
| --- | --- | --- |
| `tthint966.py` (Python with fontTools, ctypes; no build) | the TrueType interpreter's arithmetic (#966): a font it builds, one glyph per probe whose program measures one thing (GETINFO's answers; SPVTL, SFVTL, SDPVTL and SPVFS's vectors; GC and MD along slanted vectors; MSIRP, SHPIX, MDRP, MIRP and ALIGNRP along a slanted freedom vector; IUP and IP at sizes where a unit is not a whole 64th; SHP, SHC and SHZ by a reference point's move; the halves of each rounding; ALIGNPTS, ISECT, twilight points, MIAP and the super roundings), and GGO_NATIVE's points of each. What it showed: a unit vector from two points is rounded to the nearest 2.14 and SPVFS's is taken as given; a projection rounds each product on its own, halves up; a move along a freedom vector divides by its product with the projection vector, x biased by half the product before a cut-off division, y to the nearest, SHP's to the nearest; where that product is one (SFVTPV, an axis on itself, a product under 1/16 made one) the distance is multiplied instead; IUP interpolates in font units with one rounded division; ALIGNPTS gives the first point the half rounded down; GETINFO's version is 42. A fourth round (#1034) rounds 72 distances in one glyph for each period and phase of S45ROUND, 50 for each threshold of it and of SROUND and 40 for the reserved period of both, and crosses lines whose crossing is known with ISECT: the phase and the threshold are whole 64ths, parts of the period's nearest whole 64th with halves up; S45ROUND's period is 0x2D47 of 2.14 pixels kept to 256ths of a 64th (its half cut off) and the result goes to the nearest 64th; the reserved period is 999, 64ths masked as a power of two would be for SROUND and 256ths of a 64th for S45ROUND; a distance of zero is not brought back to the phase; ISECT puts the point in the middle of the four (cut off) only for parallel lines, crosses nearly parallel ones, and loses a 64th or two in ways not found. A fifth round (#1034, `round_1034b`: `I` and `T`) crosses lines along one number at a time and makes twilight points along other freedom vectors: a twilight point MIAP, MIRP or MSIRP makes goes along the projection vector whatever the freedom vector, MIRP's cut-in holds between the zones, ISECT's parallel lines are those where A's direction crossed with B's 2.14 unit vector (each product to the nearest 64th) is nothing, and then the point goes to the middle of the two lines' middles (each halved rounding down); the crossing is exact for B steep enough (slopes k/148 through 37 units) and loses up to 10 64ths for a short A, its error turning with A's direction and length but not with where B's ends are. A sixth and a seventh round (#1034, `round_1034c`: `J`, 4272 crossings, sixteen to a glyph, with one line along an axis and one number swept: A's length, B's slope, both, A from the origin each way, B along an axis; `round_1034d`: `K`, 1128 crossings to check the rule read from `J`: random lines short, long and far, B at 45 degrees, nearly parallel, tiny, and lines of no length) gave ISECT's routine whole, 0 of 5835 crossings off: with e from A's start to B's start, B along x (or of no length) meets an upright A (or one of no length) at (A's x, B's y) and otherwise N = -e.y, D = -dA.y; B along y meets an A along x at (B's x, A's y) and otherwise N = e.x, D = dA.x; a B wider than tall has N = round(e.x dB.y / dB.x) - e.y and D = round(dA.x dB.y / dB.x) - dA.y, a taller one N = e.x - round(e.y dB.x / dB.y) and D = dA.x - round(dA.y dB.x / dB.y); the point is A's start + round(dA N / D), each division in one step to the nearest, halves away from zero; D = 0 is the parallel case (the middle of the lines' middles), which replaces the fifth round's test by B's unit vector | `crates/otw-win32-core/src/win32/tthint/testdata/tthint966-windows.txt`, replayed by `tthint::windows_tests` |

Runs 50509416699, 50512456700, 50513248522 and 50514062005 (2026-12-19,
Windows Server 2025 10.0.26100, a trimmed copy of this workflow on branch
`ci-966`): `tthint966.py`'s three rounds of probes and `selawik966.py`
(#966).

Run 50545315424 (2026-12-19, Windows 10.0.26100.34034, the same trimmed
workflow on branch `ci-1033`: `python tthint966.py OUT.txt`):
`tthint966.py` with its fourth round (#1034); the 1064 earlier probes
came out as kept.

Run 50561276312 (2026-12-20, Windows 10.0.26100.34034, a trimmed
workflow on branch `ci-1034w115`: `python tthint966.py OUT.txt`):
`tthint966.py` with its fifth round, `round_1034b` (#1034); the earlier
probes came out as kept.

Runs 50577969716, 50578563692 and 50578706023 (2026-12-20, Windows
10.0.26100.34034, a trimmed workflow on branch `ci-1034w124`: `python
tthint966.py OUT.txt`): `tthint966.py` with its sixth round
(`round_1034c`, `J`), then its seventh (`round_1034d`, `K`), then the
seventh's lines of no length against each kind of line (`Kg`); the
earlier probes came out as kept each time (#1034).
