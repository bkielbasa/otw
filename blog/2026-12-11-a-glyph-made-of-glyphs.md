---
title: "A glyph made of glyphs: COLR layers, TranslateColorGlyphRun, and four bytes only x64 pads"
date: 2026-12-11
issue: [369]
tags: [directwrite, firefox, fonts, testing]
description: "Firefox's bundled emoji font draws each emoji as a stack of ordinary glyphs, each in one palette colour. DirectWrite hands a program those layers as runs of their own; serving them meant reading COLR and CPAL, deciding where every layer goes, and laying out a structure that has a hidden pad on x64 only."
---

Firefox ships its own emoji font, `fonts\TwemojiMozilla.ttf`, and loads it
through a DirectWrite custom font collection (#249). Since #358 every font
face OTW makes answers `IDWriteFontFace1` to `IDWriteFontFace5`, but three
answers were still "no":

- `IsColorFont`, `GetColorPaletteCount` and `GetPaletteEntryCount` said 0,
  for every face, Twemoji Mozilla's too;
- `IDWriteFactory2::TranslateColorGlyphRun` always said
  `DWRITE_E_NOCOLOR`;
- `GetFontFaceReference`, `GetFontResource` and `GetGlyphImageData` said
  `E_NOTIMPL`.

So an emoji came out as whatever monochrome outline the font's base glyph
has: in Twemoji Mozilla, a black silhouette.

## What a colour font actually holds

Twemoji Mozilla's table directory, read straight from the file Firefox
installs:

| table | size | what it is |
|-------|------|------------|
| `glyf` | 912,704 bytes | ordinary TrueType outlines |
| `COLR` | 154,864 bytes | version 0: 3,689 base glyphs, 33,179 layer records |
| `CPAL` | 4,266 bytes | 1 palette of 1,063 colours |

There is no SVG table and no bitmap table (`sbix`, `CBDT`): every emoji is
made of plain outlines. A COLR version 0 table is two sorted arrays. A
*base glyph record* says "glyph 1234 has 9 layers, starting at layer record
5000"; a *layer record* is a glyph and an index into the palette. To draw
the emoji, a renderer draws each layer glyph at the base glyph's place, in
its palette colour, bottom first. Palette index `0xFFFF` means "the text's
own colour", which is how a COLR glyph can have a part that follows the
foreground.

```mermaid
flowchart LR
    cmap["cmap: U+1F600 GRINNING FACE"] --> base["base glyph 884"]
    base --> rec["base glyph record:<br/>3 layers from its first layer record"]
    rec --> l0["layer 1: glyph 3150, a palette entry"]
    rec --> l1["layer 2: glyph 8287, a palette entry"]
    rec --> l2["layer 3: glyph 8288, a palette entry"]
    l0 --> c["CPAL palette 0:<br/>1,063 B,G,R,A colours"]
    l1 --> c
    l2 --> c
```

(The glyph numbers are Twemoji Mozilla's, as OTW reads them; the layers
are drawn in this order, bottom first.)

## What DirectWrite gives the program

DirectWrite does not draw the layers for a program that draws glyph runs
itself (Skia, which Firefox uses for its content, is one). It translates:
`TranslateColorGlyphRun(x, y, run, ...)` takes the program's glyph run and
returns an enumerator of runs to draw instead, each with a colour. A run
with no colour glyph at all is `DWRITE_E_NOCOLOR` and a NULL enumerator,
which tells the program to draw the original run as it is.

The question is where each new run goes. The program laid its glyphs out
with advances; a colour glyph is now drawn by other runs, but the glyphs
after it must not move. OTW breaks a run up like this:

```mermaid
sequenceDiagram
    participant P as Program (Skia)
    participant F as IDWriteFactory2 (OTW)
    participant E as Colour run enumerator
    P->>F: TranslateColorGlyphRun(100, 50, [e, 😀, b], advances [10, 12, 9])
    F->>F: COLR: 😀 has 2 layers, e and b have none
    F-->>P: S_OK, enumerator
    P->>E: MoveNext / GetCurrentRun
    E-->>P: [e, b] at (100, 50), advances [22, 9], palette 0xFFFF
    P->>E: MoveNext / GetCurrentRun
    E-->>P: [layer 1] at (110, 50), CPAL colour
    P->>E: MoveNext / GetCurrentRun
    E-->>P: [layer 2] at (110, 50), palette 0xFFFF (text colour)
    P->>E: MoveNext
    E-->>P: hasRun = FALSE
```

The plain glyphs come first, as one run; each colour glyph's advance is
added to the plain glyph before it (`e` gets 10 + 12 = 22), so `b` still
lands at 122. If the run starts with a colour glyph, the plain run's origin
moves to the first plain glyph instead. Then every colour glyph's layers
follow, bottom first, each a run of one glyph at the place the base glyph
had: 100 + 10 = 110 here. Right to left the places go left from the
origin; a sideways run goes down. All of this is a pure function in OTW
(`colr::translate`), tested without a font at all.

## The structure the runs live in

The enumerator hands out a pointer to a `DWRITE_COLOR_GLYPH_RUN`, which
must stay valid until the next `MoveNext`, and a program that asks for
`IDWriteColorGlyphRunEnumerator1` reads the same memory as a
`DWRITE_COLOR_GLYPH_RUN1`, two fields longer. The longer one is declared
in C++ as deriving from the shorter, and mingw's `dwrite_3.idl` spells out
what that means in C:

```c
    UINT16 paletteIndex;
#ifdef _WIN64
    UINT32 _pad;
#endif
    DWRITE_GLYPH_IMAGE_FORMATS glyphImageFormat;
    DWRITE_MEASURING_MODE measuringMode;
```

The base structure ends in a `UINT16` and is padded to its alignment, the
alignment of its pointers. On x64 that is 8, so the base is 88 bytes and the
derived fields start at 88, not at the 84 that packing them after the
`UINT16` would give. On x86 the alignment is 4 and there is nothing to pad:

| field | x64 offset | x86 offset |
|-------|-----------:|-----------:|
| `glyphRun` (`DWRITE_GLYPH_RUN`) | 0 | 0 |
| `glyphRunDescription` | 48 | 32 |
| `baselineOriginX`, `Y` | 56, 60 | 36, 40 |
| `runColor` (4 FLOATs) | 64 | 44 |
| `paletteIndex` | 80 | 60 |
| (padding) | 82 to 87 | 62, 63 |
| `glyphImageFormat` | **88** | 64 |
| `measuringMode` | 92 | 68 |
| size | 96 | 72 |

OTW writes every run of a translation into one block: the runs at that
stride, then each run's advances, offsets and glyph indices, so the
pointers inside each `DWRITE_GLYPH_RUN` point into the same block. The
block goes when the enumerator's last reference does; Skia translates a run
for every colour glyph it rasterises, and keeping them all would leak.

## The other two "no"s

`GetGlyphImageData` turned out to be the smaller job. Microsoft's
documentation is specific: it hands out SVG documents and bitmaps only.
Asking for TrueType, CFF or COLR, or for more than one format at a time,
is `E_INVALIDARG` ("those must be drawn via DrawGlyphRun"), and a glyph
without the format asked for is not an error but empty data. Twemoji
Mozilla has neither SVG nor bitmaps, so for it the answer is always empty;
OTW does hand out a glyph's document from an `SVG ` table, pointing into
the copy of the table it already keeps for `TryGetFontTable`.

`IDWriteFontResource` and `IDWriteFontFaceReference` are how a program
makes a face again from another one: with other simulations, or, with the
resource, with other variation axis values. OTW makes no instances of
variable fonts, so its faces have no axes (as before) and the resource
reports none; `CreateFontFace` on it gives the face with the simulations
asked for. `IDWriteFontFaceReference1` adds a second `CreateFontFace`,
which is a new vtable slot after the fourteen of the base interface, the
same trap as #358's.

## Checking it against the real font

An ignored test reads `TwemojiMozilla.ttf` from Firefox's program folder
(`OTW_FIREFOX_DIR`) and walks the path Skia takes: it is a colour font with
one palette; U+1F600's glyph reports TrueType and COLR formats; and
translating a run of that one glyph (884) gives three layer runs, glyphs
3150, 8287 and 8288, each one glyph with its colour, and no plain run. The small tests pin
the rest with a font built in the test: Caladea with a hand-made COLR and
CPAL table added to its directory.

## What it teaches

- A colour emoji in a COLR font is not a picture. It is a list of
  ordinary glyphs, and the API's job is bookkeeping: which glyph, which
  colour, and where.
- When a C++ structure derives from another, the derived fields start
  after the base's *padded* size. A header written in C has to show that
  padding explicitly, and it differs between the two architectures.
- "Not an error, empty data" and "invalid argument" are both documented
  answers of `GetGlyphImageData`, for different requests; a stub that
  says `E_NOTIMPL` for both is wrong in both.
