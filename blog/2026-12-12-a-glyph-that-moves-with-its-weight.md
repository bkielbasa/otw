---
title: "A glyph that moves with its weight: variable fonts in OTW's DirectWrite, gvar deltas and the points nobody moved"
date: 2026-12-12
issue: [374, 369, 358]
tags: [directwrite, fonts, firefox, testing]
description: "OTW's DirectWrite told programs that variable fonts had no axes, so Firefox's font-variation-settings always drew the default weight. Faces now carry their axis values and draw their glyphs through fvar, avar, gvar and HVAR, checked point by point against fontTools' instancer. The interesting part is how little a variable font stores: a few deltas per glyph, the rest inferred from neighbours, and the advance width hidden in four invisible points."
---

A variable font is one font file that holds a whole range of styles: a
weight axis from light to bold, a width axis, a slant. A program picks a
point on those axes and the font draws its glyphs there. Firefox does this
for CSS `font-variation-settings` and `font-weight` on variable web fonts;
under DirectWrite it asks the face for its font resource
(`IDWriteFontFace5::GetFontResource`) and makes a new face at the values it
wants (`IDWriteFontResource::CreateFontFace(simulations, values, count)`).

## The symptom

OTW's DirectWrite (`src/win32/dwrite.rs`) answered all of that, but with
nothing in it (#369). `GetFontAxisCount` was 0, `GetFontAxisValueCount` was
0, and `CreateFontFace` ignored the values it was given and handed back the
default face. The committed `NotoEmoji-Regular.ttf` is a variable font (a
`wght` axis from 300 to 700, 400 by default, three named instances), so a
page asking for bold emoji got regular ones, and a program that checked for
axes before asking concluded there were none.

## What a variable font actually stores

The tables involved, as found in Noto Emoji
(`fvar`, `gvar`, `HVAR`, `STAT`, `VVAR` next to the usual `glyf`/`hmtx`):

- `fvar` lists the axes (tag, minimum, default, maximum, a hidden flag, a
  `name` id) and the named instances (a subfamily name and a value per axis).
- `avar` (optional) bends the mapping from user values to *normalized*
  coordinates: -1 at the minimum, 0 at the default, +1 at the maximum.
- `gvar` holds, per glyph, a list of *tuple variations*: a region of the
  normalized space (a peak, optionally a start and an end) and a delta for
  some of the glyph's points.
- `HVAR` holds the advance width deltas in an *item variation store*.

At coordinate `c`, every tuple contributes its deltas times a scalar:
1 at its peak, falling linearly to 0 at the edge of its region, multiplied
across axes. Weight 550 on Noto Emoji normalizes to 0.5, so each delta of a
"bold" tuple (peak +1) is applied at half strength.

```mermaid
flowchart LR
    U["user values<br/>wght = 550"] -->|"fvar: (550-400)/(700-400)"| N0["0.5"]
    N0 -->|"avar segment map<br/>(if present)"| N["normalized<br/>coords"]
    N --> S["each gvar tuple:<br/>scalar = where c is<br/>between 0 and its peak"]
    S --> D["sum of deltas × scalar<br/>(explicit + inferred)"]
    D --> O["glyph points<br/>and phantom points"]
    O --> A["outline<br/>(GetGlyphRunOutline,<br/>glyph run analysis)"]
    O --> M["advance, bearings<br/>(GetDesignGlyphMetrics)"]
    N --> H["HVAR item<br/>variation store"] --> M
```

## The points nobody moved

The first surprise is how sparse `gvar` is. A tuple usually lists deltas
for only some of the glyph's points; the rest are *inferred* ("IUP",
interpolate untouched points), contour by contour and separately in x and
y. For a point between two referenced points of its contour:

- if its coordinate lies between theirs, its delta is interpolated
  linearly between their deltas;
- if it lies outside, it takes the delta of the nearer one;
- if the two referenced points have the same coordinate, it takes their
  delta when they agree and none when they differ.

A contour with one referenced point moves as a whole; one with none stays.
This is done per tuple, before the scalar is applied: inferring after
summing would give different results.

The test font built in `fontvar::test_font` pins it with a 500-unit square
whose "heavy" tuple lists only points 0 and 2:

| point | default | delta given | delta inferred | at weight 900 |
|---|---|---|---|---|
| 0 | (0, 0) | (0, 0) | | (0, 0) |
| 1 | (0, 500) | | x: at x=0 like point 0: 0; y: at y=500 like point 2: 50 | (0, 550) |
| 2 | (500, 500) | (100, 50) | | (600, 550) |
| 3 | (500, 0) | | x: like point 2: 100; y: like point 0: 0 | (600, 0) |

## The advance width hides in four invisible points

The second surprise: a TrueType glyph in `gvar` has four more points than
its outline, the *phantom points*: left side bearing origin, advance
(right side), top and bottom origin. They are never drawn, but `gvar` moves
them like the others, and the glyph's new advance width is how far the
right phantom point moved relative to the left one. A font without `HVAR`
varies its advances only this way; a composite glyph's "points" are its
components' offsets, plus the same four phantoms.

```mermaid
flowchart LR
    subgraph glyph["glyph 1: points 0-3 drawn, 4-7 phantom"]
        P0["0 (0,0)"] --- P1["1 (0,500)"] --- P2["2 (500,500)"] --- P3["3 (500,0)"] --- P0
        PP1["4: left (0,0)"]
        PP2["5: right (600,0)<br/>delta +100 → advance 700"]
        PP3["6: top"]
        PP4["7: bottom"]
    end
```

OTW reads the advance from `HVAR` when the font has one, else from the
phantom points (`FaceData::advance_at`).

## Checking it against an independent implementation

Getting a delta encoding or an IUP edge case slightly wrong produces a
glyph that looks plausible, so the outlines were checked against fontTools'
instancer (`fontTools.varLib.instancer.instantiateVariableFont`), which
bakes an instance into a static font. For Noto Emoji's `#` (glyph 4, two
contours, 32 points) at weights 700 and 300, and the first contour of
U+1F600 at 550, every point OTW computes is within half a font unit of
fontTools' (the instancer rounds each tuple's inferred deltas to whole
units; OTW keeps them fractional, as a rasterizer does). At 700 the `#`
has its box at x 818 to 1782, against 828 to 1772 at 300. Those numbers
are now a unit test (`a_variable_fonts_glyphs_at_a_weight_are_the_instance_fonttools_makes`)
that needs neither fontTools nor a VM.

## The fix

- `src/win32/fontvar.rs`: `fvar` axes and instances, normalization through
  `avar`, tuple scalars (with intermediate regions), packed point numbers
  and deltas, IUP, `gvar` per glyph, `HVAR`'s delta-set index map and
  item variation store.
- `src/win32/fonts.rs`: `FaceData::outline_at`, `advance_at`,
  `glyph_metrics_at` and `render_at` take normalized coordinates; simple
  glyphs, composites (their offsets move) and empty glyphs (phantoms only).
- `src/win32/dwrite.rs`: faces and face references keep their axis values;
  the resource reports axes, defaults, ranges, attributes and names;
  `CreateFontFace`/`CreateFontFaceReference` make the instance asked for
  (unknown tags ignored, values clamped, the defaults give back the default
  face); outlines, design and GDI-compatible metrics, glyph run analyses and
  colour run advances use the face's instance; `GetWeight`/`GetStretch` of
  an instance follow its `wght`/`wdth`.

## What it teaches

A variable font is mostly inference: a handful of deltas per glyph, a rule
for the rest, and metrics smuggled in as points. Each rule is simple, but
the order matters (infer per tuple, then scale), and the only reliable way
to know the result is right is to compare it, point by point, with an
implementation written by someone else.
