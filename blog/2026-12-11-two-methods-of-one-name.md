---
title: "Two methods of one name: IDWriteFontFace1 to 5, and the vtable order MSVC gives overloads"
date: 2026-12-11
issue: [358]
tags: [directwrite, firefox, calling-convention, testing]
description: "Firefox asks every DirectWrite font face for IDWriteFontFace1 and IDWriteFontFace5. Serving them meant laying out 43 more vtable slots, and in one interface the header's order is not the vtable's: MSVC puts two overloads of one name in reverse."
---

With custom font collections in place (#249), a trace of Firefox's
DirectWrite calls under OTW still showed two refusals, for every font face
it made, in both the 32- and the 64-bit browser:

```
[dwrite] Face.QueryInterface: no [b4, fd, 1e, a7, ...]   IDWriteFontFace1
[dwrite] Face.QueryInterface: no [a5, f3, ef, 98, ...]   IDWriteFontFace5
```

Firefox survives that: without IDWriteFontFace1 it reads its metrics the
older way, and without IDWriteFontFace5 it treats every font as having no
variation axes. But each refusal sends it down a path real Windows never
takes, so the faces now answer both, and the three interfaces between them.

## A COM interface is a table of slots

A font face is one object; each newer interface (`IDWriteFontFace1`, `2`,
...) only adds methods after its base's. Asking for `IDWriteFontFace5`
returns the same pointer, and the program then calls through slot numbers
it compiled in. OTW keeps one vtable per kind of object, its entries the
method names in order, so the order is the whole contract:

| Interface | Slots | Methods |
|---|---|---|
| IUnknown | 0-2 | QueryInterface, AddRef, Release |
| IDWriteFontFace | 3-17 | GetType ... GetGdiCompatibleGlyphMetrics |
| IDWriteFontFace1 | 18-29 | GetMetrics (the METRICS1 one), ..., HasVerticalGlyphVariants |
| IDWriteFontFace2 | 30-34 | IsColorFont ... GetRecommendedRenderingMode |
| IDWriteFontFace3 | 35-48 | GetFontFaceReference ... AreGlyphsLocal |
| IDWriteFontFace4 | 49-52 | GetGlyphImageFormats (x2), GetGlyphImageData, ReleaseGlyphImageData |
| IDWriteFontFace5 | 53-57 | GetFontAxisValueCount ... Equals |

Several names repeat. `IDWriteFontFace1::GetMetrics` is not the base
interface's `GetMetrics`: it takes a `DWRITE_FONT_METRICS1` and lives in a
new slot (18), and `GetRecommendedRenderingMode` appears four times, once
per interface, each with more arguments. OTW names the later ones
`GetMetrics1`, `GetRecommendedRenderingMode1` to `3`, so that each slot has
an entry point of its own.

## The one place where declaration order lies

`IDWriteFontFace4` declares two methods of the same name in the same
class:

```cpp
// dwrite_3.h, in declaration order
STDMETHOD(GetGlyphImageFormats)(UINT16 glyphId, UINT32 pixelsPerEmFirst,
                                UINT32 pixelsPerEmLast,
                                DWRITE_GLYPH_IMAGE_FORMATS* formats) PURE;
STDMETHOD_(DWRITE_GLYPH_IMAGE_FORMATS, GetGlyphImageFormats)() PURE;
```

MSVC does not lay out overloaded virtual functions in the order they are
declared: it groups them where the first one is declared, and puts them
*in reverse order*. So in the vtable every Windows program uses, slot 49 is
the version with no arguments and slot 50 the four-argument one. Wine's
`dwrite_3.idl`, which lists methods in vtable order (and whose tests run on
real Windows), has them that way round, with the HRESULT form renamed
`GetGlyphImageFormats_`.

```mermaid
flowchart LR
    subgraph Header["dwrite_3.h (declaration order)"]
        H1["GetGlyphImageFormats(glyph, first, last, &formats)"]
        H2["GetGlyphImageFormats()"]
    end
    subgraph VTable["vtable (MSVC)"]
        S49["slot 49: GetGlyphImageFormats()"]
        S50["slot 50: GetGlyphImageFormats(glyph, first, last, &formats)"]
    end
    H1 --> S50
    H2 --> S49
```

Getting this backwards is not a wrong answer but a broken stack in a 32-bit
program. DirectWrite methods are `stdcall`: the callee removes its
arguments. A caller of the no-argument form pushes 4 bytes (`this`); a
callee that thinks it is the four-argument form returns with `ret 20`,
taking 16 bytes of the caller's frame with it, and writes `*formats` to
whatever was on the stack there. OTW's 32-bit path takes each method's
slot count from its prototype (`arg_count32`), so the name a slot is given
decides how many bytes leave the stack.

## What the faces answer

The answers come from the font, as the existing `IDWriteFont` methods
already did:

- **Metrics**: `GetMetrics1` and `GetGdiCompatibleMetrics1` give
  `DWRITE_FONT_METRICS1` (the glyph box from `head`, sub- and superscript
  from `OS/2`); `GetCaretMetrics` the `hhea` caret slope and offset.
- **Advances**: `GetDesignGlyphAdvances` from `hmtx` (or the vertical
  advance, sideways); `GetGdiCompatibleGlyphAdvances` rounds each to whole
  pixels at the em size and pixels per DIP and back to design units, as
  GDI-compatible measuring does: 1401 units of a 2048-unit em at 13 px are
  8.89 px, so 9 px, so 1418 units.
- **Kerning**: `GetKerningPairAdjustments` and `HasKerningPairs` read the
  `kern` table's horizontal format-0 subtables (the only kerning these
  methods report; GPOS belongs to text layout), binary-searching the sorted
  pairs. Each glyph is kerned with the next, the last with nothing.
- **IDWriteFontFace3** gives the font's weight, stretch, style, names,
  PANOSE and `HasCharacter`, and every character and glyph is "local"
  (nothing is downloaded).
- **No colour and no axes.** OTW's DirectWrite draws no colour glyphs (the
  factory's `TranslateColorGlyphRun` is `DWRITE_E_NOCOLOR`), so a face is
  not a colour font, has no palettes, and its glyph image formats are its
  outlines only (TrueType or CFF). And though Noto Emoji has an `fvar`
  table, faces report no variation axes: without `IDWriteFontResource` a
  program could not make a face of other axis values, so a face is its
  defaults, as one of a font with no axes is.

The 32-bit side matters for the methods with FLOAT arguments:
`GetRecommendedRenderingMode2` takes three FLOATs before seven other
arguments. In 32-bit and x64 code each argument keeps its position (a
stack slot, or XMM1-3 in place of RDX, R8, R9); in ARM64 code the FLOATs go
to S0-S2 and the integers close up in X1 onwards, so the `&mode` that is
argument 9 elsewhere is X6 there. One helper, `int_at(position, floats)`,
says which.

## What Firefox does with them

A 120-second headless run of 64-bit Firefox 161 (`about:blank`, GPU
process on, `OTW_TRACE_DWRITE=1`) has no refusal left, and shows what the
new slots are for. Counting the face calls:

| Calls | Method | Interface |
|---|---|---|
| 661 | TryGetFontTable | IDWriteFontFace |
| 204 | GetGdiCompatibleGlyphAdvances | IDWriteFontFace1 |
| 167 | GetColorPaletteCount | IDWriteFontFace2 |
| 89 | GetDesignGlyphMetrics | IDWriteFontFace |
| 19 | HasVariations | IDWriteFontFace5 |
| 2 | GetMetrics1 | IDWriteFontFace1 |
| 1 | IsMonospacedFont, IsColorFont | IDWriteFontFace1, 2 |

Firefox measures text with the GDI-compatible advances of
IDWriteFontFace1 (204 calls, the second most frequent face method) rather
than the design metrics it fell back to, asks each face it draws whether
it has colour palettes, and each face it makes whether it varies.

## Tests

Each behaviour is pinned without Firefox, on OTW's committed fonts:

- the five interface IDs answer with the same pointer, and named methods
  sit at their slots (18, 27, 29, 30, 34, 35, 43, 48, 49, 50, 52, 53, 57;
  58 entries in all), the vtable's entries those methods';
- every new method has its 32-bit slot count (from 1 for
  `GetGlyphImageFormats()` to 11 for `GetRecommendedRenderingMode2`), and a
  32-bit caller's FLOATs come in stack slots;
- design and GDI advances, sideways heights, metrics1, caret, ranges and
  monospacing against DejaVu Sans and DejaVu Sans Mono;
- kerning against a hand-built `kern` table (two subtables summed, vertical
  and minimum-value subtables skipped, a count past the table's end cut)
  and against DejaVu Sans, including a pair split across two of the
  4096-glyph pieces the methods read at a time (#350);
- no colour, no axes (Noto Emoji too), `Equals` true only for the same face
  with the same simulations, and `GetGlyphImageData` clearing exactly the
  56 or 64 bytes of `DWRITE_GLYPH_IMAGE_DATA`;
- the ARM64 register positions of `GetRecommendedRenderingMode2` and
  `GetGdiCompatibleMetrics1`.

## What it teaches

A C++ COM header is not an ABI description. Where an interface overloads a
name within itself, the vtable is the compiler's reversal of what is
written, and only a source that was checked against real Windows (Wine's
IDL and its tests) says which slot is which. For `stdcall` callers a slot
mix-up costs not a wrong value but the caller's stack.
