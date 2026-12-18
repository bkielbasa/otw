---
title: "GDI's character widths are computed by the font's own bytecode, and Windows reads DELTA instructions differently from FreeType"
date: 2026-12-18
issue: [888]
tags: [fonts, gdi, testing, debugging, emulation]
description: "GetTextExtentPoint32W does not scale the font's design widths and round them. It runs each glyph's TrueType program and takes the distance between two invisible points the program may move. Reproducing that for 17 font faces turned up a second surprise: Windows applies DELTAP and DELTAC pairs only if they are sorted by size, so the same font is hinted differently by Windows and by FreeType."
---

If you reimplement GDI text measuring (an emulator, a layout engine that
must match a Windows application, a test that compares pixel positions),
the obvious way to get a character's width is the wrong one. The obvious
way: take the glyph's advance from `hmtx` in font units, multiply by
pixels per em, divide by units per em, round. For DejaVu Sans at 16
pixels that gives these widths, next to what Windows returns from
`GetCharWidth32W`:

| Character | Design width × 16 / 2048 | Rounded | Windows |
| --- | --- | --- | --- |
| `T` | 9.77 | 10 | 9 |
| `i` | 4.45 | 4 | 3 |
| `e` | 9.84 | 10 | 9 |
| `m` | 15.59 | 16 | 15 |
| `W` | 15.82 | 16 | 17 |

No rounding rule turns 9.77 into 9 and 15.82 into 17. Over a line it
adds up: "AVATAR To office" is 136 pixels wide on Windows and was 140 in
OTW; "nnnnn mm nnnnnn" is 150 and was 152. Dialogs built for Windows'
widths then wrap or clip labels by a few pixels.

## Finding out what Windows does

None of our machines runs Windows, so a small C program runs on a GitHub
Actions Windows runner (Windows Server 2025) and prints what it measures.
It loads 17 font files with `AddFontResourceEx` (DejaVu, Liberation,
Carlito, Caladea, Gelasio, Selawik, Inconsolata), selects each at 46
`lfHeight` values (character heights and cell heights from 8 to 48) and
prints `TEXTMETRIC` and `GetCharWidth32W` for ASCII, 782 face-and-size
tables in all. It also asks the same question in every other way GDI
offers, to learn which of them agree:

- `GetCharWidthI`, `GetTextExtentPoint32W`, the sum of `GetCharABCWidthsW`,
  the cell increment of `GetGlyphOutlineW` and `GetCharWidthFloatW` all
  gave the same number.
- `lfQuality` 0 to 5 (default, draft, proof, non-antialiased, antialiased,
  ClearType) all gave the same widths. Only `CLEARTYPE_NATURAL_QUALITY`
  (6) differed, and it gave roughly the scaled design widths.
- The font's `gasp` table, which says at which sizes to hint, made no
  difference to widths.

So the odd widths are not an artefact of one API or one rendering mode.
ClearType text in a classic GDI program has exactly the widths of
black-and-white text; that is what Microsoft calls "compatible widths".

## The cause: phantom points

A TrueType glyph is a list of points. The rasteriser appends four more
that are never drawn, the phantom points; the first two are the glyph's
origin and its origin plus the advance width. Then it runs the glyph's
hinting program, a small stack-machine bytecode stored in the font, which
moves points onto the pixel grid. The program may move the phantom points
as well, and font designers use that on purpose to make a glyph narrower
or wider at one particular size.

GDI's advance is the distance between the two phantom points after the
program has run, rounded to a whole pixel.

```mermaid
flowchart TD
    A["hmtx advance in font units<br/>T = 1251 of 2048"] --> B["scale to the size<br/>9.77 px at 16 ppem"]
    B --> C["phantom points<br/>origin (0, 0), advance (9.77, 0)"]
    C --> D["run fpgm once, prep per size,<br/>then the glyph's program"]
    D --> E["program moves and rounds points,<br/>the phantom points among them"]
    E --> F["advance = phantom 2 - phantom 1<br/>= 9 px"]
    B -. "what a naive implementation does" .-> G["round(9.77) = 10 px"]
    style G stroke-dasharray: 5 5
```

To get Windows' widths you therefore need a TrueType bytecode interpreter,
even if you never draw a hinted outline. We wrote one (about 1900 lines
of Rust): the graphics state, the twilight zone, the control value table
that `prep` rescales for each size, function and instruction definitions,
composite glyphs, and the undocumented behaviour of Microsoft's
rasteriser that FreeType's authors have recorded over the years. A font
whose `prep` program turns hinting off for a size (INSTCTRL), or a font
without programs (Selawik in our set), gets the scaled and rounded design
width, and Windows agrees.

`TEXTMETRIC` needed its own model, also taken from the measurements: the
scale is a 16.16 fixed-point number, `round(65536 × ppem / unitsPerEm)`
for a negative `lfHeight` and `round(65536 × height / (ascent + descent))`
for a positive one; the ascent and descent are each rounded on their own,
and the internal leading is what is left.

## The second surprise: DELTA instructions

With the interpreter following FreeType's behaviour for its version 35
mode, 15 of the 16 hinted faces matched Windows in every one of their
tables. DejaVu Sans Oblique did not: 39 ASCII glyph-and-size pairs were
off by one pixel.

All of them traced to one kind of instruction. `DELTAP` and `DELTAC` are
the per-size exceptions of TrueType hinting: "at exactly 14 pixels per em,
move this point by 1/8 of a pixel". The instruction takes a count and
that many (size and amount, point number) pairs from the stack. The
specification says nothing about their order, and FreeType applies every
pair whose size matches.

Windows does not. The measurements are reproduced by this rule: the pairs
are read from the lowest one on the stack upwards and are assumed to be
sorted by size. Windows first halves its way into the list, comparing the
size of the middle pair with the current size, and then walks pair by
pair and stops at the first pair meant for a larger size:

```rust
let mut first = 0;
let mut half = (pairs.len() >> 1) & !1;       // pairs are 2 stack cells
while half > 2 {
    if size_of(pairs[first + half]) < size {
        first += half;
    }
    half = (half >> 1) & !1;
}
for pair in pairs[first..].chunks_exact(2) {
    if size_of(pair[0]) > size { break; }     // sorted: nothing more to find
    if size_of(pair[0]) == size { apply(pair); }
}
```

For a sorted list this is just a faster search. For an unsorted one it
drops pairs:

| Glyph (DejaVu Sans Oblique) | Sizes in the pair list, in stack order | Windows | FreeType |
| --- | --- | --- | --- |
| `l`, advance point | 16, then 14 | at 14 ppem: stops at the pair for 16, applies nothing | applies the pair for 14 |
| `j`, advance point | 16, 15, 14, 13 | applies none of them, at any size | applies each at its size |

We do not have Microsoft's source; this is the simplest rule we found
that explains every exception, and with it all 16 hinted faces match
Windows at all 46 sizes with no difference left. The upright DejaVu faces
were produced with sorted lists and never showed it. The Oblique was
presumably hinted by a tool that emitted the pairs in another order and
checked the result on FreeType, where it works.

## What it teaches

- GDI text width is a property of the font's program, not of its metrics
  table. Any reimplementation that must agree with `GetTextExtentPoint32W`
  to the pixel needs the interpreter, or the font's `hdmx` table where it
  has one (it stores the same hinted widths for a few sizes).
- "Works in FreeType" and "works on Windows" are different tests for a
  hinted font. A font with unsorted DELTA pairs renders and measures
  differently on the two, and neither reports an error.
- Measure every route to the same number before modelling it. Knowing
  that six APIs and six quality settings agree, and that exactly one
  setting does not, told us there was one mechanism to find instead of
  several.
- Keep the measurement as data. The 782 tables Windows printed are
  checked in next to the interpreter and a unit test compares every
  width with them, so the interpreter can be changed without a Windows
  machine.
