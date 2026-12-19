---
title: "A 64th off on one glyph in ten: measuring the arithmetic of Windows' TrueType interpreter, one instruction at a time"
date: 2026-12-19
issue: [966]
tags: [fonts, gdi, testing, debugging, emulation]
description: "A TrueType interpreter that follows the specification and FreeType's rounding still put one glyph outline in ten a 64th of a pixel away from GetGlyphOutline's on Windows. A font of one-instruction probes, built with fontTools and run on a CI runner, showed where Windows rounds differently: biased division, raw vectors, a product of exactly one, and a whole em for fonts without hints."
---

If you write a TrueType bytecode interpreter that has to match Windows
(an emulator, a renderer that must lay out text the way a Windows
program expects, a test suite that compares glyph bitmaps), the
specification gets you close, and FreeType's interpreter gets you
closer. Neither gets you exact. OTW's interpreter followed both, and
against the outlines `GetGlyphOutlineW(GGO_NATIVE)` returns on Windows
Server 2025 for DejaVu Sans, Liberation Sans and Carlito at 11, 13 and 16
pixels, 81 of 846 glyph outlines were off. Most were off by one or two
64ths of a pixel on a point or two. That is enough to turn a pixel on or
off: 28 of the 846 black-and-white bitmaps and 106 of the 846 grey-level
maps differed too.

An error of one 64th is a rounding difference somewhere, and a glyph
program runs hundreds of instructions. Diffing whole glyphs only told us
that something was off, not where. This post is about how we found where,
and what Windows actually does.

## A font where each glyph measures one thing

The trick is to stop testing real fonts. Instead, build a font whose
glyph programs each do one thing and then put the result somewhere you
can read it back.

```mermaid
sequenceDiagram
    participant Py as tthint966.py (fontTools)
    participant GDI as Windows GDI (CI runner)
    participant Test as Rust unit test
    Py->>Py: build "OTW Probe 966": one glyph per probe,<br/>points + a short glyph program
    Py->>GDI: AddFontResourceExW(FR_PRIVATE), CreateFontW(-ppem)
    loop each probe glyph
        Py->>GDI: GetGlyphOutlineW(glyph, GGO_NATIVE | GGO_GLYPH_INDEX)
        GDI-->>Py: the points after the program ran (16.16)
    end
    Py-->>Test: testdata: points, program bytes, Windows' result
    Test->>Test: run the same program in OTW's interpreter, compare
```

Every probe is a small closed contour plus a program. To learn which
unit vector `SPVTL` makes from two points, the program does `SPVTL`,
then `GPV` to push the vector's two components, then `SVTCA[x]` and
`SCFS` to set two spare points' x coordinates to those numbers. The
outline that comes back has the vector written into it. To learn how a
move along a slanted freedom vector is rounded, the program sets the
vectors and does `MSIRP` or `SHPIX`, and the moved point shows the
answer. At 32 pixels per em with 2048 units per em, one font unit is
exactly one 64th of a pixel, so what you put in is what you read out.

Three rounds of probes gave 1064 glyphs. They covered `GETINFO`, the
vector setters, `GC` and `MD` along slanted vectors, `MSIRP`, `SHPIX`,
`MDRP`, `MIRP`, `ALIGNRP`, `SHP`, `SHC`, `SHZ` and `ALIGNPTS`, `IUP` and
`IP` at sizes where a unit is not a whole 64th, and the exact halves of
each rounding. The Rust test runs the same bytes through OTW's
interpreter and counts the differences by family. That count told us
which family to fix next. The pattern works for any bytecode engine you
can feed a program and read state back from.

## What Windows does

Each row below changed OTW's interpreter. All are measured, and most
differ from FreeType's choices.

| What | The specification / FreeType | Windows |
| --- | --- | --- |
| `SPVTL`, `SFVTL`, `SDPVTL`: the unit vector from two points | length-normalised; we truncated toward zero | rounded to the nearest 2.14 |
| `SPVFS`, `SFVFS` | normalised | taken as given: `SPVFS(0x2000, 0)` gives back `(0x2000, 0)` from `GPV`, a vector of length one half |
| Projection (`GC`, `MD`, every distance) | dot product, rounded once | each product rounded on its own, halves up, then added |
| A move along the freedom vector, x | distance × fv.x / (fv·pv), rounded | `trunc((d·fv.x + |fv·pv|/2) / fv·pv)`: biased, then cut off, so a negative result comes out a 64th short of the nearest |
| The same, y | rounded | rounded to the nearest |
| `SHP`, `SHC`, `SHZ` (shift by a reference point's move) | as above | both x and y rounded to the nearest |
| fv·pv exactly 1 | the general formula | `d × fv`, rounded, with no division. `SFVTPV` sets the product to 1 even where computing it would give 1 ± 1/16384 |
| fv·pv under 1/16 | FreeType: 1 | ±1, keeping its sign |
| `IUP` interpolation | a 16.16 ratio, then a multiply | one rounded `MulDiv` in font units |
| `ALIGNPTS` | half the distance each, truncated | the first point gets the half rounded down, the second the rest |
| `GETINFO` version | 35 (what we answered) | 42 |

Two of these are worth a closer look. First, the product of exactly one.
Set the projection vector with `SPVTL` and the freedom vector with
`SFVTL` from the same two points, and both vectors are identical. Their
dot product, rounded term by term, can still come out as 16383, 16384 or
16385 in 2.14. At 16384 Windows multiplies: a distance of 35 along
`(-14007, 8499)` moves x by `-29.92`, which rounds to -30. At 16385 it
divides with the biased x rule: a distance of 261 along `(-10284, ...)`
moves x by `-163.82`, and Windows gives -163. The same pair of vectors
takes a different formula depending on the last bit of a rounded
product. You only find this by measuring.

Second, the bias. The x rule adds half the divisor, then truncates toward
zero. For positive quotients that is round-half-up. For negative ones it
is one 64th toward zero more often than rounding would be. FreeType
rounds both axes the same way, so a FreeType-like interpreter drifts
right by a 64th on exactly the points that a slanted freedom vector
moves left. DejaVu Sans' `y` at 11 pixels was the last outline to
differ. Two off-curve points of its tail were one 64th apart, and the
cause turned out to be `SHP` rounding x to the nearest, unlike every
other move.

## A font without hints is not drawn at its size

The same measuring found the second problem, in Selawik (Segoe UI's
open stand-in). Selawik has no instructions at all, yet 10 of its black
boxes without smoothing, and 13 with standard smoothing, were a pixel off.
Every box was one pixel too wide or too tall. A second probe dumped
Selawik's `GGO_NATIVE` points at the failing heights and fitted the
scale to them:

| `lfHeight` | Em in TEXTMETRIC's scale | Em that fits the outline points |
| --- | --- | --- |
| 16 (a cell) | 12.03 | 12 |
| 20 (a cell) | 15.04 | 15 |

When you ask for a cell height, GDI keeps the fractional em for Selawik's
widths and metrics, as an earlier measurement had shown. It draws the
outline at the em rounded to a whole pixel. Each point is scaled to the
nearest 64th, halves up. A composite glyph is not flattened first: each
component's points are scaled and rounded, then its transform is
applied, then its offset is added, scaled and rounded on its own.
Selawik's `)` is `(` mirrored and moved 631 units right, so its points
are rounded twice where a flattened outline rounds them once:

```mermaid
flowchart LR
    A["( point x = 291 units"] --> B["x 15/32: 136.41 64ths"]
    B --> C["rounded: 136"]
    C --> D["mirrored: -136"]
    D --> E["+ 631 units, x 15/32 = 295.78, rounded: 296"]
    E --> F["160: Windows"]
    G[") flattened: 631 - 291 = 340 units"] --> H["x 15/32: 159.375"]
    H --> I["rounded: 159, a 64th off"]
```

## Results

| | Before | After |
| --- | --- | --- |
| Outlines unlike Windows' (of 846) | 81 | 0 |
| Probe glyphs unlike Windows' (of 1064) | n/a | 41, all in three families: ISECT, S45ROUND and SROUND's reserved period, twilight points made along a slanted projection vector |
| Black boxes without smoothing (of 25840) | 10 | 0 |
| Black boxes with standard smoothing (of 25840) | 20 | 0 |
| Grey-level maps (of 846) | 106 | 65 |
| Black-and-white bitmaps (of 846) | 28 | 27 |

The last two rows show the next problem. With every outline now matching
Windows exactly, the pixels that still differ come from the scan
converter, not the interpreter. Finding that out was the point of fixing
the outlines first.

## What to take from it

- Matching a black-box implementation to the last bit is a measurement
  problem, not a reading problem. Make the system under test do one
  thing per sample, and make the result readable through an API it
  already has. Here that was a font built with fontTools and read back
  with `GetGlyphOutlineW`.
- Count differences by family, not by sample. A tally such as
  "s: 23 of 100, q: 4 of 16" tells you which instruction to look at next.
  A single "113 of 1048 differ" does not.
- Probe the exact halves on purpose. Vectors set raw with `SPVFS(0x2000,
  0)` put every projection on a half, which settles halves-up against
  halves-away in a single run.
- When one formula fits most samples and a few stay off by one, look for
  a second code path chosen by a condition you have not measured yet.
  Here that was "is the product exactly 1?". Changing the rounding of the
  common path will not fix them.
