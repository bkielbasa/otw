---
title: "中文 in Segoe UI: font linking, and why GetGlyphIndices must still say no"
date: 2026-12-05
issue: [107, 47]
tags: [gdi, directwrite, registry, unicode, testing]
description: "OTW's open stand-ins for Windows' fonts have gaps Windows' fonts don't: Selawik (Segoe UI) is Latin only, Droid Sans Fallback (MS Gothic) has no Latin letters. Windows hides such gaps by font linking, in GDI from the SystemLink registry key and in DirectWrite from IDWriteFontFallback. OTW now does both with one chain, and keeps the face's own gaps visible where Windows does."
---

A program that asks Windows for "Segoe UI" and draws `Segoe UI: 中文,
한국어 and 😀` gets every character. Segoe UI has no Chinese, no Hangul and
no emoji; Windows finds them in other fonts. OTW's [pinned set of open
fonts](../docs/fonts.md) stands in for Windows' own, and its stand-ins have
much bigger gaps: Selawik, Microsoft's open stand-in for Segoe UI, has 348
characters, all Latin. Droid Sans Fallback, which stands in for MS Gothic,
SimSun, Meiryo and a dozen more CJK names, has twenty thousand ideographs
and not one Latin letter. Until now OTW drew whatever the selected face had
and nothing else.

## The symptom

FONTS.EXE, OTW's own test program (`scripts/guests/fonts.c`), draws one
line in each font Windows programs ask for by name. Its CJK lines had to
be written without their labels: in `MS Gothic: 日本語のテキスト`,
`GetGlyphIndicesW(GGI_MARK_NONEXISTING_GLYPHS)` reported every Latin letter
as `0xFFFF`, and `ExtTextOutW(ETO_GLYPH_INDEX)` drew glyph 0, the
`.notdef`, in their place. A program with a Japanese UI in MS Gothic and
Latin digits would get the same.

Counting the gaps with the font tables of the set (the unit tests load
`fonts/` directly):

| Stand-in | For | Has | Lacks |
| --- | --- | --- | --- |
| Selawik | Segoe UI | Latin (348 characters) | Greek, Cyrillic, CJK, Hangul, emoji |
| Droid Sans Fallback | MS Gothic, SimSun, Meiryo, ... | 20,902 CJK ideographs, kana | Latin letters; all but 3 of 11,172 Hangul syllables |
| NanumGothic | Malgun Gothic, Gulim, ... | Hangul, Latin | emoji |
| Noto Emoji | Segoe UI Emoji | emoji | most text |

## How Windows does it

Windows has two mechanisms, one per text stack:

* **GDI font linking.** `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\
  FontLink\SystemLink` holds a REG_MULTI_SZ per face name, each entry a
  `FILE,Family` pair: Segoe UI links to Tahoma, Meiryo, MS UI Gothic,
  Microsoft JhengHei, Microsoft YaHei, Malgun Gothic, SimSun and more. When
  `ExtTextOutW` draws *characters*, each one the selected face lacks comes
  from the first linked font that has it.
* **DirectWrite font fallback.** `IDWriteFactory2::GetSystemFontFallback`
  returns an `IDWriteFontFallback`, whose one method, `MapCharacters`,
  reads the program's text through its `IDWriteTextAnalysisSource` and
  answers: the next *n* code units are drawn with *this* `IDWriteFont`
  (the base family's own when it has them), at this scale.

Neither touches glyph indices. `GetGlyphIndicesW` describes the selected
face alone, and `ExtTextOutW(ETO_GLYPH_INDEX)` draws that face's glyphs: a
program that converts text to glyph indices itself has opted out of
linking. Real Segoe UI marks 中 as missing on Windows too.

```mermaid
sequenceDiagram
    participant P as Program
    participant G as GDI (ttfont)
    participant L as fontlink
    participant F as Font set
    P->>G: CreateFontW("Segoe UI")
    P->>G: GetGlyphIndicesW("中", GGI_MARK_NONEXISTING_GLYPHS)
    G-->>P: 0xFFFF (Selawik's own gap, as on Windows)
    P->>G: ExtTextOutW("Hi 中文 한국어 😀") by character
    G->>L: links("Selawik")
    L-->>G: DejaVu Sans, Droid Sans Fallback, NanumGothic, Noto Emoji
    loop each character Selawik lacks
        G->>F: first linked face that has it (same weight, same em)
    end
    G-->>P: one run, one baseline (Selawik's), five fonts
```

## One chain for both stacks

The chain lives in one place, `src/win32/fontlink.rs`, keyed by the family
of the face that was actually selected (so `宋体`, `SimSun` and
`Microsoft YaHei` all get Droid Sans Fallback's chain):

```mermaid
flowchart LR
    S[Selawik / Carlito / Liberation / Tahoma ...] --> D[DejaVu Sans] --> DF[Droid Sans Fallback] --> N[NanumGothic] --> E[Noto Emoji]
    C[Droid Sans Fallback] --> LS[Liberation Sans] --> D2[DejaVu Sans] --> N2[NanumGothic] --> E2[Noto Emoji]
    K[NanumGothic] --> LS3[Liberation Sans] --> D3[DejaVu Sans] --> DF3[Droid Sans Fallback] --> E3[Noto Emoji]
```

Two characters showed that "the first font with a glyph" is not quite
enough, both found by the unit tests that pin the font chosen per
character:

* **한** in a Latin face first matched *Droid Sans Fallback*, which has 3
  of the 11,172 Hangul syllables. A Korean word would have been drawn in two
  fonts. Droid Sans Fallback is now passed over for Hangul.
* **😀** matched *DejaVu Sans*, which has the Emoticons block in its
  monochrome style, before Noto Emoji. Windows draws it in Segoe UI Emoji;
  DejaVu Sans is now passed over for U+1F300–U+1FAFF.

Symbol, Wingdings and OTW's caption icons link to nothing: their codes are
not characters. Variation selectors and joiners (U+FE0F after an emoji)
stay with the font of the character before them and are never drawn as a
box.

The registry gets the same chain, so programs that read SystemLink see what
OTW does: `Segoe UI` = `DEJAVUSANS.TTF,DejaVu Sans`,
`DROIDSANSFALLBACKFULL.TTF,Droid Sans Fallback`,
`NANUMGOTHIC-REGULAR.TTF,NanumGothic`, `NOTOEMOJI-REGULAR.TTF,Noto Emoji`.

## GDI: which text gets linked

OTW's GDI still draws most text by character with its own bitmap faces,
byte by byte; moving all of it to TrueType is #47, and has to move the
measuring functions with it. But the bitmap path cannot draw anything past
U+00FF at all: `ExtTextOutW` turned such a character into `?`. So text by
character that contains one now goes the TrueType way, linked:
`ExtTextOutW`, `TextOutW`, and, so that what is measured is what is drawn,
`GetTextExtentPoint32W` and `GetTextExtentExPointW` for the same strings.
Latin-1 text stays where it was, so nothing that drew before changes.

Linked glyphs are laid out on the selected font's baseline and cell (its
ascent places the run, its height is the extent's), each with its own
font's advance, at the selected font's em: a positive `lfHeight` is the
*selected* face's cell, and Droid Sans Fallback is not shrunk to fit its
own taller one. A bold LOGFONT links to DejaVu Sans Bold. ExtTextOut's
`lpDx` is per code unit; a surrogate pair is one glyph that takes both
entries.

Droid Sans Fallback is a 3.8 MiB file whose cmap has some 30,000 entries.
Following the lesson of [#110](2026-12-05-font-tables-and-new-processes-without-the-lock.md),
the linked faces a string needs are read and parsed before the process's
state is borrowed, without the process lock, and cached for every process.

## DirectWrite: MapCharacters

`GetSystemFontFallback` used to return `E_NOTIMPL`. It now returns a
singleton `IDWriteFontFallback`. `MapCharacters(source, position, length,
collection, family, weight, style, stretch, &mappedLength, &font, &scale)`
calls the program's `GetTextAtPosition` (vtable slot 3) as many times as it
takes to read the text, then walks it: the first character picks a face
(the base family's best match if it has it, else the chain's), and the run
goes on while every next character picks the same one. A run no font has
comes back with no font and its length, so the caller can move past it;
the scale is always 1.

For "Segoe UI" and `Hi 中文 한국어 😀` the runs are `Hi ` Selawik, `中文`
Droid Sans Fallback, ` ` Selawik, `한국어` NanumGothic, ` ` Selawik and
`😀` Noto Emoji — the same fonts GDI chooses, from the same code.

## The test

FONTS.EXE now draws its CJK lines with their labels and a new
`Segoe UI: 中文, 한국어 and 😀 in one line` by character, and still counts,
for its exit code, every missing glyph of the lines drawn by glyph index.
It also checks that `GetGlyphIndicesW` still marks exactly the 7 code units
Selawik lacks on the linked line (中文, 한국어 and the emoji's two
surrogates); if linking leaked into it, the exit code gets 1000 added.

Dark pixels alone might not prove a linked character drew: in many fonts
the missing glyph is a box, and a box has ink. So the last row draws 中,
文, 한, 국, 어 and 😀 one by one in Segoe UI, 40 pixels apart, then
Selawik's `.notdef` by glyph index, and the headless test
(`tests/fonts_vm.rs`) checks that each character's cell has ink *and*
differs from the `.notdef` cell. The first run surprised the test itself:
its own assertion that the `.notdef` cell had ink failed with 0 dark
pixels. Selawik's glyph 0 has no outline at all, so in Selawik a missing
character is not even a box, it is a blank of the glyph's advance: text in
Selawik silently loses what it lacks. The six linked cells had 92, 102, 91, 57, 65 and 92 dark pixels.

On bare metal (OTW booted in QEMU, FONTS.EXE started from the Run box) the
window shows it directly: `MS Gothic: 日本語のテキスト` and `SimSun:
中文文本` with their labels in Liberation Sans, `Malgun Gothic:` in Nanum
Gothic's own Latin, the Segoe UI line with Selawik's Latin around Droid
Sans Fallback's 中文, Nanum Gothic's 한국어 and Noto Emoji's 😀, all on one
baseline, and the row of single characters below it.

## What it teaches

* A stand-in font set is judged by coverage as much as by metrics.
  Metric-compatible fonts kept line breaks where Windows puts them; it was
  the character gaps that showed.
* Font fallback has a boundary, and the boundary is part of the API:
  characters are linked, glyph indices are not. Programs that shape text
  themselves (Qt, Chromium, Firefox) ask for fallback explicitly, through
  `IDWriteFontFallback`, and rely on `GetGlyphIndices` to tell them the
  truth about one face.
* "First font with a glyph" needs exceptions for fonts that have a token
  handful of another script.
